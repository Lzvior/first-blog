use crate::error::AppError;
use crate::frontmatter::{
    format_date, get, get_string, is_truthy, js_string, parse_markdown, stringify_markdown,
};
use crate::imgbed::{upload_imgbed_image, ImgbedConfig};
use crate::paths::{
    is_markdown_file, is_valid_segment, valid_file_path, valid_iso_date, POSTS_DIR,
};
use crate::session::MAX_IMAGE_BYTES;
use crate::store::ContentStore;
use crate::util::{random_uuid, truncate_chars};
use crate::validation::validate_content_source;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use base64::Engine;
use chrono::{Local, Utc};
use reqwest::Client;
use serde_json::{json, Map, Value};
use serde_yaml::{Mapping, Value as YamlValue};

#[derive(Clone, Copy, Debug)]
pub struct ModuleConfig {
    pub root: Option<&'static str>,
    pub file: Option<&'static str>,
}

pub fn module_config(module: &str) -> Option<ModuleConfig> {
    let directory = |root| {
        Some(ModuleConfig {
            root: Some(root),
            file: None,
        })
    };
    let file = |path| {
        Some(ModuleConfig {
            root: None,
            file: Some(path),
        })
    };
    match module {
        "dynamic" => directory("src/content/dynamic"),
        "notebooks" => directory("src/content/life/notebooks"),
        "places" => directory("src/content/life/places"),
        "routines" => directory("src/content/life/routines"),
        "friends" => file("src/data/friends.json"),
        "navigation" => file("src/data/navigation.json"),
        "gallery" => file("src/data/gallery.json"),
        "sponsors" => file("src/data/sponsors.json"),
        "feeds" => file("src/data/feeds.json"),
        "sidebar" => file("src/data/sidebar.json"),
        "announcements" => file("src/data/announcements.json"),
        _ => None,
    }
}

pub async fn execute_content(
    store: &dyn ContentStore,
    module: &str,
    method: &str,
    body: &Value,
) -> Result<Value, AppError> {
    let config = module_config(module).ok_or_else(|| AppError::not_found("未知内容模块"))?;
    let body_file = body.get("file").and_then(Value::as_str);
    if method == "GET" && body_file.is_none() && config.file.is_none() {
        let root = config.root.expect("directory module has root");
        let files = store.list(root).await?;
        let items = files
            .into_iter()
            .map(|file| json!({ "file": file.strip_prefix(&format!("{root}/")).unwrap_or(&file) }))
            .collect::<Vec<_>>();
        return Ok(json!({ "items": items }));
    }

    let file = if config.file.is_some() {
        "list.json".to_string()
    } else {
        body_file.unwrap_or("").to_string()
    };
    if !valid_file_path(&file) || (config.file.is_none() && !is_markdown_file(&file)) {
        return Err(AppError::bad_request(
            "路径无效，仅支持 Markdown 或 MDX 文件",
        ));
    }
    let destination = match config.file {
        Some(path) => path.to_string(),
        None => format!(
            "{}/{}",
            config.root.expect("directory module has root"),
            file
        ),
    };
    let current = store.read(&destination).await?;
    if method == "GET" {
        let Some(current) = current else {
            return Err(AppError::not_found("文件不存在"));
        };
        return Ok(json!({
            "file": file,
            "source": current.source,
            "version": current.version,
        }));
    }
    if !matches!(method, "POST" | "PUT" | "DELETE") {
        return Err(AppError::new(405, "不支持的请求方法"));
    }
    if config.file.is_some() && method != "PUT" {
        return Err(AppError::bad_request("列表只能整体保存，清空请保存空数组"));
    }
    if method == "POST" {
        if current.is_some() {
            return Err(AppError::conflict("版本冲突，请重新读取后合并"));
        }
    } else {
        let version = body
            .get("version")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty());
        if current.is_none()
            || version.is_none()
            || Some(version.unwrap()) != current.as_ref().map(|file| file.version.as_str())
        {
            return Err(AppError::conflict("版本冲突，请重新读取后合并"));
        }
    }

    let bytes = if method == "DELETE" {
        None
    } else {
        let source = body
            .get("source")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::bad_request("内容不能为空或超过 1 MB"))?;
        let normalized = validate_content_source(module, source)?;
        Some(
            normalized
                .unwrap_or_else(|| source.to_string())
                .into_bytes(),
        )
    };
    let saved = store
        .write(&destination, bytes, current.map(|file| file.version), None)
        .await?;
    let mut response = Map::new();
    response.insert("ok".to_string(), Value::Bool(true));
    response.insert("file".to_string(), Value::String(file));
    if let Some(version) = saved.version {
        response.insert("version".to_string(), Value::String(version));
    }
    if let Some(commit) = saved.commit {
        if let Ok(value) = serde_json::to_value(commit) {
            response.insert("commit".to_string(), value);
        }
    }
    if let Some(mirror) = saved.mirror {
        response.insert("mirror".to_string(), mirror);
    }
    Ok(Value::Object(response))
}

