use crate::api::{content_config, json_ok, query_object, read_json_body};
use crate::content::{execute_content, upload_content_image};
use crate::error::AppError;
use crate::session::MAX_REQUEST_BYTES;
use crate::state::AppState;
use crate::store::{build_store, MirrorPolicy};
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, Method, Uri};
use axum::response::Response;
use serde_json::{json, Value};
use std::sync::Arc;

const TOO_LARGE: &str = "请求体过大，图片上限为 3 MiB";

pub async fn content(
    State(state): State<Arc<AppState>>,
    Path(module): Path<String>,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
    body: Body,
) -> Result<Response, AppError> {
    let body = if method == Method::GET {
        query_object(&uri)
    } else {
        read_json_body(&headers, body, MAX_REQUEST_BYTES, TOO_LARGE)
            .await?
            .unwrap_or_else(|| json!({}))
    };
    let config = content_config(&state).await;
    let built = build_store(&state, &config, MirrorPolicy::Default).await?;
    let result = execute_content(built.store.as_ref(), &module, method.as_str(), &body).await?;
    Ok(json_ok(result))
}

pub async fn content_images(
    State(state): State<Arc<AppState>>,
    Path(module): Path<String>,
    method: Method,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, AppError> {
    if method != Method::POST {
        return Err(AppError::new(405, "Method not allowed"));
    }
    let body = read_json_body(&headers, body, MAX_REQUEST_BYTES, TOO_LARGE)
        .await?
        .unwrap_or_else(|| json!({}));
    if module == "friends" {
        let result =
            upload_content_image(None, "friends", &body, &state.imgbed, &state.imgbed_http).await?;
        return Ok(json_ok(result));
    }
    let config = content_config(&state).await;
    let built = build_store(&state, &config, MirrorPolicy::Default).await?;
    let result = upload_content_image(
        Some(built.store.as_ref()),
        &module,
        &body,
        &state.imgbed,
        &state.imgbed_http,
    )
    .await?;
    Ok(json_ok(result))
}

pub async fn audio_todo() -> Result<Response, AppError> {
    let _ = Value::Null;
    Err(AppError::not_implemented(
        "音频上传尚未实现（TODO：音频格式校验、存储/图床适配与大小限制）",
    ))
}
