use crate::api::{content_config, json_ok, read_json_body};
use crate::error::AppError;
use crate::session::MAX_REQUEST_BYTES;
use crate::settings::{save_site_settings as persist_site_settings, site_settings_json};
use crate::state::AppState;
use axum::body::Body;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::Response;
use serde_json::json;
use std::sync::Arc;

pub async fn get_site_settings(State(state): State<Arc<AppState>>) -> Response {
    let config = content_config(&state).await;
    json_ok(site_settings_json(&config, state.build.enabled()))
}

pub async fn save_site_settings(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, AppError> {
    let body = read_json_body(
        &headers,
        body,
        MAX_REQUEST_BYTES,
        "请求体过大，图片上限为 3 MiB",
    )
    .await?
    .unwrap_or_else(|| json!({}));
    let result = persist_site_settings(&state, &body).await?;
    Ok(json_ok(result))
}

pub async fn sync_site_settings() -> Result<Response, AppError> {
    Err(AppError::not_implemented(
        "服务器内容手动同步尚未实现（TODO：GitHub writeBatch / 多文件提交）",
    ))
}
