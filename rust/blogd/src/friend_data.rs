use crate::error::AppError;
use serde_json::{Map, Value};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::str::FromStr;
use url::Url;

/// 与 `friendWebUrl` 一致：仅接受无凭证、标准端口的公网 HTTP(S) 地址。
pub fn friend_web_url(value: &str) -> Result<Url, AppError> {
    let url = Url::parse(value).map_err(|_| AppError::bad_request("链接必须为 HTTP(S) 地址"))?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || matches!(url.port(), Some(port) if port != 80 && port != 443)
    {
        return Err(AppError::bad_request("链接必须为无凭证的标准 HTTP(S) 地址"));
    }
    let hostname = url
        .host_str()
        .unwrap_or("")
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_lowercase();
    if !hostname.contains('.') && !hostname.contains(':') {
        return Err(AppError::bad_request("不允许本机、内网或保留地址"));
    }
    if hostname == "localhost" || hostname.ends_with(".localhost") || hostname.ends_with(".local") {
        return Err(AppError::bad_request("不允许本机、内网或保留地址"));
    }
    if let Ok(ipv4) = Ipv4Addr::from_str(&hostname) {
        if is_private_or_reserved_ipv4(ipv4) {
            return Err(AppError::bad_request("不允许本机、内网或保留地址"));
        }
    } else if hostname.contains(':') {
        let ipv6 = Ipv6Addr::from_str(&hostname)
            .map_err(|_| AppError::bad_request("不允许本机、内网或保留地址"))?;
        let segments = ipv6.segments();
        let first = segments[0];
        let second = segments[1];
        if !(0x2000..=0x3fff).contains(&first)
            || first == 0x2002
            || (first == 0x2001 && (second < 0x200 || second == 0xdb8))
        {
            return Err(AppError::bad_request("不允许本机、内网或保留地址"));
        }
    }
    Ok(url)
}

fn is_private_or_reserved_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    a == 0
        || a == 10
        || a == 127
        || a >= 224
        || (a == 100 && (64..=127).contains(&b))
        || (a == 169 && b == 254)
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && (b == 168 || (b == 0 && (c == 0 || c == 2))))
        || (a == 198 && (b == 18 || b == 19 || (b == 51 && c == 100)))
        || (a == 203 && b == 0 && c == 113)
}

/// 站点去重键：协议+主机+去尾斜杠路径+查询串；忽略片段与默认端口。
pub fn friend_url_key(value: &str) -> String {
    let Ok(url) = Url::parse(value) else {
        return String::new();
    };
    if !matches!(url.scheme(), "http" | "https") {
        return String::new();
    }
    let origin = url.origin().ascii_serialization();
    let path = url.path().trim_end_matches('/');
    let query = url
        .query()
        .map(|value| format!("?{value}"))
        .unwrap_or_default();
    format!("{origin}{path}{query}")
}

pub fn is_friend_image_url(value: &str) -> bool {
    let image = value.trim();
    if image.is_empty() {
        return false;
    }
    if image.to_ascii_lowercase().starts_with("http://")
        || image.to_ascii_lowercase().starts_with("https://")
    {
        return friend_web_url(image).is_ok();
    }
    if image.starts_with("//")
        || image
            .chars()
            .any(|character| matches!(character, ':' | '\\' | '?' | '#'))
    {
        return false;
    }
    let normalized = image.strip_prefix("./").unwrap_or(image);
    let normalized = normalized.strip_prefix('/').unwrap_or(normalized);
    normalized.split('/').all(|part| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && !part.chars().any(|character| (character as u32) < 32)
    })
}

