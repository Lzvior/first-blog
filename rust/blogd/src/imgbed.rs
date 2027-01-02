use crate::error::AppError;
use crate::friend_data::friend_web_url;
use crate::session::MAX_IMAGE_BYTES;
use crate::util::random_uuid;
use reqwest::multipart::{Form, Part};
use reqwest::Client;
use serde_json::Value;
use url::Url;

#[derive(Clone, Debug, Default)]
pub struct ImgbedConfig {
    pub base_url: String,
    pub token: String,
}

fn image_extension(mime: &str) -> Option<&'static str> {
    match mime {
        "image/png" => Some("png"),
        "image/jpeg" => Some("jpg"),
        "image/webp" => Some("webp"),
        "image/gif" => Some("gif"),
        "image/avif" => Some("avif"),
        _ => None,
    }
}

fn valid_folder(folder: &str) -> bool {
    !folder.is_empty()
        && folder.split('/').all(|segment| {
            !segment.is_empty()
                && segment.chars().all(|character| {
                    character.is_ascii_alphanumeric() || matches!(character, '_' | '-')
                })
        })
}

/// 上传图片到现有 Cloudflare ImgBed 兼容服务。好友头像走这里，文章图片仍按 Node 契约写内容存储。
pub async fn upload_imgbed_image(
    bytes: &[u8],
    mime_type: &str,
    folder: &str,
    file_name: Option<&str>,
    cfg: &ImgbedConfig,
    http: &Client,
) -> Result<Value, AppError> {
    let Some(extension) = image_extension(mime_type) else {
        return Err(AppError::bad_request("图片格式无效"));
    };
    if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
        return Err(AppError::bad_request("图片不能超过 3 MiB"));
    }
    if cfg.base_url.trim().is_empty() || cfg.token.trim().is_empty() {
        return Err(AppError::unavailable(
            "请先配置 IMGBED_BASE_URL 和 IMGBED_API_TOKEN",
        ));
    }
    let base = friend_web_url(cfg.base_url.trim())
        .ok()
        .filter(|url| url.scheme() == "https")
        .ok_or_else(|| AppError::unavailable("IMGBED_BASE_URL 必须为有效的公网 HTTPS 地址"))?;
    if !valid_folder(folder) {
        return Err(AppError::bad_request("图床上传目录无效"));
    }
    let mut endpoint = base
        .join("/upload")
        .map_err(|_| AppError::unavailable("IMGBED_BASE_URL 必须为有效的公网 HTTPS 地址"))?;
    endpoint
        .query_pairs_mut()
        .append_pair("returnFormat", "full")
        .append_pair("uploadFolder", folder);
    let generated = format!("{}.{}", random_uuid(), extension);
    let name = file_name
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(&generated);
    upload_to_endpoint(
        &endpoint,
        &base,
        cfg.token.trim(),
        bytes,
        mime_type,
        name,
        http,
    )
    .await
}

async fn upload_to_endpoint(
    endpoint: &Url,
    base: &Url,
    token: &str,
    bytes: &[u8],
    mime_type: &str,
    file_name: &str,
    http: &Client,
) -> Result<Value, AppError> {
    let part = Part::bytes(bytes.to_vec())
        .file_name(file_name.to_string())
        .mime_str(mime_type)
        .map_err(|_| AppError::bad_request("图片格式无效"))?;
    let form = Form::new().part("file", part);
    let response = http
        .post(endpoint.clone())
        .bearer_auth(token)
        .multipart(form)
        .send()
        .await
        .map_err(|_| AppError::new(502, "图床上传请求失败，请稍后重试"))?;
    let status = response.status();
    if matches!(status.as_u16(), 401 | 403) {
        return Err(AppError::new(502, "图床认证失败，请检查服务端上传凭据"));
    }
    if !status.is_success() {
        return Err(AppError::new(
            502,
            format!("图床上传失败（HTTP {}）", status.as_u16()),
        ));
    }
    let data: Value = response
        .json()
        .await
        .map_err(|_| AppError::new(502, "图床返回的上传结果格式无效"))?;
    let result = match &data {
        Value::Array(items) => items.first().cloned().unwrap_or(Value::Null),
        other => other.clone(),
    };
    let image = image_address(result.get("publicUrl"), base, true)
        .or_else(|| image_address(result.get("src"), base, false))
        .ok_or_else(|| AppError::new(502, "图床未返回有效的图片地址"))?;
    Ok(serde_json::json!({ "image": image }))
}