pub struct ArticleImageUpload {
    pub slug: String,
    pub bytes: Vec<u8>,
    pub extension: &'static str,
}

fn parse_image_data_url(data_url: &str) -> Option<(&'static str, Vec<u8>)> {
    let rest = data_url.strip_prefix("data:")?;
    let (mime, payload) = rest.split_once(";base64,")?;
    let (mime, _extension) = match mime {
        "image/png" => ("image/png", "png"),
        "image/jpeg" => ("image/jpeg", "jpg"),
        "image/webp" => ("image/webp", "webp"),
        "image/gif" => ("image/gif", "gif"),
        "image/avif" => ("image/avif", "avif"),
        _ => return None,
    };
    if payload.is_empty()
        || !payload.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '+' | '/' | '=')
        })
    {
        return None;
    }
    let first_padding = payload.find('=').unwrap_or(payload.len());
    let padding = &payload[first_padding..];
    if padding.len() > 2 || padding.chars().any(|character| character != '=') {
        return None;
    }
    let bytes = if padding.is_empty() {
        STANDARD_NO_PAD.decode(payload).ok()?
    } else {
        STANDARD.decode(payload).ok()?
    };
    Some((mime, bytes))
}

fn parse_image_data_url_with_extension(data_url: &str) -> Option<(String, &'static str, Vec<u8>)> {
    let rest = data_url.strip_prefix("data:")?;
    let (mime, payload) = rest.split_once(";base64,")?;
    let extension = match mime {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/avif" => "avif",
        _ => return None,
    };
    let normalized = format!("data:{mime};base64,{payload}");
    let (_, bytes) = parse_image_data_url(&normalized)?;
    Some((mime.to_string(), extension, bytes))
}

pub fn resolve_article_image_upload(body: &Value) -> Option<ArticleImageUpload> {
    let slug = body
        .get("slug")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if slug.is_empty() || !is_valid_segment(slug) {
        return None;
    }
    let data_url = body.get("dataUrl").and_then(Value::as_str).unwrap_or("");
    let (_, extension, bytes) = parse_image_data_url_with_extension(data_url)?;
    if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
        return None;
    }
    Some(ArticleImageUpload {
        slug: slug.to_string(),
        bytes,
        extension,
    })
}

pub fn article_image_timestamp() -> String {
    Local::now().format("%Y%m%d%H%M%S").to_string()
}

pub fn article_image_file_name(slug: &str, extension: &str) -> String {
    format!(
        "{slug}-{}-{}.{}",
        article_image_timestamp(),
        random_uuid(),
        extension
    )
}

pub async fn upload_content_image(
    store: Option<&dyn ContentStore>,
    module: &str,
    body: &Value,
    imgbed: &ImgbedConfig,
    http: &Client,
) -> Result<Value, AppError> {
    if module_config(module).is_none() {
        return Err(AppError::not_found("未知内容模块"));
    }
    let data_url = body.get("dataUrl").and_then(Value::as_str).unwrap_or("");
    let Some((mime, extension, bytes)) = parse_image_data_url_with_extension(data_url) else {
        return Err(AppError::bad_request("图片格式无效"));
    };
    if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
        return Err(AppError::bad_request("图片不能超过 3 MiB"));
    }
    if module == "friends" {
        return upload_imgbed_image(&bytes, &mime, "blog/friends/avatars", None, imgbed, http)
            .await;
    }
    let store = store.ok_or_else(|| AppError::internal("缺少内容存储"))?;
    let mut directory = format!("uploads/{module}");
    if module == "gallery" {
        let album = body
            .get("album")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if !valid_file_path(album) || album.contains('/') {
            return Err(AppError::bad_request("请填写相册 ID"));
        }
        let albums = store.read("src/data/gallery.json").await?;
        let valid_album = albums
            .and_then(|albums| serde_json::from_str::<Value>(&albums.source).ok())
            .and_then(|value| {
                value.as_array().map(|items| {
                    items
                        .iter()
                        .any(|item| item.get("id").and_then(Value::as_str) == Some(album))
                })
            })
            .unwrap_or(false);
        if !valid_album {
            return Err(AppError::bad_request("请先保存相册元数据"));
        }
        directory = format!("gallery/{album}");
    }
    let file = format!("{directory}/{}.{}", random_uuid(), extension);
    store
        .write(&format!("public/{file}"), Some(bytes), None, None)
        .await?;
    Ok(json!({ "image": format!("/{file}") }))
}

