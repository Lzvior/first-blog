use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use blogd::api::router;
use blogd::config::Config;
use blogd::state::AppState;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::sync::Arc;
use tempfile::TempDir;
use tower::ServiceExt;

const PASSWORD: &str = "routes-test-password";
const HOST: &str = "admin.example.test";

fn test_state(root: &TempDir, extra: &[(&str, &str)]) -> Arc<AppState> {
    let mut values: Vec<(String, String)> = vec![
        ("WRITING_PASSWORD".to_string(), PASSWORD.to_string()),
        ("WRITING_STORAGE_MODE".to_string(), "server".to_string()),
        (
            "WRITING_SERVER_ROOT".to_string(),
            root.path().to_string_lossy().to_string(),
        ),
    ];
    for (key, value) in extra {
        values.push(((*key).to_string(), (*value).to_string()));
    }
    let config = Config::from_lookup(|key| {
        values
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.clone())
    })
    .unwrap();
    AppState::new(config).unwrap()
}

async fn send_request(
    app: axum::Router,
    method: &str,
    uri: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, Value, Vec<String>) {
    let mut builder = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let request = builder
        .body(Body::from(
            body.map(|value| value.to_string()).unwrap_or_default(),
        ))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    let cookies = response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok().map(str::to_string))
        .collect();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let data = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or(Value::String(String::from_utf8_lossy(&bytes).to_string()))
    };
    (status, data, cookies)
}

fn request_headers(origin: &str, cookie: Option<&str>) -> Vec<(&'static str, String)> {
    let mut headers = vec![("host", HOST.to_string())];
    if !origin.is_empty() {
        headers.push(("origin", origin.to_string()));
    }
    if let Some(cookie) = cookie {
        headers.push(("cookie", cookie.to_string()));
    }
    headers
}

