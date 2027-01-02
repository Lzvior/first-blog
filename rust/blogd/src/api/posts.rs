use crate::api::{content_config, json_ok, query_param, read_json_body};
use crate::config::StorageMode;
use crate::content::{
    article_date_error, build_markdown, normalize_post_file_param, parse_post_detail,
    parse_post_meta, post_path_for,
};
use crate::error::AppError;
use crate::frontmatter::parse_markdown;
use crate::paths::{is_post_path, POSTS_DIR};
use crate::session::MAX_REQUEST_BYTES;
use crate::state::AppState;
use crate::store::{build_store, CommitInfo, MirrorPolicy};
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, Method, Uri};
use axum::response::Response;
use serde_json::{json, Map, Value};
use std::sync::Arc;

const TOO_LARGE: &str = "请求体过大，图片上限为 3 MiB";

pub async fn get_posts(State(state): State<Arc<AppState>>, uri: Uri) -> Result<Response, AppError> {
    let config = content_config(&state).await;
    let built = build_store(&state, &config, MirrorPolicy::Default).await?;
    let file_param = query_param(&uri, "file").map(|file| normalize_post_file_param(&file));
    if let Some(file) = file_param {
        if !is_post_path(&post_path_for(&file), POSTS_DIR) {
            return Err(AppError::bad_request("Invalid file name"));
        }
        let current = built
            .store
            .read(&post_path_for(&file))
            .await?
            .ok_or_else(|| AppError::not_found("Post not found"))?;
        return Ok(json_ok(parse_post_detail(
            &file,
            &current.version,
            &current.source,
        )));
    }

    let files = built.store.list(POSTS_DIR).await?;
    let mut posts = Vec::new();
    for full_path in files
        .into_iter()
        .filter(|file| is_post_path(file, POSTS_DIR))
    {
        let Some(current) = built.store.read(&full_path).await? else {
            continue;
        };
        let file = full_path
            .strip_prefix(&format!("{POSTS_DIR}/"))
            .unwrap_or(&full_path);
        if let Some(meta) = parse_post_meta(file, &current.version, &current.source) {
            posts.push(meta);
        }
    }
    posts.sort_by(|left, right| {
        let left = left.get("published").and_then(Value::as_str).unwrap_or("");
        let right = right.get("published").and_then(Value::as_str).unwrap_or("");
        right.cmp(left)
    });
    let active = config.active_provider_config();
    let mirror = config.mirror.map(|provider| provider.as_str());
    let provider = config.mirror.unwrap_or(config.provider).as_str();
    let branch = if config.storage_mode == StorageMode::Repo {
        built.branch
    } else {
        active.branch.clone()
    };
    Ok(json_ok(json!({
        "posts": posts,
        "mode": "deployed",
        "storage": config.storage_mode.as_str(),
        "mirror": mirror,
        "provider": provider,
        "tokenReady": active.token_ready(),
        "repo": active.repo,
        "branch": branch,
    })))
}

