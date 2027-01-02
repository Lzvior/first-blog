use crate::error::AppError;
use crate::friend_data::{
    friend_url_key, friend_web_url, is_friend_image_url, normalize_friend_draft,
};
use crate::session::sha256_hex;
use crate::store::{ContentStore, LocalStore};
use crate::util::{iso_now, random_uuid, truncate_chars};
use reqwest::Client;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use url::Url;

const RATE_MAX: u32 = 3;
const MAX_RATE_BUCKETS: usize = 5000;
const RATE_WINDOW: Duration = Duration::from_secs(24 * 60 * 60);

struct RateBucket {
    start: Instant,
    count: u32,
}

#[derive(Clone, Copy)]
struct RateTicket {
    start: Instant,
    count: u32,
}

struct RateLimiter {
    buckets: HashMap<String, RateBucket>,
}

impl RateLimiter {
    fn new() -> Self {
        Self {
            buckets: HashMap::new(),
        }
    }

    fn check(&mut self, key: &str, now: Instant) -> Result<RateTicket, AppError> {
        self.buckets
            .retain(|_, bucket| now.duration_since(bucket.start) < RATE_WINDOW);
        let existing = self.buckets.get(key);
        if existing.is_none() && self.buckets.len() >= MAX_RATE_BUCKETS {
            return Err(AppError::new(429, "当前提交请求较多，请稍后再试"));
        }
        if let Some(bucket) = existing {
            if bucket.count >= RATE_MAX {
                return Err(AppError::new(429, "24 小时内提交次数过多，请稍后再试"));
            }
            Ok(RateTicket {
                start: bucket.start,
                count: bucket.count,
            })
        } else {
            Ok(RateTicket {
                start: now,
                count: 0,
            })
        }
    }

    fn record(&mut self, key: &str, ticket: RateTicket) {
        self.buckets.insert(
            key.to_string(),
            RateBucket {
                start: ticket.start,
                count: ticket.count + 1,
            },
        );
    }
}

/// 友链申请队列（服务器本地 JSON）与审核；不依赖仓库 Token。
pub struct FriendService {
    queue_file: PathBuf,
    data_root: Option<PathBuf>,
    webhook: Option<String>,
    http: Client,
    queue_lock: tokio::sync::Mutex<()>,
    rate: StdMutex<RateLimiter>,
}

impl FriendService {
    pub fn new(data_root: Option<PathBuf>, webhook: Option<String>, http: Client) -> Self {
        let root = data_root.unwrap_or_else(|| std::env::temp_dir().join("blog-admin-data"));
        let root = std::path::absolute(&root).unwrap_or(root);
        let queue_file = root.join("friend-applications.json");
        Self {
            queue_file,
            data_root: Some(root),
            webhook,
            http,
            queue_lock: tokio::sync::Mutex::new(()),
            rate: StdMutex::new(RateLimiter::new()),
        }
    }

    pub fn queue_file(&self) -> &std::path::Path {
        &self.queue_file
    }