fn header_refs<'a>(headers: &'a [(&'static str, String)]) -> Vec<(&'a str, &'a str)> {
    headers
        .iter()
        .map(|(name, value)| (*name, value.as_str()))
        .collect()
}

async fn login(app: &axum::Router) -> String {
    let origin = format!("http://{HOST}");
    let headers = request_headers(&origin, None);
    let (status, _, cookies) = send_request(
        app.clone(),
        "POST",
        "/api/writing/auth",
        &header_refs(&headers),
        Some(json!({ "password": PASSWORD })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    cookies[0].split(';').next().unwrap().to_string()
}

#[tokio::test]
async fn healthz_reports_ok() {
    let root = TempDir::new().unwrap();
    let state = test_state(&root, &[]);
    let app = router(state);
    let (status, data, _) = send_request(app, "GET", "/healthz", &[], None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(data["ok"], true);
}

#[tokio::test]
async fn login_rejects_wrong_password_and_sets_session_cookie() {
    let root = TempDir::new().unwrap();
    let app = router(test_state(&root, &[]));
    let origin = format!("http://{HOST}");
    let headers = request_headers(&origin, None);
    let (status, data, _) = send_request(
        app.clone(),
        "POST",
        "/api/writing/auth/",
        &header_refs(&headers),
        Some(json!({ "password": "wrong" })),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(data["error"], "密码不正确");

    let (status, data, cookies) = send_request(
        app,
        "POST",
        "/api/writing/auth/",
        &header_refs(&headers),
        Some(json!({ "password": PASSWORD })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(data["authenticated"], true);
    assert!(data.get("token").is_none());
    assert_eq!(data["storage"], "server");
    let cookie = &cookies[0];
    assert!(cookie.starts_with("writing_session="));
    assert!(cookie.contains("HttpOnly"));
    assert!(cookie.contains("SameSite=Strict"));
    assert!(cookie.contains("Path=/api/writing/"));
    assert!(!cookie.contains("Secure"), "HTTP 请求不应设置 Secure");
}

#[tokio::test]
async fn session_cookie_secure_flag_follows_forwarded_proto() {
    let root = TempDir::new().unwrap();
    let app = router(test_state(&root, &[]));
    let headers = vec![
        ("host", HOST.to_string()),
        ("origin", format!("https://{HOST}")),
        ("x-forwarded-proto", "https".to_string()),
    ];
    let (_, _, cookies) = send_request(
        app,
        "POST",
        "/api/writing/auth",
        &header_refs(&headers),
        Some(json!({ "password": PASSWORD })),
    )
    .await;
    assert!(cookies[0].contains("Secure"));
}

#[tokio::test]
async fn session_requires_valid_cookie_and_logout_expires_it() {
    let root = TempDir::new().unwrap();
    let app = router(test_state(&root, &[]));
    let cookie = login(&app).await;
    let base = vec![("host", HOST.to_string())];

    let with_cookie = {
        let mut headers = base.clone();
        headers.push(("cookie", cookie.clone()));
        headers
    };
    let (status, data, _) = send_request(
        app.clone(),
        "GET",
        "/api/writing/session",
        &header_refs(&with_cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(data["mode"], "deployed");

    let (status, _, _) = send_request(
        app.clone(),
        "GET",
        "/api/writing/session/",
        &header_refs(&base),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let forged = {
        let mut headers = base.clone();
        headers.push(("cookie", "writing_session=forged.token".to_string()));
        headers
    };
    let (status, _, _) = send_request(
        app.clone(),
        "GET",
        "/api/writing/session",
        &header_refs(&forged),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let logout_headers = {
        let mut headers = vec![
            ("host", HOST.to_string()),
            ("origin", format!("http://{HOST}")),
        ];
        headers.push(("cookie", cookie));
        headers
    };
    let (status, data, cookies) = send_request(
        app,
        "POST",
        "/api/writing/logout",
        &header_refs(&logout_headers),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(data["authenticated"], false);
    assert!(cookies[0].contains("Max-Age=0"));
}

#[tokio::test]
async fn writes_reject_cross_site_and_missing_origin() {
    let root = TempDir::new().unwrap();
    let app = router(test_state(&root, &[]));
    let cookie = login(&app).await;
    for origin in ["", &format!("https://evil.test")] {
        let headers = request_headers(origin, Some(&cookie));
        let (status, _, _) = send_request(
            app.clone(),
            "POST",
            "/api/writing/posts",
            &header_refs(&headers),
            Some(json!({ "title": "No write" })),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "origin={origin:?}");
    }
}

#[tokio::test]
async fn posts_crud_enforces_versions_and_dates() {
    let root = TempDir::new().unwrap();
    let app = router(test_state(&root, &[]));
    let cookie = login(&app).await;
    let origin = format!("http://{HOST}");
    let headers = |cookie: &str| {
        let headers = vec![
            ("host", HOST.to_string()),
            ("origin", origin.clone()),
            ("cookie", cookie.to_string()),
        ];
        headers
    };

    let (status, data, _) = send_request(
        app.clone(),
        "POST",
        "/api/writing/posts",
        &header_refs(&headers(&cookie)),
        Some(json!({
            "slug": "routes-post", "title": "Routes post",
            "published": "2026-12-15", "content": "# From routes test"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{data}");
    let version = data["version"].as_str().unwrap().to_string();

    let (status, data, _) = send_request(
        app.clone(),
        "GET",
        "/api/writing/posts",
        &header_refs(&headers(&cookie)),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(data["posts"][0]["title"], "Routes post");
    assert_eq!(data["storage"], "server");

    let (status, data, _) = send_request(
        app.clone(),
        "GET",
        "/api/writing/posts/?file=routes-post.md",
        &header_refs(&headers(&cookie)),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(data["frontmatter"]["title"], "Routes post");

    for body in [
        json!({ "file": "routes-post.md", "version": "stale", "title": "stale", "published": "2026-12-15", "content": "old" }),
        json!({ "file": "routes-post.md", "title": "unversioned", "published": "2026-12-15" }),
    ] {
        let (status, data, _) = send_request(
            app.clone(),
            "PUT",
            "/api/writing/posts",
            &header_refs(&headers(&cookie)),
            Some(body),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{data}");
    }

    let (status, _, _) = send_request(
        app.clone(),
        "POST",
        "/api/writing/posts",
        &header_refs(&headers(&cookie)),
        Some(json!({
            "slug": "bad-date", "title": "Bad", "published": "2026-02-30", "content": "x"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, data, _) = send_request(
        app.clone(),
        "PUT",
        "/api/writing/posts",
        &header_refs(&headers(&cookie)),
        Some(json!({
            "file": "routes-post.md", "version": version, "title": "Updated",
            "published": "2026-12-15", "content": "edited", "updated": "2026-12-16"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{data}");
    let version = data["version"].as_str().unwrap().to_string();

    let delete_uri = format!("/api/writing/posts/?file=routes-post.md&version={version}");
    let (status, _, _) = send_request(
        app,
        "DELETE",
        &delete_uri,
        &header_refs(&headers(&cookie)),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn content_modules_list_save_and_validate() {
    let root = TempDir::new().unwrap();
    // 与 Node 契约一致：列表类模块只允许 PUT 整体保存，站点配置文件随仓库预置存在。
    std::fs::create_dir_all(root.path().join("src/data")).unwrap();
    std::fs::write(root.path().join("src/data/feeds.json"), "[]\n").unwrap();
    std::fs::write(
        root.path().join("src/data/announcements.json"),
        "{\"title\":\"公告\",\"closable\":true,\"items\":[]}\n",
    )
    .unwrap();
    let app = router(test_state(&root, &[]));
    let cookie = login(&app).await;
    let origin = format!("http://{HOST}");
    let headers = vec![
        ("host", HOST.to_string()),
        ("origin", origin),
        ("cookie", cookie),
    ];
    let headers = header_refs(&headers);

    let (status, data, _) = send_request(
        app.clone(),
        "GET",
        "/api/writing/content/feeds",
        &headers,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{data}");
    let version = data["version"].as_str().unwrap().to_string();

    let feeds_source =
        json!([{ "name": "Feed", "url": "https://example.test/feed", "enabled": true }])
            .to_string();
    let (status, data, _) = send_request(
        app.clone(),
        "PUT",
        "/api/writing/content/feeds/",
        &headers,
        Some(json!({
            "source": feeds_source,
            "version": version
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{data}");

    let (status, _, _) = send_request(
        app.clone(),
        "POST",
        "/api/writing/content/feeds/",
        &headers,
        Some(json!({
            "source": json!([{ "name": "Feed", "url": "https://example.test/feed", "enabled": true }])
        })),
    )
    .await;
    // 列表模块与 Node 一致：整体保存仅限 PUT。
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, data, _) = send_request(
        app.clone(),
        "GET",
        "/api/writing/content/dynamic",
        &headers,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(data["items"], json!([]));

    let (status, _, _) = send_request(
        app.clone(),
        "POST",
        "/api/writing/content/dynamic/",
        &headers,
        Some(json!({ "file": "../bad.md", "source": "bad" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, data, _) = send_request(
        app.clone(),
        "GET",
        "/api/writing/settings/announcements",
        &headers,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{data}");
    let version = data["version"].as_str().unwrap().to_string();

    let announcements_source = json!({"title": "公告", "closable": true, "items": []}).to_string();
    let (status, data, _) = send_request(
        app.clone(),
        "PUT",
        "/api/writing/settings/announcements/",
        &headers,
        Some(json!({
            "source": announcements_source,
            "version": version
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{data}");
}

#[tokio::test]
async fn article_images_upload_preview_and_delete() {
    let root = TempDir::new().unwrap();
    let app = router(test_state(&root, &[]));
    let cookie = login(&app).await;
    let origin = format!("http://{HOST}");
    let headers = vec![
        ("host", HOST.to_string()),
        ("origin", origin),
        ("cookie", cookie),
    ];
    let headers = header_refs(&headers);

    let (status, data, _) = send_request(
        app.clone(),
        "POST",
        "/api/writing/images",
        &headers,
        Some(json!({ "slug": "routes", "dataUrl": "data:image/png;base64,aGVsbG8=" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{data}");
    let image = data["image"].as_str().unwrap().to_string();
    assert!(image.starts_with("./image/routes.assets/"));

    // 与 Node 前端一致：预览请求剥掉 image/ 段（服务端会拼回 src/content/posts/image/）。
    let relative = image
        .trim_start_matches("./")
        .strip_prefix("image/")
        .unwrap_or_else(|| image.trim_start_matches("./"));
    let preview_uri = format!("/api/writing/images/{relative}");
    let cookie_header = headers
        .iter()
        .find(|(name, _)| *name == "cookie")
        .unwrap()
        .1
        .to_string();
    let preview_headers = vec![("host", HOST.to_string()), ("cookie", cookie_header)];
    let request = Request::builder()
        .method("GET")
        .uri(&preview_uri)
        .header("cookie", preview_headers[1].1.clone())
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK, "preview {preview_uri}");
    assert_eq!(response.headers()["x-content-type-options"], "nosniff");
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(bytes, &b"hello"[..]);

    for image in [
        "image/foo.assets/note.md",
        "image/../secret.png",
        "notimage/a.png",
    ] {
        let (status, _, _) = send_request(
            app.clone(),
            "DELETE",
            "/api/writing/images",
            &headers,
            Some(json!({ "image": image })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{image}");
    }

    let (status, _, _) = send_request(
        app,
        "DELETE",
        "/api/writing/images",
        &headers,
        Some(json!({ "image": image })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn friend_application_endpoints_require_session_and_public_apply_works() {
    let root = TempDir::new().unwrap();
    let app = router(test_state(&root, &[]));
    let (status, _, _) = send_request(
        app.clone(),
        "GET",
        "/api/writing/friend-applications",
        &[],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let honeypot = json!({
        "title": "Spam", "desc": "Spam", "siteurl": "https://spam.example.test/",
        "website": "https://spam.example.test"
    });
    let (status, data, _) = send_request(
        app.clone(),
        "POST",
        "/api/public/friend-apply",
        &[("host", HOST), ("origin", &format!("http://{HOST}"))],
        Some(honeypot),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{data}");
    assert_eq!(data["ok"], true);

    let (status, _, _) = send_request(
        app.clone(),
        "GET",
        "/api/friend-status",
        &[("host", HOST)],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);

    let (status, _, _) = send_request(
        app,
        "POST",
        "/api/friend-status",
        &[("host", HOST)],
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn audio_upload_is_explicit_todo() {
    let root = TempDir::new().unwrap();
    let app = router(test_state(&root, &[]));
    let cookie = login(&app).await;
    let origin = format!("http://{HOST}");
    let headers = vec![
        ("host", HOST.to_string()),
        ("origin", origin),
        ("cookie", cookie),
    ];
    let (status, data, _) = send_request(
        app,
        "POST",
        "/api/writing/audio",
        &header_refs(&headers),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_IMPLEMENTED);
    assert!(data["error"].as_str().unwrap().contains("TODO"));
}

#[tokio::test]
async fn unknown_api_returns_json_404_and_build_status_is_gated() {
    let root = TempDir::new().unwrap();
    let app = router(test_state(&root, &[]));
    let (status, data, _) = send_request(app.clone(), "GET", "/api/nothing", &[], None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(data["error"], "Not found");

    let (status, data, _) = send_request(app, "GET", "/api/build/status", &[], None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(data["enabled"], false);
    assert_eq!(data["state"], "disabled");
    assert!(data.get("version").is_none(), "未鉴权请求不得泄露内部状态");
}
