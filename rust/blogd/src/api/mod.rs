pub mod auth;
pub mod build;
pub mod content;
pub mod friends;
pub mod images;
pub mod posts;
pub mod public;
pub mod settings;

use crate::config::ContentConfig;
use crate::error::{json_response, AppError};
use crate::session::{cookie_session, same_origin_ok};
use crate::state::AppState;
use axum::body::{to_bytes, Body};
use axum::extract::{DefaultBodyLimit, OriginalUri, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, MethodRouter};
use axum::Router;
use percent_encoding::percent_decode_str;
use serde_json::{json, Map, Value};
use std::sync::Arc;

pub fn json_ok(value: Value) -> Response {
    json_response(StatusCode::OK, value, "private, no-store")
}

pub fn json_status(status: StatusCode, value: Value) -> Response {
    json_response(status, value, "no-store")
}

pub async fn content_config(state: &AppState) -> ContentConfig {
    state.content.read().await.clone()
}

pub fn verify_session_headers(state: &AppState, headers: &HeaderMap) -> bool {
    cookie_session(headers)
        .map(|token| state.auth.verify_session(&token))
        .unwrap_or(false)
}

pub fn query_param(uri: &Uri, key: &str) -> Option<String> {
    uri.query().and_then(|query| {
        url::form_urlencoded::parse(query.as_bytes())
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.into_owned())
    })
}

pub fn query_object(uri: &Uri) -> Value {
    let mut object = Map::new();
    if let Some(query) = uri.query() {
        for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
            object.insert(key.into_owned(), Value::String(value.into_owned()));
        }
    }
    Value::Object(object)
}

pub async fn read_json_body(
    headers: &HeaderMap,
    body: Body,
    limit: usize,
    too_large_message: &str,
) -> Result<Option<Value>, AppError> {
    if let Some(length) = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
    {
        if length > limit as u64 {
            return Err(AppError::too_large(too_large_message));
        }
    }
    let bytes = to_bytes(body, limit)
        .await
        .map_err(|_| AppError::too_large(too_large_message))?;
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Object(_)) | Ok(Value::Array(_)) => Ok(Some(
            serde_json::from_slice(&bytes).expect("already parsed"),
        )),
        _ => Ok(None),
    }
}

pub fn add_header(response: &mut Response, name: &'static str, value: &str) {
    if let Ok(value) = HeaderValue::from_str(value) {
        response.headers_mut().insert(name, value);
    }
}

fn route_both(
    router: Router<Arc<AppState>>,
    path: &str,
    make: impl Fn() -> MethodRouter<Arc<AppState>>,
) -> Router<Arc<AppState>> {
    let trailing = format!("{path}/");
    router.route(path, make()).route(&trailing, make())
}

pub fn router(state: Arc<AppState>) -> Router {
    let mut router = Router::new()
        .route("/healthz", get(healthz))
        .route("/api/build/status", get(build::build_status))
        .route("/api/build/rebuild", post(build::build_rebuild))
        .route(
            "/api/public/friend-apply",
            post(public::friend_apply).options(public::friend_apply_options),
        )
        .route(
            "/api/public/friend-apply/",
            post(public::friend_apply).options(public::friend_apply_options),
        )
        .route(
            "/api/friend-status",
            get(public::friend_status).options(public::friend_status_options),
        )
        .route(
            "/api/friend-status/",
            get(public::friend_status).options(public::friend_status_options),
        );
    router = route_both(router, "/api/writing/auth", || post(auth::login));
    router = route_both(router, "/api/writing/logout", || post(auth::logout));
    router = route_both(router, "/api/writing/session", || get(auth::session));
    router = route_both(router, "/api/writing/posts", || {
        get(posts::get_posts)
            .post(posts::save_post)
            .put(posts::save_post)
            .delete(posts::delete_post)
    });
    router = route_both(router, "/api/writing/images", || {
        post(images::upload_article_image).delete(images::delete_article_image)
    });
    router = router.route(
        "/api/writing/images/{*path}",
        get(images::get_article_image),
    );
    router = route_both(router, "/api/writing/content/{module}", || {
        get(content::content)
            .post(content::content)
            .put(content::content)
            .delete(content::content)
    });
    router = route_both(router, "/api/writing/content/{module}/images", || {
        post(content::content_images)
    });
    router = route_both(router, "/api/writing/settings/{module}", || {
        get(content::content)
            .post(content::content)
            .put(content::content)
            .delete(content::content)
    });
    router = route_both(router, "/api/writing/settings/{module}/images", || {
        post(content::content_images)
    });
    router = route_both(router, "/api/writing/site-settings", || {
        get(settings::get_site_settings)
            .post(settings::save_site_settings)
            .put(settings::save_site_settings)
    });
    router = route_both(router, "/api/writing/site-settings/sync", || {
        post(settings::sync_site_settings)
    });
    router = route_both(router, "/api/writing/friend-applications", || {
        get(friends::list_applications)
            .post(friends::review_application)
            .delete(friends::delete_application)
    });
    router = route_both(router, "/api/writing/audio", || post(content::audio_todo));

    router
        .fallback(fallback)
        .layer(DefaultBodyLimit::disable())
        .layer(middleware::from_fn_with_state(
            state.clone(),
            trigger_build_after_write,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            require_writing_session,
        ))
        .layer(middleware::from_fn(same_origin_guard))
        .layer(middleware::from_fn_with_state(state.clone(), public_cors))
        .with_state(state)
}

async fn healthz(State(state): State<Arc<AppState>>) -> Response {
    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "ui": state.ui_dir.join("index.html").is_file(),
        }),
        "no-store",
    )
}

