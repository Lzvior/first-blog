use crate::api::{json_ok, read_json_body, verify_session_headers};
use crate::error::AppError;
use crate::session::{
    login_client, request_is_https, set_cookie_header, PeerAddr, MAX_REQUEST_BYTES,
};
use crate::state::AppState;
use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use serde_json::{json, Value};
use std::sync::Arc;

pub async fn login(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    peer: PeerAddr,
    body: Body,
) -> Result<Response, AppError> {
    if !state.auth.has_password() {
        return Err(AppError::unavailable(
            "请先配置 WRITING_PASSWORD 或 WRITING_PASSWORD_HASH",
        ));
    }
    let client = login_client(&headers, &state.proxy, peer.0);
    let retry_after = {
        let mut limiter = state
            .login_limiter
            .lock()
            .map_err(|_| AppError::internal("登录限流器不可用"))?;
        limiter.consume(&client)
    };
    if let Some(seconds) = retry_after {
        let mut response = json_response_private(
            StatusCode::TOO_MANY_REQUESTS,
            json!({"error": "登录尝试过多，请稍后重试"}),
        );
        if let Ok(value) = HeaderValue::from_str(&seconds.to_string()) {
            response.headers_mut().insert("retry-after", value);
        }
        return Ok(response);
    }
    let body = read_json_body(
        &headers,
        body,
        MAX_REQUEST_BYTES,
        "请求体过大，图片上限为 3 MiB",
    )
    .await?;
    let password = body
        .as_ref()
        .and_then(|body| body.get("password"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if password.is_empty() || !state.auth.verify_password(password) {
        return Err(AppError::unauthorized("密码不正确"));
    }
    let token = state.auth.sign_session();
    let secure = request_is_https(&headers);
    let mut response = json_ok(session_info(&state).await);
    response
        .headers_mut()
        .insert(header::SET_COOKIE, set_cookie_header(&token, secure));
    Ok(response)
}

pub async fn logout(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let secure = request_is_https(&headers);
    let mut response = json_ok(json!({"ok": true, "authenticated": false}));
    response
        .headers_mut()
        .insert(header::SET_COOKIE, set_cookie_header("", secure));
    let _ = &state;
    response
}

pub async fn session(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    if !verify_session_headers(&state, &headers) {
        return Err(AppError::unauthorized("登录已过期，请重新登录"));
    }
    Ok(json_ok(session_info(&state).await))
}

pub async fn session_info(state: &AppState) -> Value {
    let config = state.content.read().await.clone();
    let active = config.active_provider_config();
    json!({
        "authenticated": true,
        "mode": "deployed",
        "storage": config.storage_mode.as_str(),
        "mirror": config.mirror.map(|provider| provider.as_str()),
        "provider": config.provider.as_str(),
        "repo": active.repo,
        "branch": active.branch,
        "tokenReady": active.token_ready(),
    })
}

fn json_response_private(status: StatusCode, value: Value) -> Response {
    crate::error::json_response(status, value, "private, no-store")
}