pub fn normalize_friend_draft(draft: &Value, existing: &Value) -> Result<Value, AppError> {
    let Some(draft_object) = draft.as_object() else {
        return Err(AppError::bad_request("友链内容必须为对象"));
    };
    let mut row: Map<String, Value> = existing.as_object().cloned().unwrap_or_default();
    for (key, value) in draft_object {
        row.insert(key.clone(), value.clone());
    }

    for (field, label) in [
        ("title", "站点名称"),
        ("desc", "站点描述"),
        ("siteurl", "站点链接"),
        ("imgurl", "头像链接"),
    ] {
        let value = row
            .get(field)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| AppError::bad_request(format!("{label}不能为空")))?;
        row.insert(field.to_string(), Value::String(value.to_string()));
    }
    let siteurl = row.get("siteurl").and_then(Value::as_str).unwrap_or("");
    let site = friend_web_url(siteurl)?;
    let imgurl = row.get("imgurl").and_then(Value::as_str).unwrap_or("");
    if !is_friend_image_url(imgurl) {
        return Err(AppError::bad_request(
            "头像链接必须为 HTTP(S) 地址或合法本地图片路径",
        ));
    }
    row.entry("enabled".to_string())
        .or_insert(Value::Bool(true));
    row.entry("weight".to_string()).or_insert(Value::from(5));
    if !row.get("enabled").map(Value::is_boolean).unwrap_or(false) {
        return Err(AppError::bad_request(
            "友链需要 enabled 布尔值和 weight 数字",
        ));
    }
    if !row
        .get("weight")
        .and_then(Value::as_f64)
        .map(f64::is_finite)
        .unwrap_or(false)
    {
        return Err(AppError::bad_request(
            "友链需要 enabled 布尔值和 weight 数字",
        ));
    }
    if let Some(featured) = row.get("featured") {
        if !featured.is_boolean() {
            return Err(AppError::bad_request("featured 必须为布尔值"));
        }
    }
    if let Some(tags) = row.get("tags") {
        if !tags
            .as_array()
            .map(|items| items.iter().all(Value::is_string))
            .unwrap_or(false)
        {
            return Err(AppError::bad_request("tags 必须为字符串数组"));
        }
    }
    for field in ["image", "cover"] {
        if let Some(value) = row.get(field) {
            let Some(text) = value.as_str() else {
                return Err(AppError::bad_request(
                    "封面必须为 HTTP(S) 地址或合法本地图片路径",
                ));
            };
            if !text.trim().is_empty() && !is_friend_image_url(text) {
                return Err(AppError::bad_request(
                    "封面必须为 HTTP(S) 地址或合法本地图片路径",
                ));
            }
        }
    }
    if let Some(linkpage) = row.get("linkpage") {
        let Some(text) = linkpage.as_str() else {
            return Err(AppError::bad_request("对方友链页地址必须为字符串"));
        };
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            let link = friend_web_url(trimmed)?;
            if link.origin().ascii_serialization() != site.origin().ascii_serialization() {
                return Err(AppError::bad_request("友链页面必须与站点同源"));
            }
        }
        row.insert("linkpage".to_string(), Value::String(trimmed.to_string()));
    }
    Ok(Value::Object(row))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn url_key_normalizes_default_ports_and_ignores_fragments_but_keeps_query() {
        assert_eq!(
            friend_url_key("https://EXAMPLE.test:443/path/?a=1#anchor"),
            "https://example.test/path?a=1"
        );
        assert_ne!(
            friend_url_key("https://example.test/?a=1"),
            friend_url_key("https://example.test/?a=2")
        );
    }

    #[test]
    fn rejects_private_credentials_and_nonstandard_ports() {
        for value in [
            "http://127.0.0.1/",
            "http://10.0.0.1/",
            "http://192.168.1.1/",
            "http://[::1]/",
            "http://localhost/",
            "http://example.local/",
            "https://user:pass@example.test/",
            "https://example.test:8443/",
            "javascript:alert(1)",
        ] {
            assert!(friend_web_url(value).is_err(), "{value}");
        }
        assert!(friend_web_url("https://example.test/").is_ok());
        assert!(friend_web_url("https://[2606:4700:4700::1111]/").is_ok());
    }

    #[test]
    fn normalizes_friend_defaults_and_preserves_custom_metadata() {
        let friend = json!({
            "title": "Friend", "desc": "Description", "siteurl": "https://example.test/",
            "imgurl": "https://cdn.example.test/avatar.png", "custom": {"keep": true}
        });
        let row = normalize_friend_draft(&friend, &json!({})).unwrap();
        assert_eq!(row["enabled"], true);
        assert_eq!(row["weight"], 5);
        assert_eq!(row["custom"], json!({"keep": true}));
        let edited = normalize_friend_draft(&json!({"title": "Updated"}), &row).unwrap();
        assert_eq!(edited["title"], "Updated");
        assert_eq!(edited["enabled"], true);
    }

    #[test]
    fn rejects_bad_images_duplicate_like_paths_and_cross_origin_linkpage() {
        let base = json!({
            "title": "Friend", "desc": "Description", "siteurl": "https://blog.example.test/",
            "imgurl": "https://cdn.example.test/avatar.png"
        });
        for image in [
            "javascript:alert(1)",
            "data:image/svg+xml,bad",
            "//evil.test/a.png",
            "/../../secret.png",
        ] {
            let mut draft = base.clone();
            draft["imgurl"] = json!(image);
            assert!(
                normalize_friend_draft(&draft, &json!({})).is_err(),
                "{image}"
            );
        }
        let mut draft = base.clone();
        draft["linkpage"] = json!("https://other.test/friends/");
        assert!(normalize_friend_draft(&draft, &json!({})).is_err());
        let mut draft = base.clone();
        draft["imgurl"] = json!("/assets/avatar.png");
        assert!(normalize_friend_draft(&draft, &json!({})).is_ok());
    }
}