pub fn article_date_error(body: &Value) -> Option<String> {
    let published = body.get("published").and_then(Value::as_str);
    if !published.map(valid_iso_date).unwrap_or(false) {
        return Some(
            "Published date is required (YYYY-MM-DD), and must be a valid calendar date"
                .to_string(),
        );
    }
    if let Some(updated) = body.get("updated") {
        let skip = updated.is_null() || updated.as_str() == Some("");
        if !skip {
            let valid = updated.as_str().map(valid_iso_date).unwrap_or(false);
            if !valid {
                return Some("Updated date must be a valid calendar date (YYYY-MM-DD)".to_string());
            }
        }
    }
    None
}

pub fn parse_post_meta(file: &str, version: &str, markdown: &str) -> Option<Value> {
    let parsed = parse_markdown(markdown).ok()?;
    let data = &parsed.data;
    let title = get_string(data, "title")
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| file.to_string());
    let tags = match get(data, "tags") {
        Some(YamlValue::Sequence(values)) => values
            .iter()
            .map(|value| js_string(Some(value)))
            .collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    Some(json!({
        "file": file,
        "version": version,
        "title": title,
        "published": format_date(get(data, "published")),
        "draft": matches!(get(data, "draft"), Some(YamlValue::Bool(true))),
        "category": js_string(get(data, "category")),
        "tags": tags,
        "description": js_string(get(data, "description")),
    }))
}

pub fn parse_post_detail(file: &str, version: &str, markdown: &str) -> Value {
    let parsed = parse_markdown(markdown).ok();
    let (data, content) = match parsed {
        Some(parsed) => (parsed.data, parsed.content),
        None => (Mapping::new(), markdown.to_string()),
    };
    let tags = match get(&data, "tags") {
        Some(YamlValue::Sequence(values)) => values
            .iter()
            .map(|value| js_string(Some(value)))
            .collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    json!({
        "file": file,
        "version": version,
        "frontmatter": {
            "title": js_string(get(&data, "title")),
            "published": format_date(get(&data, "published")),
            "updated": format_date(get(&data, "updated")),
            "description": js_string(get(&data, "description")),
            "image": js_string(get(&data, "image")),
            "tags": tags,
            "category": js_string(get(&data, "category")),
            "draft": matches!(get(&data, "draft"), Some(YamlValue::Bool(true))),
            "lang": js_string(get(&data, "lang")),
        },
        "content": content,
    })
}

/// 与 Node `buildMarkdown` 一致：保留未知 Frontmatter 字段，覆盖文章编辑字段。
pub fn build_markdown(body: &Value, content: &str, existing: Mapping) -> Result<String, AppError> {
    let mut data = existing;
    let title = body
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let published = body
        .get("published")
        .and_then(Value::as_str)
        .map(|value| value.chars().take(10).collect::<String>())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| Utc::now().format("%Y-%m-%d").to_string());
    let description = body
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let image = body
        .get("image")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let tags = body
        .get("tags")
        .and_then(Value::as_array)
        .map(|tags| {
            tags.iter()
                .map(|tag| match tag {
                    Value::String(value) => value.clone(),
                    Value::Null => "null".to_string(),
                    Value::Bool(value) => value.to_string(),
                    Value::Number(value) => value.to_string(),
                    _ => String::new(),
                })
                .filter(|tag| !tag.is_empty())
                .map(YamlValue::String)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let category = body
        .get("category")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let draft = matches!(body.get("draft"), Some(Value::Bool(true)));
    let lang = match body.get("lang") {
        Some(Value::Null) | None => match get(&data, "lang") {
            Some(YamlValue::Null) | None => String::new(),
            Some(value) => js_string(Some(value)),
        },
        Some(Value::String(value)) => value.clone(),
        Some(Value::Bool(value)) => value.to_string(),
        Some(Value::Number(value)) => value.to_string(),
        Some(_) => String::new(),
    };
    let updated = body
        .get("updated")
        .and_then(Value::as_str)
        .map(|value| value.chars().take(10).collect::<String>())
        .unwrap_or_default();

    let insert = |data: &mut Mapping, key: &str, value: YamlValue| {
        data.insert(YamlValue::String(key.to_string()), value);
    };
    insert(&mut data, "title", YamlValue::String(title));
    insert(&mut data, "published", YamlValue::String(published));
    insert(&mut data, "description", YamlValue::String(description));
    insert(&mut data, "image", YamlValue::String(image));
    insert(&mut data, "tags", YamlValue::Sequence(tags));
    insert(&mut data, "category", YamlValue::String(category));
    insert(&mut data, "draft", YamlValue::Bool(draft));
    insert(&mut data, "lang", YamlValue::String(lang));
    if updated.is_empty() {
        data.remove(YamlValue::String("updated".to_string()));
    } else {
        insert(&mut data, "updated", YamlValue::String(updated));
    }
    let markdown = stringify_markdown(content, &data).map_err(AppError::internal)?;
    Ok(markdown)
}

pub fn normalize_post_file_param(file: &str) -> String {
    file.trim().replace('\\', "/")
}

pub fn post_path_for(file: &str) -> String {
    format!("{POSTS_DIR}/{file}")
}

pub fn post_detail_response(file: &str, version: &str, markdown: &str) -> Value {
    parse_post_detail(file, version, markdown)
}

pub fn truncate_text(value: &str, max: usize) -> String {
    truncate_chars(value, max)
}

pub fn is_truthy_value(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(value)) => *value,
        Some(Value::Number(number)) => number.as_f64().map(|value| value != 0.0).unwrap_or(false),
        Some(Value::String(value)) => !value.is_empty(),
        Some(Value::Array(values)) => !values.is_empty(),
        Some(Value::Object(values)) => !values.is_empty(),
    }
}

