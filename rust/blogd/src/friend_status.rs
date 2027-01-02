use crate::error::AppError;
use crate::friend_data::friend_web_url;
use crate::paths::valid_repo;
use crate::util::truncate_chars;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use chrono::{DateTime, NaiveDate, NaiveDateTime, SecondsFormat, Utc};
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::{Duration, Instant};

const REPORT_FILE: &str = "reports/friend-links.json";
const REPORT_BRANCH: &str = "main";
const MAX_REPORT_BYTES: usize = 1024 * 1024;
const CACHE_TTL: Duration = Duration::from_secs(300);
pub const FRIEND_STATUS_CACHE_CONTROL: &str =
    "public, max-age=0, s-maxage=300, stale-while-revalidate=300";
const UNAVAILABLE_MESSAGE: &str = "友链检测结果暂不可用，请稍后重试";

struct CachedReport {
    at: Instant,
    report: Value,
}

/// 公开友链状态：只从固定仓库路径读取报告，并白名单化输出字段；缓存 5 分钟。
pub struct FriendStatusService {
    http: Client,
    base: String,
    cache: tokio::sync::Mutex<HashMap<String, CachedReport>>,
}

impl FriendStatusService {
    pub fn new(http: Client, base: impl Into<String>) -> Self {
        Self {
            http,
            base: base.into().trim_end_matches('/').to_string(),
            cache: tokio::sync::Mutex::new(HashMap::new()),
        }
    }

    pub async fn read(&self, repo: &str, token: &str) -> Result<Value, AppError> {
        if !valid_repo(repo) || token.is_empty() {
            return Err(AppError::unavailable(UNAVAILABLE_MESSAGE));
        }
        let mut cache = self.cache.lock().await;
        if let Some(cached) = cache.get(repo) {
            if cached.at.elapsed() < CACHE_TTL {
                return Ok(cached.report.clone());
            }
        }
        let previous = cache.get(repo).map(|cached| cached.report.clone());
        match self.fetch(repo, token).await {
            Ok(report) => {
                cache.insert(
                    repo.to_string(),
                    CachedReport {
                        at: Instant::now(),
                        report: report.clone(),
                    },
                );
                Ok(report)
            }
            Err(_) => previous.ok_or_else(|| AppError::unavailable(UNAVAILABLE_MESSAGE)),
        }
    }

    async fn fetch(&self, repo: &str, token: &str) -> Result<Value, AppError> {
        let url = format!(
            "{}/repos/{}/contents/{}?ref={}",
            self.base, repo, REPORT_FILE, REPORT_BRANCH
        );
        let response = self
            .http
            .get(url)
            .header("Accept", "application/vnd.github+json")
            .header("Authorization", format!("Bearer {token}"))
            .header("X-GitHub-Api-Version", "2022-11-28")
            .header("User-Agent", "firefly-friend-status")
            .timeout(Duration::from_secs(15))
            .send()
            .await
            .map_err(|_| AppError::unavailable(UNAVAILABLE_MESSAGE))?;
        if response.status().as_u16() == 404 {
            return Ok(sanitize_friend_status(None));
        }
        if !response.status().is_success() {
            return Err(AppError::unavailable(UNAVAILABLE_MESSAGE));
        }
        let bytes = response
            .bytes()
            .await
            .map_err(|_| AppError::unavailable(UNAVAILABLE_MESSAGE))?;
        if bytes.len() > MAX_REPORT_BYTES * 2 {
            return Err(AppError::unavailable(UNAVAILABLE_MESSAGE));
        }
        let file: Value = serde_json::from_slice(&bytes)
            .map_err(|_| AppError::unavailable(UNAVAILABLE_MESSAGE))?;
        let file_type = file.get("type").and_then(Value::as_str).unwrap_or("");
        let size = file.get("size").and_then(Value::as_u64).unwrap_or(0);
        let content = file
            .get("content")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::unavailable(UNAVAILABLE_MESSAGE))?;
        if file_type != "file" || size as usize > MAX_REPORT_BYTES {
            return Err(AppError::unavailable(UNAVAILABLE_MESSAGE));
        }
        let decoded = STANDARD
            .decode(content)
            .map_err(|_| AppError::unavailable(UNAVAILABLE_MESSAGE))?;
        if decoded.len() > MAX_REPORT_BYTES {
            return Err(AppError::unavailable(UNAVAILABLE_MESSAGE));
        }
        let report: Value = serde_json::from_slice(&decoded)
            .map_err(|_| AppError::unavailable(UNAVAILABLE_MESSAGE))?;
        Ok(sanitize_friend_status(Some(&report)))
    }
}