pub async fn save_post(
    State(state): State<Arc<AppState>>,
    method: Method,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, AppError> {
    let body = read_json_body(&headers, body, MAX_REQUEST_BYTES, TOO_LARGE)
        .await?
        .ok_or_else(|| AppError::bad_request("Invalid JSON body"))?;
    let Some(object) = body.as_object() else {
        return Err(AppError::bad_request("Invalid JSON body"));
    };
    let title = object
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if title.is_empty() {
        return Err(AppError::bad_request("Title is required"));
    }
    if let Some(error) = article_date_error(&body) {
        return Err(AppError::bad_request(error));
    }
    let is_create = method == Method::POST;
    let file = if is_create {
        let slug = object
            .get("slug")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if slug.is_empty() || !crate::paths::is_valid_segment(slug) {
            return Err(AppError::bad_request("Invalid slug (file name)"));
        }
        format!("{slug}.md")
    } else {
        let file =
            normalize_post_file_param(object.get("file").and_then(Value::as_str).unwrap_or(""));
        if file.is_empty() || !is_post_path(&post_path_for(&file), POSTS_DIR) {
            return Err(AppError::bad_request("Invalid file name"));
        }
        let version = object.get("version").and_then(Value::as_str).unwrap_or("");
        if version.is_empty() {
            return Err(AppError::conflict("版本冲突，请重新读取后合并"));
        }
        file
    };
    let is_draft_save = object.get("draft") == Some(&Value::Bool(true));
    let config = content_config(&state).await;
    let mirror_policy = if config.storage_mode == StorageMode::Server && is_draft_save {
        MirrorPolicy::Disabled
    } else {
        MirrorPolicy::Default
    };
    let built = build_store(&state, &config, mirror_policy).await?;
    let destination = post_path_for(&file);
    let current = built.store.read(&destination).await?;
    if is_create {
        if current.is_some() {
            return Err(AppError::conflict(format!("File {file} already exists")));
        }
    } else {
        let Some(current_file) = current.as_ref() else {
            return Err(AppError::conflict("文章已删除，请重新读取后合并"));
        };
        if object.get("version").and_then(Value::as_str) != Some(current_file.version.as_str()) {
            return Err(AppError::conflict("版本冲突，请重新读取后合并"));
        }
    }
    let existing = match current.as_ref() {
        Some(current_file) => {
            parse_markdown(&current_file.source)
                .map_err(|error| AppError::internal(format!("Frontmatter 解析失败：{error}")))?
                .data
        }
        None => Default::default(),
    };
    let content = object.get("content").and_then(Value::as_str).unwrap_or("");
    let markdown = build_markdown(&body, content, existing)?;
    let saved = built
        .store
        .write(
            &destination,
            Some(markdown.into_bytes()),
            current.map(|current_file| current_file.version),
            None,
        )
        .await?;

    let mut response = Map::new();
    response.insert("ok".to_string(), Value::Bool(true));
    response.insert(
        "storage".to_string(),
        Value::String(config.storage_mode.as_str().to_string()),
    );
    response.insert("draft".to_string(), Value::Bool(is_draft_save));
    response.insert("file".to_string(), Value::String(file));
    response.insert(
        "version".to_string(),
        Value::String(saved.version.clone().unwrap_or_default()),
    );
    if let Some(commit) = &saved.commit {
        response.insert(
            "commit".to_string(),
            serde_json::to_value(commit).unwrap_or(Value::Null),
        );
    }
    response.insert(
        "url".to_string(),
        Value::String(
            saved
                .commit
                .as_ref()
                .map(|commit| commit.url.clone())
                .unwrap_or_default(),
        ),
    );
    if config.storage_mode == StorageMode::Server {
        if let Some(mirror) = saved.mirror {
            response.insert("mirror".to_string(), mirror);
        } else if is_draft_save {
            response.insert(
                "mirror".to_string(),
                json!({"ok": true, "skipped": true, "reason": "draft"}),
            );
        }
    }
    Ok(json_ok(Value::Object(response)))
}

pub async fn delete_post(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    uri: Uri,
    body: Body,
) -> Result<Response, AppError> {
    let file = normalize_post_file_param(&query_param(&uri, "file").unwrap_or_default());
    if file.is_empty() || !is_post_path(&post_path_for(&file), POSTS_DIR) {
        return Err(AppError::bad_request("Invalid file name"));
    }
    let mut version = query_param(&uri, "version")
        .filter(|value| !value.is_empty())
        .unwrap_or_default();
    if version.is_empty() {
        if let Some(body) = read_json_body(&headers, body, MAX_REQUEST_BYTES, TOO_LARGE).await? {
            version = body
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
        }
    }
    if version.is_empty() {
        return Err(AppError::conflict("版本冲突，请重新读取后合并"));
    }
    let config = content_config(&state).await;
    let built = build_store(&state, &config, MirrorPolicy::Default).await?;
    let destination = post_path_for(&file);
    let Some(current) = built.store.read(&destination).await? else {
        return Err(AppError::conflict("文章已删除，请重新读取后合并"));
    };
    if version != current.version {
        return Err(AppError::conflict("版本冲突，请重新读取后合并"));
    }
    let saved = built
        .store
        .write(&destination, None, Some(version), None)
        .await?;
    if config.storage_mode == StorageMode::Server {
        let mut response = Map::new();
        response.insert("ok".to_string(), Value::Bool(true));
        response.insert("storage".to_string(), Value::String("server".to_string()));
        if let Some(commit) = &saved.commit {
            response.insert(
                "commit".to_string(),
                serde_json::to_value(commit).unwrap_or(Value::Null),
            );
        }
        if let Some(mirror) = saved.mirror {
            response.insert("mirror".to_string(), mirror);
        }
        return Ok(json_ok(Value::Object(response)));
    }
    let commit = saved.commit.unwrap_or(CommitInfo {
        sha: String::new(),
        url: String::new(),
    });
    Ok(json_ok(json!({
        "ok": true,
        "commit": commit,
    })))
}
