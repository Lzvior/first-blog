use crate::error::AppError;
use crate::store::{CommitInfo, ContentStore, SaveResult, StoredFile};
use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use reqwest::{Client, Method, Response};
use serde_json::{Map, Value};
use std::time::Duration;

const GITHUB_API_VERSION: &str = "2022-11-28";
const MAX_TEXT_BYTES: u64 = 1024 * 1024;
const MAX_BINARY_BYTES: u64 = 16 * 1024 * 1024;
/// 仓库内容路径段编码：保留未保留字符（`.`/`_`/`-`/`~`），只编码分隔符与特殊字符。
const GITHUB_PATH_SEGMENT: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC
    .remove(b'.')
    .remove(b'_')
    .remove(b'-')
    .remove(b'~');

#[derive(Clone)]
pub struct GithubStore {
    http: Client,
    base: String,
    repo: String,
    branch: String,
    token: String,
}

impl GithubStore {
    pub fn new(
        http: Client,
        base: impl Into<String>,
        repo: impl Into<String>,
        branch: impl Into<String>,
        token: impl Into<String>,
    ) -> Self {
        Self {
            http,
            base: base.into().trim_end_matches('/').to_string(),
            repo: repo.into(),
            branch: branch.into(),
            token: token.into(),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base, path)
    }

    fn contents_path(&self, file: &str) -> String {
        let encoded = file
            .split('/')
            .map(|segment| utf8_percent_encode(segment, GITHUB_PATH_SEGMENT).to_string())
            .collect::<Vec<_>>()
            .join("/");
        format!("/repos/{}/contents/{}", self.repo, encoded)
    }

    fn branch_ref(&self) -> String {
        utf8_percent_encode(&self.branch, GITHUB_PATH_SEGMENT).to_string()
    }

    fn request(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        self.http
            .request(method, self.url(path))
            .header("Accept", "application/vnd.github+json")
            .header("Authorization", format!("Bearer {}", self.token))
            .header("X-GitHub-Api-Version", GITHUB_API_VERSION)
            .header("User-Agent", "firefly-writing-api")
            .timeout(Duration::from_secs(30))
    }

    async fn send(&self, request: reqwest::RequestBuilder) -> Result<Response, AppError> {
        request.send().await.map_err(|error| {
            if error.is_timeout() {
                AppError::new(504, "请求仓库超时，请稍后重试")
            } else {
                AppError::new(502, format!("GitHub 请求失败：{error}"))
            }
        })
    }

    async fn get_file(
        &self,
        file: &str,
        accept: Option<&str>,
    ) -> Result<Option<Response>, AppError> {
        let path = format!("{}?ref={}", self.contents_path(file), self.branch_ref());
        // Accept 必须只出现一次：raw 媒体类型请求覆盖默认 JSON Accept。
        let accept_value = accept.unwrap_or("application/vnd.github+json");
        let request = self
            .http
            .request(Method::GET, self.url(&path))
            .header("Accept", accept_value)
            .header("Authorization", format!("Bearer {}", self.token))
            .header("X-GitHub-Api-Version", GITHUB_API_VERSION)
            .header("User-Agent", "firefly-writing-api")
            .timeout(Duration::from_secs(30));
        let response = self.send(request).await?;
        if response.status().as_u16() == 404 {
            return Ok(None);
        }
        Ok(Some(response))
    }
}