fn date(value: Option<&Value>) -> Option<String> {
    let text = value?.as_str()?.trim();
    if text.is_empty() {
        return None;
    }
    if let Ok(parsed) = DateTime::parse_from_rfc3339(text) {
        return Some(
            parsed
                .with_timezone(&Utc)
                .to_rfc3339_opts(SecondsFormat::Millis, true),
        );
    }
    if let Ok(parsed) = NaiveDate::parse_from_str(text, "%Y-%m-%d") {
        let naive = parsed.and_hms_opt(0, 0, 0)?;
        return Some(naive.and_utc().to_rfc3339_opts(SecondsFormat::Millis, true));
    }
    for format in ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M:%S"] {
        if let Ok(parsed) = NaiveDateTime::parse_from_str(text, format) {
            return Some(
                parsed
                    .and_utc()
                    .to_rfc3339_opts(SecondsFormat::Millis, true),
            );
        }
    }
    None
}

fn web_address(value: Option<&Value>) -> Option<String> {
    let text = value?.as_str()?;
    friend_web_url(text).ok().map(|url| url.to_string())
}

fn integer(value: Option<&Value>) -> Option<i64> {
    let value = value?;
    if let Some(value) = value.as_i64() {
        return Some(value);
    }
    value
        .as_f64()
        .filter(|value| value.is_finite() && value.fract() == 0.0)
        .map(|value| value as i64)
}

/// 只允许白名单字段离开私有 GitHub 报告。
pub fn sanitize_friend_status(report: Option<&Value>) -> Value {
    let mut results = Vec::new();
    if let Some(rows) = report
        .and_then(|report| report.get("results"))
        .and_then(Value::as_array)
    {
        for row in rows {
            let Some(row) = row.as_object() else {
                continue;
            };
            let Some(url) = web_address(row.get("url")) else {
                continue;
            };
            let title = row
                .get("title")
                .and_then(Value::as_str)
                .map(|title| truncate_chars(title, 256))
                .unwrap_or_default();
            let status = row.get("status").and_then(Value::as_str).unwrap_or("unknown");
            let backlink = row.get("backlink").and_then(Value::as_str).unwrap_or("unknown");
            let http_status =
                integer(row.get("httpStatus")).filter(|value| (100..=599).contains(value));
            let latency = row
                .get("latencyMs")
                .and_then(Value::as_f64)
                .filter(|value| value.is_finite() && *value >= 0.0);
            results.push(json!({
                "title": title,
                "url": url,
                "status": status,
                "checkedAt": date(row.get("checkedAt")),
                "httpStatus": http_status,
                "latencyMs": latency,
                "backlink": backlink,
                "screenshotUrl": web_address(row.get("screenshotUrl")),
                "screenshotAt": date(row.get("screenshotAt")),
            }));
        }
    }
    json!({
        "schemaVersion": 1,
        "checkedAt": date(report.and_then(|report| report.get("checkedAt"))),
        "results": results,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sanitizer_drops_private_fields_and_normalizes_values() {
        let report = json!({
            "schemaVersion": 1,
            "checkedAt": "2026-10-05T02:00:00.000Z",
            "token": "private",
            "results": [{
                "url": "https://blog.example.test/",
                "title": "Friend",
                "status": "ok",
                "checkedAt": "2026-10-05T02:00:00.000Z",
                "httpStatus": 200,
                "latencyMs": 10,
                "backlink": "unchecked",
                "screenshotUrl": "https://cdn.example.test/s.png",
                "screenshotAt": "2026-10-05T02:00:00.000Z",
                "secret": "private"
            }, {
                "url": "javascript:alert(1)", "title": "Bad"
            }]
        });
        let sanitized = sanitize_friend_status(Some(&report));
        assert_eq!(sanitized["schemaVersion"], 1);
        assert!(sanitized.get("token").is_none());
        assert_eq!(sanitized["results"].as_array().unwrap().len(), 1);
        assert!(sanitized["results"][0].get("secret").is_none());
        assert_eq!(sanitized["results"][0]["title"], "Friend");
        assert_eq!(
            sanitized["results"][0]["checkedAt"],
            "2026-10-05T02:00:00.000Z"
        );
        assert_eq!(
            sanitized["results"][0]["screenshotUrl"],
            "https://cdn.example.test/s.png"
        );
    }

    #[test]
    fn missing_report_becomes_empty_sanitized_shape() {
        assert_eq!(
            sanitize_friend_status(None),
            json!({"schemaVersion": 1, "checkedAt": null, "results": []})
        );
    }
}