    async fn read_queue(&self) -> Result<Vec<Value>, AppError> {
        match tokio::fs::read(&self.queue_file).await {
            Ok(bytes) => {
                let value: Value = serde_json::from_slice(&bytes).map_err(|error| {
                    AppError::internal(format!("读取友链申请队列失败：{error}"))
                })?;
                Ok(value.as_array().cloned().unwrap_or_default())
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(AppError::internal(format!("读取友链申请队列失败：{error}"))),
        }
    }

    async fn write_queue(&self, items: &[Value]) -> Result<(), AppError> {
        let parent = self
            .queue_file
            .parent()
            .ok_or_else(|| AppError::internal("友链申请队列路径无效"))?;
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|error| AppError::internal(format!("创建友链申请目录失败：{error}")))?;
        let mut bytes = serde_json::to_vec_pretty(&Value::Array(items.to_vec()))
            .map_err(|_| AppError::internal("序列化友链申请失败"))?;
        bytes.push(b'\n');
        let temporary = parent.join(format!("friend-applications.{}.tmp", random_uuid()));
        let result = async {
            tokio::fs::write(&temporary, &bytes).await?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ =
                    tokio::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600))
                        .await;
            }
            tokio::fs::rename(&temporary, &self.queue_file).await
        }
        .await;
        if let Err(error) = result {
            let _ = tokio::fs::remove_file(&temporary).await;
            return Err(AppError::internal(format!("写入友链申请队列失败：{error}")));
        }
        Ok(())
    }

    async fn read_existing_friends(&self) -> Vec<Value> {
        let Some(root) = &self.data_root else {
            return Vec::new();
        };
        let store = LocalStore::new(root.clone());
        let Ok(Some(file)) = store.read("src/data/friends.json").await else {
            return Vec::new();
        };
        serde_json::from_str::<Value>(&file.source)
            .ok()
            .and_then(|value| value.as_array().cloned())
            .unwrap_or_default()
    }

    pub async fn submit(&self, body: &Value, client_ip: &str) -> Result<Value, AppError> {
        let Some(object) = body.as_object() else {
            return Err(AppError::bad_request("提交内容过大或格式无效"));
        };
        // 蜜罐字段：机器人填充时返回假成功，不入队。
        if object
            .get("website")
            .and_then(Value::as_str)
            .map(|value| !value.trim().is_empty())
            .unwrap_or(false)
        {
            return Ok(json!({ "ok": true }));
        }
        let title = clean_text(object.get("title"), 80);
        let desc = clean_text(object.get("desc"), 200);
        let siteurl = first_nonempty_text(object.get("siteurl"))
            .or_else(|| first_nonempty_text(object.get("siteUrl")))
            .unwrap_or_default();
        let siteurl = truncate_chars(siteurl.trim(), 500);
        let imgurl = first_nonempty_text(object.get("imgurl"))
            .or_else(|| first_nonempty_text(object.get("imgUrl")))
            .unwrap_or_default();
        let imgurl = truncate_chars(imgurl.trim(), 500);
        let email = clean_text(object.get("email"), 120);
        let message = clip_multiline(object.get("message"), 500);
        if title.is_empty() || desc.is_empty() || siteurl.is_empty() {
            return Err(AppError::bad_request("请填写站点名称、站点描述和站点链接"));
        }
        let parsed_url = friend_web_url(&siteurl).map_err(|_| {
            AppError::bad_request("站点链接无效（需为可公开访问的 HTTP/HTTPS 地址）")
        })?;
        if !imgurl.is_empty() && !is_friend_image_url(&imgurl) {
            return Err(AppError::bad_request("头像链接必须是有效的图片 URL"));
        }
        if !email.is_empty() && !valid_email(&email) {
            return Err(AppError::bad_request("联系邮箱格式不正确"));
        }

        let rate_key = &sha256_hex(client_ip.as_bytes())[..32];
        let ticket = self
            .rate
            .lock()
            .map_err(|_| AppError::internal("限流器不可用"))?
            .check(rate_key, Instant::now())?;
        let _guard = self.queue_lock.lock().await;
        let existing_friends = self.read_existing_friends().await;
        let key = friend_url_key(parsed_url.as_str());
        if existing_friends.iter().any(|item| {
            friend_url_key(item.get("siteurl").and_then(Value::as_str).unwrap_or("")) == key
        }) {
            return Err(AppError::conflict("该站点已在友链列表中，无需重复申请"));
        }
        let mut items = self.read_queue().await?;
        if items.iter().any(|item| {
            item.get("status").and_then(Value::as_str) == Some("pending")
                && friend_url_key(item.get("siteurl").and_then(Value::as_str).unwrap_or("")) == key
        }) {
            return Err(AppError::conflict(
                "该站点已有待审核申请，请耐心等待站长处理",
            ));
        }
        let now = iso_now();
        let id = random_uuid();
        let mut app = Map::new();
        app.insert("id".to_string(), Value::String(id.clone()));
        app.insert("title".to_string(), Value::String(title));
        app.insert("desc".to_string(), Value::String(desc));
        app.insert("siteurl".to_string(), Value::String(parsed_url.to_string()));
        app.insert("imgurl".to_string(), Value::String(imgurl));
        app.insert("status".to_string(), Value::String("pending".to_string()));
        app.insert("createdAt".to_string(), Value::String(now.clone()));
        app.insert("updatedAt".to_string(), Value::String(now));
        if !email.is_empty() {
            app.insert("email".to_string(), Value::String(email));
        }
        if !message.is_empty() {
            app.insert("message".to_string(), Value::String(message));
        }
        let app = Value::Object(app);
        items.push(app.clone());
        self.write_queue(&items).await?;
        if let Ok(mut limiter) = self.rate.lock() {
            limiter.record(rate_key, ticket);
        }
        if let Some(webhook) = self.webhook.clone() {
            let http = self.http.clone();
            tokio::spawn(async move {
                notify_webhook(&http, &webhook, &app).await;
            });
        }
        Ok(json!({ "ok": true, "id": id }))
    }

    pub async fn list(&self) -> Result<Value, AppError> {
        let mut applications = self.read_queue().await?;
        applications.sort_by(|left, right| {
            let left = left.get("createdAt").and_then(Value::as_str).unwrap_or("");
            let right = right.get("createdAt").and_then(Value::as_str).unwrap_or("");
            right.cmp(left)
        });
        let pending_count = applications
            .iter()
            .filter(|item| item.get("status").and_then(Value::as_str) == Some("pending"))
            .count();
        Ok(json!({
            "applications": applications,
            "pendingCount": pending_count,
        }))
    }

    pub async fn review(
        &self,
        action: &str,
        id: &str,
        reject_reason: &str,
        store: Option<Arc<dyn ContentStore>>,
    ) -> Result<Value, AppError> {
        let action = action.trim();
        let id = id.trim();
        if id.is_empty() {
            return Err(AppError::bad_request("缺少申请 id"));
        }
        if !matches!(action, "approve" | "reject") {
            return Err(AppError::bad_request("操作类型无效"));
        }
        if action == "approve" && store.is_none() {
            return Err(AppError::internal("缺少友链存储"));
        }
        let _guard = self.queue_lock.lock().await;
        let mut items = self.read_queue().await?;
        let Some(index) = items
            .iter()
            .position(|item| item.get("id").and_then(Value::as_str) == Some(id))
        else {
            return Err(AppError::not_found("未找到该申请"));
        };
        let now = iso_now();
        if action == "reject" {
            let reason = clean_text_value(Some(&Value::String(reject_reason.to_string())), 200);
            let mut app = items[index].as_object().cloned().unwrap_or_default();
            app.insert("status".to_string(), Value::String("rejected".to_string()));
            app.insert("updatedAt".to_string(), Value::String(now.clone()));
            app.insert("reviewedAt".to_string(), Value::String(now));
            if !reason.is_empty() {
                app.insert("rejectReason".to_string(), Value::String(reason));
            }
            let app = Value::Object(app);
            items[index] = app.clone();
            self.write_queue(&items).await?;
            return Ok(json!({ "ok": true, "application": app }));
        }

        let app = &items[index];
        let siteurl = app.get("siteurl").and_then(Value::as_str).unwrap_or("");
        let url = Url::parse(siteurl).map_err(|_| AppError::internal("申请中的站点链接无效"))?;
        let hostname = url
            .host_str()
            .unwrap_or("")
            .trim_start_matches('[')
            .trim_end_matches(']');
        let imgurl = app
            .get("imgurl")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("https://favicon.im/{hostname}"));
        let draft = json!({
            "title": app.get("title").cloned().unwrap_or(Value::Null),
            "desc": app.get("desc").cloned().unwrap_or(Value::Null),
            "siteurl": siteurl,
            "imgurl": imgurl,
            "enabled": true,
            "weight": 5,
            "tags": [],
        });
        let friend = normalize_friend_draft(&draft, &json!({}))?;
        let appended = append_friend(store.expect("checked").as_ref(), &friend).await?;
        let mut app_object = items[index].as_object().cloned().unwrap_or_default();
        app_object.insert("status".to_string(), Value::String("approved".to_string()));
        app_object.insert("updatedAt".to_string(), Value::String(now.clone()));
        app_object.insert("reviewedAt".to_string(), Value::String(now));
        app_object.remove("rejectReason");
        let app = Value::Object(app_object);
        items[index] = app.clone();
        self.write_queue(&items).await?;
        Ok(json!({ "ok": true, "application": app, "appended": appended }))
    }

    pub async fn delete(&self, id: &str) -> Result<Value, AppError> {
        if id.is_empty() {
            return Err(AppError::bad_request("缺少申请 id"));
        }
        let _guard = self.queue_lock.lock().await;
        let items = self.read_queue().await?;
        let original_len = items.len();
        let next: Vec<Value> = items
            .into_iter()
            .filter(|item| item.get("id").and_then(Value::as_str) != Some(id))
            .collect();
        if next.len() == original_len {
            return Err(AppError::not_found("未找到该申请"));
        }
        self.write_queue(&next).await?;
        Ok(json!({ "ok": true }))
    }
}

