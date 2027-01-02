use crate::api::content_config;
use crate::error::{json_response, AppError};
use crate::friend_status::FRIEND_STATUS_CACHE_CONTROL;
use crate::session::{login_client, PeerAddr};
use crate::state::AppState;
use axum::body::{to_bytes, Body};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::Value;
use std::sync::Arc;

const MAX_FRIEND_APPLY_BODY: usize = 32 * 1024;

pub async fn friend_apply(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerAddr,
    body: Body,
) -> Result<Response, AppError> {
    let bytes = to_bytes(body, MAX_FRIEND_APPLY_BODY)
        .await
        .map_err(|_| AppError::too_large("提交内容过大或格式无效"))?;
    let body: Value =
        serde_json::from_slice(&bytes).map_err(|_| AppError::bad_request("请求格式错误"))?;
    if !body.is_object() {
        return Err(AppError::bad_request("提交内容过大或格式无效"));
    }
    let client = login_client(&headers, &state.proxy, peer.0);
    let result = state.friends.submit(&body, &client).await?;
    Ok(json_response(StatusCode::CREATED, result, "no-store"))
}

pub async fn friend_apply_options() -> Response {
    StatusCode::NO_CONTENT.into_response()
}

pub async fn friend_status(State(state): State<Arc<AppState>>) -> Result<Response, AppError> {
    let config = content_config(&state).await;
    let report = state
        .friend_status
        .read(&config.github.repo, &config.github.token)
        .await?;
    Ok(json_response(
        StatusCode::OK,
        report,
        FRIEND_STATUS_CACHE_CONTROL,
    ))
}

pub async fn friend_status_options() -> Response {
    StatusCode::NO_CONTENT.into_response()
}