fn image_address(value: Option<&Value>, base: &Url, absolute: bool) -> Option<String> {
    let value = value?.as_str()?.trim();
    if value.is_empty() {
        return None;
    }
    if absolute
        && !(value.to_ascii_lowercase().starts_with("http://")
            || value.to_ascii_lowercase().starts_with("https://"))
    {
        return None;
    }
    let resolved = if absolute {
        Url::parse(value).ok()?
    } else {
        base.join(value).ok()?
    };
    friend_web_url(resolved.as_str())
        .ok()
        .map(|url| url.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Bytes;
    use axum::extract::State;
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::post;
    use axum::{Json, Router};
    use reqwest::redirect::Policy;
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    #[derive(Clone)]
    struct Seen {
        authorization: String,
        body: String,
    }

    async fn mock_upload(
        State(seen): State<Arc<Mutex<Option<Seen>>>>,
        headers: HeaderMap,
        body: Bytes,
    ) -> Json<Value> {
        *seen.lock().unwrap() = Some(Seen {
            authorization: headers
                .get("authorization")
                .and_then(|value| value.to_str().ok())
                .unwrap_or("")
                .to_string(),
            body: String::from_utf8_lossy(&body).to_string(),
        });
        Json(json!([{ "publicUrl": "javascript:alert(1)", "src": "/file/avatar.png" }]))
    }

    #[tokio::test]
    async fn multipart_upload_uses_bearer_and_falls_back_to_relative_src() {
        let seen = Arc::new(Mutex::new(None));
        let app = Router::new()
            .route("/upload", post(mock_upload))
            .with_state(seen.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let http = Client::builder().redirect(Policy::none()).build().unwrap();
        let endpoint = Url::parse(&format!(
            "http://{address}/upload?returnFormat=full&uploadFolder=blog/friends/avatars"
        ))
        .unwrap();
        let base = Url::parse("https://image.example.test/").unwrap();
        let result = upload_to_endpoint(
            &endpoint,
            &base,
            "test-only-token",
            b"hello",
            "image/png",
            "avatar.png",
            &http,
        )
        .await
        .unwrap();
        assert_eq!(
            result["image"],
            "https://image.example.test/file/avatar.png"
        );
        let seen = seen.lock().unwrap().clone().unwrap();
        assert_eq!(seen.authorization, "Bearer test-only-token");
        assert!(seen.body.contains("name=\"file\""));
        assert!(seen.body.contains("filename=\"avatar.png\""));
        assert!(seen.body.contains("hello"));
        server.abort();
    }

    #[test]
    fn validation_rejects_bad_mime_size_folder_and_missing_config() {
        let cfg = ImgbedConfig::default();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let http = Client::new();
        let error = runtime
            .block_on(upload_imgbed_image(
                b"hello",
                "image/svg+xml",
                "blog/friends/avatars",
                None,
                &cfg,
                &http,
            ))
            .unwrap_err();
        assert_eq!(error.message, "图片格式无效");
        let error = runtime
            .block_on(upload_imgbed_image(
                &vec![0u8; MAX_IMAGE_BYTES + 1],
                "image/png",
                "blog/friends/avatars",
                None,
                &cfg,
                &http,
            ))
            .unwrap_err();
        assert_eq!(error.message, "图片不能超过 3 MiB");
        let error = runtime
            .block_on(upload_imgbed_image(
                b"hello",
                "image/png",
                "blog/friends/avatars",
                None,
                &cfg,
                &http,
            ))
            .unwrap_err();
        assert_eq!(error.status, StatusCode::SERVICE_UNAVAILABLE);
        let cfg = ImgbedConfig {
            base_url: "http://image.example.test".into(),
            token: "test-only".into(),
        };
        let error = runtime
            .block_on(upload_imgbed_image(
                b"hello",
                "image/png",
                "blog/friends/avatars",
                None,
                &cfg,
                &http,
            ))
            .unwrap_err();
        assert_eq!(error.message, "IMGBED_BASE_URL 必须为有效的公网 HTTPS 地址");
    }
}