async fn append_friend(store: &dyn ContentStore, friend: &Value) -> Result<bool, AppError> {
    let target = "src/data/friends.json";
    let current = store.read(target).await?;
    let mut rows: Vec<Value> = current
        .as_ref()
        .and_then(|file| serde_json::from_str::<Value>(&file.source).ok())
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default();
    let key = friend_url_key(friend.get("siteurl").and_then(Value::as_str).unwrap_or(""));
    if rows.iter().any(|item| {
        friend_url_key(item.get("siteurl").and_then(Value::as_str).unwrap_or("")) == key
    }) {
        return Ok(false);
    }
    rows.push(friend.clone());
    let mut bytes = serde_json::to_vec_pretty(&Value::Array(rows))
        .map_err(|_| AppError::internal("序列化友链失败"))?;
    bytes.push(b'\n');
    store
        .write(target, Some(bytes), current.map(|file| file.version), None)
        .await?;
    Ok(true)
}

async fn notify_webhook(http: &Client, webhook: &str, app: &Value) {
    let Ok(url) = Url::parse(webhook) else {
        return;
    };
    if !matches!(url.scheme(), "http" | "https") {
        return;
    }
    let value = |key: &str, fallback: &str| {
        app.get(key)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .unwrap_or(fallback)
            .to_string()
    };
    let content = [
        "## 新的友链申请".to_string(),
        format!("> **站点：** {}", value("title", "")),
        format!("> **描述：** {}", value("desc", "")),
        format!("> **链接：** {}", value("siteurl", "")),
        format!("> **邮箱：** {}", value("email", "未填写")),
        format!("> **留言：** {}", value("message", "无")),
    ]
    .join("\n");
    let body = json!({ "msgtype": "markdown", "markdown": { "content": content } });
    if let Err(error) = http
        .post(url)
        .timeout(Duration::from_secs(8))
        .json(&body)
        .send()
        .await
    {
        eprintln!("[blogd] 友链申请 webhook 通知失败: {error}");
    }
}