async fn gh_json(response: Response, not_found_message: &str) -> Result<Value, AppError> {
    let status = response.status();
    if status.is_success() {
        return response
            .json::<Value>()
            .await
            .map_err(|_| AppError::new(502, "GitHub 返回格式无效"));
    }
    match status.as_u16() {
        409 | 422 => Err(AppError::conflict("版本冲突，请重新读取后合并")),
        404 => Err(AppError::not_found(not_found_message)),
        401 | 403 => Err(AppError::internal(
            "GitHub Token 认证失败或无权限（需要目标仓库 Contents 读写权限）",
        )),
        _ => {
            let message = response
                .json::<Value>()
                .await
                .ok()
                .and_then(|data| {
                    data.get("message")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .unwrap_or_else(|| format!("GitHub API 错误（HTTP {}）", status.as_u16()));
            Err(AppError::new(
                if status.as_u16() == 422 { 400 } else { 502 },
                format!("GitHub：{message}"),
            ))
        }
    }
}

pub async fn resolve_branch(
    http: &Client,
    base: &str,
    repo: &str,
    token: &str,
    configured: &str,
) -> Result<String, AppError> {
    if !configured.is_empty() {
        return Ok(configured.to_string());
    }
    let url = format!("{}/repos/{}", base.trim_end_matches('/'), repo);
    let response = http
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .header("Authorization", format!("Bearer {token}"))
        .header("X-GitHub-Api-Version", GITHUB_API_VERSION)
        .header("User-Agent", "firefly-writing-api")
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|error| {
            if error.is_timeout() {
                AppError::new(504, "请求仓库超时，请稍后重试")
            } else {
                AppError::new(502, format!("GitHub 请求失败：{error}"))
            }
        })?;
    let data = gh_json(response, "仓库不存在或 Token 无权访问").await?;
    Ok(data
        .get("default_branch")
        .and_then(Value::as_str)
        .filter(|branch| !branch.is_empty())
        .unwrap_or("main")
        .to_string())
}

#[async_trait]
impl ContentStore for GithubStore {
    async fn read(&self, file: &str) -> Result<Option<StoredFile>, AppError> {
        let Some(response) = self.get_file(file, None).await? else {
            return Ok(None);
        };
        let data = gh_json(response, "GitHub 资源不存在").await?;
        let file_type = data.get("type").and_then(Value::as_str).unwrap_or("");
        let size = data.get("size").and_then(Value::as_u64).unwrap_or(0);
        if file_type != "file" || size > MAX_TEXT_BYTES {
            return Err(AppError::bad_request("文件类型或大小不支持"));
        }
        let content = data.get("content").and_then(Value::as_str).unwrap_or("");
        let bytes = STANDARD
            .decode(content)
            .map_err(|_| AppError::new(502, "GitHub 返回格式无效"))?;
        let version = data
            .get("sha")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::new(502, "GitHub 返回格式无效"))?
            .to_string();
        Ok(Some(StoredFile {
            source: String::from_utf8_lossy(&bytes).into_owned(),
            version,
        }))
    }

    async fn read_binary(&self, file: &str) -> Result<Option<Vec<u8>>, AppError> {
        let Some(response) = self.get_file(file, None).await? else {
            return Ok(None);
        };
        let data = gh_json(response, "GitHub 资源不存在").await?;
        let file_type = data.get("type").and_then(Value::as_str).unwrap_or("");
        let size = data.get("size").and_then(Value::as_u64).unwrap_or(0);
        if file_type != "file" || size > MAX_BINARY_BYTES {
            return Err(AppError::bad_request("文件类型或大小不支持"));
        }
        let encoding = data.get("encoding").and_then(Value::as_str).unwrap_or("");
        let content = data.get("content").and_then(Value::as_str).unwrap_or("");
        if encoding == "none" || (content.is_empty() && size > 0) {
            let Some(raw_response) = self
                .get_file(file, Some("application/vnd.github.raw+json"))
                .await?
            else {
                return Ok(None);
            };
            if !raw_response.status().is_success() {
                return Err(AppError::new(
                    502,
                    format!("GitHub 请求失败（{}）", raw_response.status().as_u16()),
                ));
            }
            let bytes = raw_response
                .bytes()
                .await
                .map_err(|_| AppError::new(502, "GitHub 请求失败"))?;
            if bytes.len() as u64 > MAX_BINARY_BYTES {
                return Err(AppError::bad_request("文件类型或大小不支持"));
            }
            return Ok(Some(bytes.to_vec()));
        }
        let bytes = STANDARD
            .decode(content)
            .map_err(|_| AppError::new(502, "GitHub 返回格式无效"))?;
        Ok(Some(bytes))
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>, AppError> {
        let path = format!(
            "/repos/{}/git/trees/{}?recursive=1",
            self.repo,
            self.branch_ref()
        );
        let response = self.send(self.request(Method::GET, &path)).await?;
        let data = gh_json(response, "仓库或分支不存在，或 Token 无权访问").await?;
        if data
            .get("truncated")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return Err(AppError::new(413, "仓库目录过大，请通过 Git 管理内容"));
        }
        let mut files = data
            .get("tree")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|entry| {
                entry.get("type").and_then(Value::as_str) == Some("blob")
                    && entry
                        .get("path")
                        .and_then(Value::as_str)
                        .map(|path| {
                            path.starts_with(&format!("{prefix}/"))
                                && crate::paths::is_markdown_file(path)
                        })
                        .unwrap_or(false)
            })
            .filter_map(|entry| {
                entry
                    .get("path")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .collect::<Vec<_>>();
        files.sort();
        Ok(files)
    }

    async fn write(
        &self,
        file: &str,
        bytes: Option<Vec<u8>>,
        expected: Option<String>,
        message: Option<&str>,
    ) -> Result<SaveResult, AppError> {
        let deleting = bytes.is_none();
        let message = message
            .map(str::to_string)
            .unwrap_or_else(|| format!("{}内容：{file}", if deleting { "删除" } else { "保存" }));
        let mut body = Map::new();
        body.insert("message".to_string(), Value::String(message));
        body.insert("branch".to_string(), Value::String(self.branch.clone()));
        if let Some(expected) = expected {
            body.insert("sha".to_string(), Value::String(expected));
        }
        if let Some(bytes) = bytes {
            body.insert("content".to_string(), Value::String(STANDARD.encode(bytes)));
        }
        let method = if deleting {
            Method::DELETE
        } else {
            Method::PUT
        };
        let path = self.contents_path(file);
        let response = self
            .send(self.request(method, &path).json(&Value::Object(body)))
            .await?;
        let data = gh_json(response, "提交失败").await?;
        let version = data
            .get("content")
            .and_then(|content| content.get("sha"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let commit = CommitInfo {
            sha: data
                .get("commit")
                .and_then(|commit| commit.get("sha"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            url: data
                .get("commit")
                .and_then(|commit| commit.get("html_url"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        };
        Ok(SaveResult {
            version,
            commit: Some(commit),
            mirror: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::valid_repo;
    use axum::body::{Body, Bytes};
    use axum::extract::State;
    use axum::http::{HeaderMap, Method as AxumMethod, StatusCode};
    use axum::response::{IntoResponse, Response as AxumResponse};
    use axum::{Json, Router};
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct MockState {
        calls: Arc<Mutex<Vec<(String, String, String, String)>>>,
    }

    async fn mock_handler(
        State(state): State<MockState>,
        method: AxumMethod,
        uri: axum::extract::OriginalUri,
        headers: HeaderMap,
        body: Bytes,
    ) -> AxumResponse {
        let path = uri.0.path().to_string();
        let accept = headers
            .get("accept")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_string();
        let authorization = headers
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_string();
        state.calls.lock().unwrap().push((
            method.as_str().to_string(),
            path.clone(),
            accept.clone(),
            body.to_vec()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
        ));
        if path.ends_with("/contents/src/content/posts/note.md") {
            if method == AxumMethod::PUT {
                return Json(json!({
                    "content": {"sha": "v2"},
                    "commit": {"sha": "commit-2", "html_url": "https://github.com/owner/repo/commit/commit-2"}
                }))
                .into_response();
            }
            return Json(json!({
                "type": "file", "size": 5, "sha": "v1",
                "content": STANDARD.encode("hello")
            }))
            .into_response();
        }
        if path.ends_with("/contents/big.png") {
            if accept == "application/vnd.github.raw+json" {
                return AxumResponse::builder()
                    .status(StatusCode::OK)
                    .body(Body::from(vec![0x89, 0x50, 0x4e, 0x47]))
                    .unwrap();
            }
            return Json(json!({"type": "file", "size": 1500000, "encoding": "none", "content": "", "sha": "big"}))
                .into_response();
        }
        if path.ends_with("/git/trees/main") {
            return Json(json!({
                "tree": [
                    {"type": "blob", "path": "src/content/posts/note.md"},
                    {"type": "blob", "path": "src/content/posts/other.mdx"},
                    {"type": "blob", "path": "src/data/feeds.json"},
                    {"type": "tree", "path": "src/content/posts/sub"}
                ],
                "truncated": false
            }))
            .into_response();
        }
        let _ = authorization;
        (StatusCode::NOT_FOUND, Json(json!({"message": "not found"}))).into_response()
    }

    async fn mock_server() -> (String, MockState, tokio::task::JoinHandle<()>) {
        let state = MockState::default();
        let app = Router::new()
            .fallback(mock_handler)
            .with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{address}"), state, server)
    }

    #[tokio::test]
    async fn github_store_reads_writes_lists_and_sends_revision() {
        let (base, state, server) = mock_server().await;
        let store = GithubStore::new(Client::new(), base, "owner/repo", "main", "test-only-token");
        let read = store
            .read("src/content/posts/note.md")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(read.version, "v1");
        assert_eq!(read.source, "hello");
        let saved = store
            .write(
                "src/content/posts/note.md",
                Some(b"edited".to_vec()),
                Some("v1".to_string()),
                None,
            )
            .await
            .unwrap();
        assert_eq!(saved.version.as_deref(), Some("v2"));
        assert_eq!(saved.commit.unwrap().sha, "commit-2");
        let files = store.list("src/content/posts").await.unwrap();
        assert_eq!(
            files,
            vec!["src/content/posts/note.md", "src/content/posts/other.mdx"]
        );
        let calls = state.calls.lock().unwrap().clone();
        let put = calls.iter().find(|call| call.0 == "PUT").unwrap();
        let body_bytes: Vec<u8> = (0..put.3.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&put.3[index..index + 2], 16).unwrap())
            .collect();
        let body: Value = serde_json::from_slice(&body_bytes).unwrap();
        assert_eq!(body["sha"], "v1");
        assert_eq!(body["branch"], "main");
        assert_eq!(body["content"], STANDARD.encode("edited"));
        server.abort();
    }

    #[tokio::test]
    async fn github_read_binary_falls_back_to_raw_download() {
        let (base, state, server) = mock_server().await;
        let store = GithubStore::new(Client::new(), base, "owner/repo", "main", "test-only-token");
        let bytes = store.read_binary("big.png").await.unwrap().unwrap();
        assert_eq!(bytes, vec![0x89, 0x50, 0x4e, 0x47]);
        let calls = state.calls.lock().unwrap().clone();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[1].2, "application/vnd.github.raw+json");
        server.abort();
    }

    #[test]
    fn repo_validation_is_strict() {
        assert!(valid_repo("owner/repo"));
        assert!(!valid_repo("owner/repo/extra"));
    }
}