async fn same_origin_guard(request: Request, next: Next) -> Response {
    let path = request.uri().path();
    let writing = path == "/api/writing" || path.starts_with("/api/writing/");
    if writing
        && !matches!(
            request.method(),
            &Method::GET | &Method::HEAD | &Method::OPTIONS
        )
        && !same_origin_ok(request.headers())
    {
        return AppError::forbidden("写请求来源无效，请从本站后台重试").into_response();
    }
    next.run(request).await
}

async fn require_writing_session(
    State(state): State<Arc<AppState>>,
    request: Request,
    next: Next,
) -> Response {
    let path = request.uri().path();
    let writing = path == "/api/writing" || path.starts_with("/api/writing/");
    if writing {
        let normalized = path.trim_end_matches('/');
        let public_route = normalized == "/api/writing/auth" || normalized == "/api/writing/logout";
        if !public_route && !verify_session_headers(&state, request.headers()) {
            return AppError::unauthorized("登录已过期，请重新登录").into_response();
        }
    }
    next.run(request).await
}

async fn trigger_build_after_write(
    State(state): State<Arc<AppState>>,
    request: Request,
    next: Next,
) -> Response {
    let method = request.method().clone();
    let path = request.uri().path().to_string();
    let response = next.run(request).await;
    if matches!(method, Method::GET | Method::HEAD | Method::OPTIONS)
        || !response.status().is_success()
        || !path.starts_with("/api/writing")
    {
        return response;
    }
    let normalized = path.trim_end_matches('/');
    let excluded = normalized == "/api/writing/auth"
        || normalized == "/api/writing/logout"
        || normalized == "/api/writing/site-settings"
        || normalized.starts_with("/api/writing/site-settings/");
    if excluded {
        return response;
    }
    let is_server = state.content.read().await.storage_mode == crate::config::StorageMode::Server;
    if is_server && state.build.enabled() {
        let reason = format!("{} {}", method.as_str(), path);
        let build = state.build.clone();
        tokio::spawn(async move {
            if let Err(error) = build.request(reason).await {
                eprintln!("[blogd] 前台重建失败: {}", error.message);
            }
        });
    }
    response
}

async fn public_cors(State(state): State<Arc<AppState>>, request: Request, next: Next) -> Response {
    let path = request.uri().path();
    let apply = path == "/api/public/friend-apply"
        || path == "/api/public/friend-apply/"
        || path == "/api/friend-status"
        || path == "/api/friend-status/";
    let apply_headers = path.starts_with("/api/public/friend-apply");
    let methods = if apply_headers {
        "POST, OPTIONS"
    } else {
        "GET, OPTIONS"
    };
    let origin = state.public_allowed_origin.clone();
    let mut response = next.run(request).await;
    if apply {
        add_header(&mut response, "access-control-allow-origin", &origin);
        add_header(&mut response, "access-control-allow-methods", methods);
        if apply_headers {
            add_header(
                &mut response,
                "access-control-allow-headers",
                "Content-Type, Accept",
            );
        }
    }
    response
}

async fn fallback(
    State(state): State<Arc<AppState>>,
    method: Method,
    OriginalUri(uri): OriginalUri,
) -> Response {
    let path = uri.path();
    if path == "/api" || path.starts_with("/api/") {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({"error": "Not found"}),
            "no-store",
        );
    }
    if method != Method::GET && method != Method::HEAD {
        return json_response(
            StatusCode::NOT_FOUND,
            json!({"error": "Not found"}),
            "no-store",
        );
    }
    serve_static(&state.ui_dir, path, method == Method::HEAD).await
}

async fn serve_static(ui_dir: &std::path::Path, raw_path: &str, head_only: bool) -> Response {
    let decoded = percent_decode_str(raw_path)
        .decode_utf8()
        .map(|value| value.into_owned())
        .unwrap_or_else(|_| raw_path.to_string());
    let relative = decoded.trim_start_matches('/');
    let segments: Vec<&str> = relative
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    if segments.iter().any(|segment| {
        *segment == "." || *segment == ".." || segment.contains('\\') || segment.contains('\0')
    }) {
        return not_found_text();
    }
    let index = ui_dir.join("index.html");
    let mut target = if relative.is_empty() || relative == "index.html" {
        index.clone()
    } else {
        ui_dir.join(segments.join("/"))
    };
    let mut relative_target = relative.to_string();
    match tokio::fs::metadata(&target).await {
        Ok(metadata) if metadata.is_file() => {}
        _ => {
            target = index.clone();
            relative_target = "index.html".to_string();
        }
    }
    let Ok(bytes) = tokio::fs::read(&target).await else {
        return not_found_text();
    };
    let extension = target
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mime = match extension.as_str() {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "gif" => "image/gif",
        "json" => "application/json; charset=utf-8",
        "txt" => "text/plain; charset=utf-8",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "map" => "application/json",
        _ => "application/octet-stream",
    };
    let hashed_asset = relative_target.starts_with("assets/")
        || relative_target.starts_with("_astro/")
        || extension == "js"
        || extension == "css";
    let cache = if hashed_asset {
        "public, max-age=31536000, immutable"
    } else {
        "no-store"
    };
    let body = if head_only {
        Body::empty()
    } else {
        Body::from(bytes.clone())
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CONTENT_LENGTH, bytes.len().to_string())
        .header(header::CACHE_CONTROL, cache)
        .body(body)
        .unwrap_or_else(|_| not_found_text())
}

fn not_found_text() -> Response {
    Response::builder()
        .status(StatusCode::NOT_FOUND)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(Body::from("Not found"))
        .unwrap_or_else(|_| Response::new(Body::empty()))
}