fn js_value_string(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(value)) => value.clone(),
        Some(Value::Bool(value)) => value.to_string(),
        Some(Value::Number(value)) => value.to_string(),
        Some(Value::Array(values)) => values
            .iter()
            .map(|value| js_value_string(Some(value)))
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Object(_)) => "[object Object]".to_string(),
    }
}

fn clean_text(value: Option<&Value>, max: usize) -> String {
    clean_text_value(value, max)
}

fn clean_text_value(value: Option<&Value>, max: usize) -> String {
    let text = js_value_string(value);
    let mut cleaned = String::with_capacity(text.len());
    let mut in_break = false;
    for character in text.chars() {
        if matches!(character, '\r' | '\n') {
            if !in_break {
                cleaned.push(' ');
                in_break = true;
            }
        } else {
            cleaned.push(character);
            in_break = false;
        }
    }
    truncate_chars(cleaned.trim(), max)
}

fn clip_multiline(value: Option<&Value>, max: usize) -> String {
    let text = js_value_string(value);
    truncate_chars(text.trim(), max)
}

fn first_nonempty_text(value: Option<&Value>) -> Option<String> {
    let text = js_value_string(value);
    if text.trim().is_empty() {
        None
    } else {
        Some(text)
    }
}

fn valid_email(value: &str) -> bool {
    let Some((local, domain)) = value.split_once('@') else {
        return false;
    };
    if local.is_empty() || domain.is_empty() || domain.contains('@') {
        return false;
    }
    if value.chars().any(char::is_whitespace) {
        return false;
    }
    domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains("..")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::LocalStore;
    use tempfile::tempdir;

    fn application(url: &str) -> Value {
        json!({
            "title": "番茄主理人",
            "desc": "躬身入局，心为主理，行有尺度，自持本心。",
            "siteurl": url,
            "imgurl": "https://cdn.example.test/avatar.png"
        })
    }

    #[tokio::test]
    async fn submit_list_approve_and_reject_round_trip() {
        let dir = tempdir().unwrap();
        let service = FriendService::new(Some(dir.path().to_path_buf()), None, Client::new());
        let submitted = service
            .submit(&application("https://blog.example.test/"), "203.0.113.1")
            .await
            .unwrap();
        let id = submitted["id"].as_str().unwrap().to_string();
        let duplicate = service
            .submit(
                &application("https://BLOG.example.test:443/#same"),
                "203.0.113.2",
            )
            .await
            .unwrap_err();
        assert_eq!(duplicate.status.as_u16(), 409);
        let listed = service.list().await.unwrap();
        assert_eq!(listed["pendingCount"], 1);
        let store: Arc<dyn ContentStore> = Arc::new(LocalStore::new(dir.path()));
        let reviewed = service
            .review("approve", &id, "", Some(store.clone()))
            .await
            .unwrap();
        assert_eq!(reviewed["appended"], true);
        assert_eq!(reviewed["application"]["status"], "approved");
        let friends: Value = serde_json::from_str(
            &store
                .read("src/data/friends.json")
                .await
                .unwrap()
                .unwrap()
                .source,
        )
        .unwrap();
        assert_eq!(friends[0]["title"], "番茄主理人");
        assert_eq!(friends[0]["enabled"], true);
        assert_eq!(friends[0]["weight"], 5);
        let other = service
            .submit(&application("https://other.example.test/"), "203.0.113.3")
            .await
            .unwrap();
        let other_id = other["id"].as_str().unwrap().to_string();
        let rejected = service
            .review("reject", &other_id, "资料不完整", None)
            .await
            .unwrap();
        assert_eq!(rejected["application"]["status"], "rejected");
        assert_eq!(rejected["application"]["rejectReason"], "资料不完整");
        service.delete(&other_id).await.unwrap();
        assert_eq!(
            service.list().await.unwrap()["applications"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn honeypot_is_silently_accepted_and_rate_limit_is_enforced() {
        let dir = tempdir().unwrap();
        let service = FriendService::new(Some(dir.path().to_path_buf()), None, Client::new());
        let mut honeypot = application("https://spam.example.test/");
        honeypot["website"] = json!("https://spam.example.test");
        assert_eq!(
            service.submit(&honeypot, "203.0.113.10").await.unwrap(),
            json!({"ok": true})
        );
        assert_eq!(service.list().await.unwrap()["pendingCount"], 0);
        for index in 0..3 {
            service
                .submit(
                    &application(&format!("https://site{index}.example.test/")),
                    "203.0.113.11",
                )
                .await
                .unwrap();
        }
        let limited = service
            .submit(&application("https://site3.example.test/"), "203.0.113.11")
            .await
            .unwrap_err();
        assert_eq!(limited.status.as_u16(), 429);
        assert!(limited.message.contains("24 小时"));
    }

    #[tokio::test]
    async fn invalid_public_inputs_are_rejected() {
        let dir = tempdir().unwrap();
        let service = FriendService::new(Some(dir.path().to_path_buf()), None, Client::new());
        let error = service
            .submit(&application("http://127.0.0.1/"), "203.0.113.20")
            .await
            .unwrap_err();
        assert!(error.message.contains("站点链接无效"));
        let mut bad = application("https://blog.example.test/");
        bad["imgurl"] = json!("javascript:alert(1)");
        let error = service.submit(&bad, "203.0.113.21").await.unwrap_err();
        assert!(error.message.contains("头像链接"));
        let mut bad = application("https://blog.example.test/");
        bad["email"] = json!("invalid");
        let error = service.submit(&bad, "203.0.113.22").await.unwrap_err();
        assert!(error.message.contains("邮箱"));
    }
}
