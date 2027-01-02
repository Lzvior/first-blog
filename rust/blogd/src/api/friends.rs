use crate::api::{content_config, json_ok, query_param, read_json_body};
use crate::error::AppError;
use crate::session::MAX_REQUEST_BYTES;
use crate::state::AppState;
use crate::store::{build_store, MirrorPolicy};
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, Uri};
use axum::response::Response;
use serde_json::json;
use std::sync::Arc;

pub async fn list_applications(State(state): State<Arc<AppState>>) -> Result<Response, AppError> {
    let result = state.friends.list().await?;
    Ok(json_ok(result))
}

pub async fn review_application(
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
    let action = body
        .get("action")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let id = body
        .get("id")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let reject_reason = body
        .get("rejectReason")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string();
    if id.is_empty() {
        return Err(AppError::bad_request("缺少申请 id"));
    }
    if !matches!(action.as_str(), "approve" | "reject") {
        return Err(AppError::bad_request("操作类型无效"));
    }
    let store = if action == "approve" {
        let config = content_config(&state).await;
        Some(
            build_store(&state, &config, MirrorPolicy::Default)
                .await?
                .store,
        )
    } else {
        None
    };
    let result = state
        .friends
        .review(&action, &id, &reject_reason, store)
        .await?;
    Ok(json_ok(result))
}

pub async fn delete_application(
    State(state): State<Arc<AppState>>,
    uri: Uri,
) -> Result<Response, AppError> {
    let id = query_param(&uri, "id").unwrap_or_default();
    let result = state.friends.delete(&id).await?;
    Ok(json_ok(result))
}