pub fn yaml_truthy(value: Option<&YamlValue>) -> bool {
    is_truthy(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_markdown_preserves_custom_fields_and_dates() {
        let existing = parse_markdown(
            "---\ntitle: Existing\npassword: secret\ncomment: false\ncustom:\n  keep: true\nlang: zh-CN\n---\nbody",
        )
        .unwrap()
        .data;
        let body = json!({"title":"changed","published":"2026-09-19","content":"body"});
        let markdown = build_markdown(&body, "body", existing).unwrap();
        let parsed = parse_markdown(&markdown).unwrap();
        assert_eq!(
            get_string(&parsed.data, "password").as_deref(),
            Some("secret")
        );
        assert_eq!(get_string(&parsed.data, "lang").as_deref(), Some("zh-CN"));
        assert!(markdown.contains("custom:"));
        assert!(markdown.contains("published: 2026-09-19"));
    }

    #[test]
    fn data_url_validation_enforces_mime_and_size() {
        assert!(parse_image_data_url_with_extension("data:image/png;base64,aGVsbG8=").is_some());
        assert!(
            parse_image_data_url_with_extension("data:image/svg+xml;base64,aGVsbG8=").is_none()
        );
        let upload = resolve_article_image_upload(&json!({
            "slug":"note", "dataUrl":"data:image/png;base64,aGVsbG8="
        }))
        .unwrap();
        assert_eq!(upload.extension, "png");
        assert_eq!(upload.bytes, b"hello");
        let too_big = STANDARD.encode(vec![0u8; MAX_IMAGE_BYTES + 1]);
        assert!(resolve_article_image_upload(&json!({
            "slug":"note", "dataUrl":format!("data:image/png;base64,{too_big}")
        }))
        .is_none());
    }

    #[test]
    fn article_dates_must_be_real_calendar_dates() {
        for body in [
            json!({"published":"2026-02-30"}),
            json!({"published":"2026-10-02","updated":"invalid"}),
            json!({"published":"2026-10-02","updated":"2026-02-30"}),
        ] {
            assert!(article_date_error(&body).is_some());
        }
        assert!(article_date_error(&json!({"published":"2026-10-02","updated":""})).is_none());
    }

    #[test]
    fn post_meta_and_detail_parse_frontmatter() {
        let source = "---\ntitle: Inside\npublished: 2026-12-15\ntags: [rust, blog]\ncustom: keep\n---\nbody";
        let meta = parse_post_meta("inside.md", "v1", source).unwrap();
        assert_eq!(meta["title"], "Inside");
        assert_eq!(meta["tags"], json!(["rust", "blog"]));
        let detail = parse_post_detail("inside.md", "v1", source);
        assert_eq!(detail["frontmatter"]["title"], "Inside");
        assert_eq!(detail["content"], "body");
    }
}
