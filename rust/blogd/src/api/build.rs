use crate::api::{json_status, verify_session_headers};
use crate::error::AppError;
use crate::session::{expected_origin, is_direct_loopback, PeerAddr};
use crate::state::AppState;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use serde_json::{json, Value};
use std::sync::Arc;

pub async fn build_status(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerAddr,
) -> Response {
    let authorized =
        is_direct_loopback(&headers, peer.0) || verify_session_headers(&state, &headers);
    let status = state.build.status().await;
    let enabled = state.build.enabled();
    if !authorized {
        return json_status(
            StatusCode::OK,
            json!({ "enabled": enabled, "state": status.state }),
        );
    }
    if !enabled {
        return json_status(
            StatusCode::OK,
            json!({ "enabled": false, "state": "disabled" }),
        );
    }
    let mut value = serde_json::to_value(status).unwrap_or_else(|_| json!({}));
    if let Some(object) = value.as_object_mut() {
        object.insert("enabled".to_string(), Value::Bool(true));
    }
    json_status(StatusCode::OK, value)
}

pub async fn build_rebuild(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    if !state.build.enabled() {
        return Err(AppError::unavailable(
            "未配置前台重建（SITE_BUILD_COMMAND）",
        ));
    }
    let expected = expected_origin(&headers);
    if let Some(origin) = headers.get(header::ORIGIN) {
        let valid = origin
            .to_str()
            .map(|value| value == expected)
            .unwrap_or(false);
        if !valid {
            return Err(AppError::forbidden("写请求来源无效，请从本站后台重试"));
        }
    }
    if headers
        .get("sec-fetch-site")
        .and_then(|value| value.to_str().ok())
        .map(|value| value.eq_ignore_ascii_case("cross-site"))
        .unwrap_or(false)
    {
        return Err(AppError::forbidden("写请求来源无效，请从本站后台重试"));
    }
    if !verify_session_headers(&state, &headers) {
        return Err(AppError::unauthorized("登录已过期，请重新登录"));
    }
    let result = state.build.request("manual").await?;
    let status = state.build.status().await;
    let status_code = if result.ok {
        StatusCode::OK
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    };
    let mut value = serde_json::to_value(result).unwrap_or_else(|_| json!({}));
    if let Some(object) = value.as_object_mut() {
        object.insert(
            "status".to_string(),
            serde_json::to_value(status).unwrap_or(Value::Null),
        );
    }
    Ok(json_status(status_code, value))
}
