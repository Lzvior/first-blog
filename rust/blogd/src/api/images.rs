use crate::api::{content_config, json_ok, read_json_body};
use crate::config::StorageMode;
use crate::content::{article_image_file_name, resolve_article_image_upload};
use crate::error::AppError;
use crate::paths::POSTS_DIR;
use crate::session::MAX_REQUEST_BYTES;
use crate::state::AppState;
use crate::store::{build_store, MirrorPolicy};
use axum::body::Body;
use axum::extract::{OriginalUri, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use percent_encoding::percent_decode_str;
use serde_json::{json, Value};
use std::sync::Arc;

const TOO_LARGE: &str = "请求体过大，图片上限为 3 MiB";

pub async fn upload_article_image(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, AppError> {
    let body = read_json_body(&headers, body, MAX_REQUEST_BYTES, TOO_LARGE)
        .await?
        .unwrap_or_else(|| json!({}));
    let upload = resolve_article_image_upload(&body)
        .ok_or_else(|| AppError::bad_request("Invalid image or file size"))?;
    let config = content_config(&state).await;
    let built = build_store(&state, &config, MirrorPolicy::Default).await?;
    let file_name = article_image_file_name(&upload.slug, upload.extension);
    let remote_path = format!("{POSTS_DIR}/image/{}.assets/{file_name}", upload.slug);
    built
        .store
        .write(
            &remote_path,
            Some(upload.bytes),
            None,
            Some(&format!("上传文章图片：{}", upload.slug)),
        )
        .await?;
    Ok(json_ok(json!({
        "image": format!("./image/{}.assets/{file_name}", upload.slug)
    })))
}

fn decode_image_segments(raw: &str) -> Result<Vec<String>, AppError> {
    raw.split('/')
        .filter(|segment| !segment.is_empty())
        .map(|segment| {
            percent_decode_str(segment)
                .decode_utf8()
                .map(|value| value.into_owned())
                .map_err(|_| AppError::bad_request("Invalid image path"))
        })
        .collect()
}

fn invalid_image_segment(segment: &str) -> bool {
    segment == "."
        || segment == ".."
        || segment.contains('\\')
        || segment.contains('/')
        || segment.contains('\0')
}

pub async fn delete_article_image(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, AppError> {
    let body = read_json_body(&headers, body, MAX_REQUEST_BYTES, TOO_LARGE)
        .await?
        .unwrap_or_else(|| json!({}));
    let raw_image = body
        .get("image")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let normalized = if let Some(rest) = raw_image.strip_prefix("/api/writing/images/") {
        format!("image/{}", rest.trim_start_matches('/'))
    } else {
        let rest = raw_image.strip_prefix("./").unwrap_or(raw_image);
        rest.trim_start_matches('/').to_string()
    };
    let segments = decode_image_segments(&normalized)?;
    if segments.len() < 3
        || segments[0] != "image"
        || segments
            .iter()
            .any(|segment| invalid_image_segment(segment))
    {
        return Err(AppError::bad_request("只能删除文章引用的图片路径"));
    }
    let image = segments.join("/");
    let lower = image.to_ascii_lowercase();
    if ![".jpg", ".jpeg", ".png", ".webp", ".avif", ".gif"]
        .iter()
        .any(|extension| lower.ends_with(extension))
    {
        return Err(AppError::bad_request("Unsupported image type"));
    }
    let remote_path = format!("{POSTS_DIR}/{image}");
    let config = content_config(&state).await;
    let built = build_store(&state, &config, MirrorPolicy::Default).await?;
    let Some(current) = built.store.read(&remote_path).await? else {
        return Err(AppError::not_found("图片不存在或已被删除"));
    };
    built
        .store
        .write(
            &remote_path,
            None,
            Some(current.version),
            Some(&format!("删除文章图片：{image}")),
        )
        .await?;
    let mut response = json!({
        "ok": true,
        "storage": config.storage_mode.as_str(),
    });
    if config.storage_mode == StorageMode::Repo {
        response["provider"] = json!("github");
    }
    Ok(json_ok(response))
}

pub async fn get_article_image(
    State(state): State<Arc<AppState>>,
    OriginalUri(uri): OriginalUri,
) -> Result<Response, AppError> {
    let raw_path = uri.path();
    let Some(rest) = raw_path.strip_prefix("/api/writing/images/") else {
        return Err(AppError::bad_request("Invalid image path"));
    };
    let segments = decode_image_segments(rest)?;
    if segments.len() < 2
        || segments
            .iter()
            .any(|segment| invalid_image_segment(segment))
    {
        return Err(AppError::bad_request("Invalid image path"));
    }
    let relative = segments.join("/");
    let extension = relative
        .rsplit_once('.')
        .map(|(_, extension)| format!(".{}", extension.to_ascii_lowercase()))
        .unwrap_or_default();
    let mime = match extension.as_str() {
        ".jpg" | ".jpeg" => "image/jpeg",
        ".png" => "image/png",
        ".webp" => "image/webp",
        ".avif" => "image/avif",
        ".gif" => "image/gif",
        _ => return Err(AppError::bad_request("Unsupported image type")),
    };
    let image_path = format!("{POSTS_DIR}/image/{relative}");
    let config = content_config(&state).await;
    let built = build_store(&state, &config, MirrorPolicy::Default).await?;
    let Some(bytes) = built.store.read_binary(&image_path).await? else {
        return Err(AppError::not_found("Image not found"));
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CACHE_CONTROL, "private, max-age=300")
        .header("x-content-type-options", "nosniff")
        .header("content-security-policy", "default-src 'none'")
        .body(Body::from(bytes))
        .map_err(|_| AppError::internal("图片响应构建失败"))
}
