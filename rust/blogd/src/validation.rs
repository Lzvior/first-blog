use crate::error::AppError;
use crate::friend_data::{friend_url_key, normalize_friend_draft};
use crate::frontmatter::{get, is_truthy, parse_markdown};
use crate::paths::valid_file_path;
use serde_json::{Map, Value};
use serde_yaml::{Mapping, Value as YamlValue};
use std::collections::HashSet;
use url::Url;

const MAX_SOURCE_BYTES: usize = 1024 * 1024;

pub fn is_web_url(value: &str) -> bool {
    Url::parse(value)
        .map(|url| matches!(url.scheme(), "http" | "https"))
        .unwrap_or(false)
}

/// 模块校验。`Ok(Some(source))` 表示需要写回归一化后的 JSON；`Ok(None)` 写回原文。
pub fn validate_content_source(module: &str, source: &str) -> Result<Option<String>, AppError> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err(AppError::bad_request("内容不能为空或超过 1 MB"));
    }
    if matches!(
        module,
        "friends" | "navigation" | "gallery" | "sponsors" | "feeds" | "sidebar" | "announcements"
    ) {
        validate_json_module(module, source)
    } else {
        validate_record_module(module, source)?;
        Ok(None)
    }
}

fn validate_json_module(module: &str, source: &str) -> Result<Option<String>, AppError> {
    let parsed: Value =
        serde_json::from_str(source).map_err(|_| AppError::bad_request("JSON 格式错误"))?;
    let object_config = matches!(module, "sidebar" | "announcements");
    if object_config {
        if !parsed.is_object() {
            return Err(AppError::bad_request("设置内容必须为 JSON 对象"));
        }
    } else if !parsed.is_array() {
        return Err(AppError::bad_request("内容必须为 JSON 数组"));
    }

    if module == "friends" {
        let items = parsed.as_array().expect("array checked");
        let mut seen = HashSet::new();
        let mut normalized = Vec::with_capacity(items.len());
        for item in items {
            let row = normalize_friend_draft(item, &Value::Object(Map::new()))?;
            let key = friend_url_key(row.get("siteurl").and_then(Value::as_str).unwrap_or(""));
            if !seen.insert(key) {
                return Err(AppError::bad_request("站点链接重复，请编辑已有友链"));
            }
            normalized.push(row);
        }
        return Ok(Some(
            serde_json::to_string_pretty(&Value::Array(normalized))
                .map_err(|_| AppError::internal("JSON 序列化失败"))?,
        ));
    }

    if module == "announcements" {
        let normalized = normalize_announcements(&parsed);
        if let Some(error) = validate_announcements(&normalized) {
            return Err(AppError::bad_request(error));
        }
        return Ok(Some(
            serde_json::to_string_pretty(&normalized)
                .map_err(|_| AppError::internal("JSON 序列化失败"))?,
        ));
    }

    if module == "sidebar" {
        let object = parsed.as_object().expect("object checked");
        if let Some(position) = object.get("position") {
            // Node 的 `items.position && !includes(...)` 对缺失/假值不报错。
            if is_json_truthy(position)
                && !matches!(position.as_str(), Some("left" | "right" | "both"))
            {
                return Err(AppError::bad_request("侧栏位置无效"));
            }
        }
        for key in [
            "leftComponents",
            "rightComponents",
            "mobileBottomComponents",
        ] {
            if let Some(value) = object.get(key) {
                if !value.is_array() {
                    return Err(AppError::bad_request(format!("{key} 必须为数组")));
                }
            }
        }
        return Ok(None);
    }

    let mut gallery_ids = HashSet::new();
    for item in parsed.as_array().expect("array checked") {
        let Some(object) = item.as_object() else {
            return Err(AppError::bad_request("列表项必须为对象"));
        };
        for key in [
            "name",
            "title",
            "description",
            "desc",
            "imgurl",
            "image",
            "avatar",
            "cover",
            "location",
            "date",
            "amount",
        ] {
            if let Some(value) = object.get(key) {
                if !value.is_string() {
                    return Err(AppError::bad_request(format!("{key} 必须为字符串")));
                }
            }
        }
        if let Some(tags) = object.get("tags") {
            if !tags
                .as_array()
                .map(|values| values.iter().all(Value::is_string))
                .unwrap_or(false)
            {
                return Err(AppError::bad_request("tags 必须为字符串数组"));
            }
        }
        if module == "navigation" {
            let Some(category) = object.get("category").filter(|value| value.is_string()) else {
                return Err(AppError::bad_request("导航需要 category 和 items"));
            };
            let _ = category;
            let Some(items) = object.get("items").and_then(Value::as_array) else {
                return Err(AppError::bad_request("导航需要 category 和 items"));
            };
            for link in items {
                let Some(link) = link.as_object() else {
                    return Err(AppError::bad_request("导航链接需要名称和 HTTP(S) 地址"));
                };
                let valid_name = link
                    .get("name")
                    .and_then(Value::as_str)
                    .map(|name| !name.trim().is_empty())
                    .unwrap_or(false);
                let valid_url = link
                    .get("url")
                    .and_then(Value::as_str)
                    .map(is_web_url)
                    .unwrap_or(false);
                if !valid_name || !valid_url {
                    return Err(AppError::bad_request("导航链接需要名称和 HTTP(S) 地址"));
                }
                if !link
                    .get("description")
                    .map(Value::is_string)
                    .unwrap_or(false)
                    || !link.get("enabled").map(Value::is_boolean).unwrap_or(false)
                {
                    return Err(AppError::bad_request("导航链接需要 description 和 enabled"));
                }
            }
        } else {
            let name = if module == "friends" {
                object.get("title")
            } else {
                object.get("name")
            };
            if !name
                .and_then(Value::as_str)
                .map(|name| !name.trim().is_empty())
                .unwrap_or(false)
            {
                return Err(AppError::bad_request("列表项需要名称"));
            }
            if module == "friends" || module == "feeds" {
                let link = if module == "friends" {
                    object.get("siteurl")
                } else {
                    object.get("url")
                };
                if !link
                    .and_then(Value::as_str)
                    .map(is_web_url)
                    .unwrap_or(false)
                {
                    return Err(AppError::bad_request("链接必须为 HTTP(S) 地址"));
                }
            }
            if module == "friends" {
                let valid_enabled = object
                    .get("enabled")
                    .map(Value::is_boolean)
                    .unwrap_or(false);
                let valid_weight = object
                    .get("weight")
                    .and_then(Value::as_f64)
                    .map(f64::is_finite)
                    .unwrap_or(false);
                if !valid_enabled || !valid_weight {
                    return Err(AppError::bad_request(
                        "友链需要 enabled 布尔值和 weight 数字",
                    ));
                }
            }
        }
        if module == "gallery" {
            let id = object.get("id").and_then(Value::as_str).unwrap_or("");
            if !valid_file_path(id) || id.contains('/') || !gallery_ids.insert(id.to_string()) {
                return Err(AppError::bad_request("相册 ID 必须唯一且为合法目录名"));
            }
        }
        for key in ["enabled", "draft"] {
            if let Some(value) = object.get(key) {
                if !value.is_boolean() {
                    return Err(AppError::bad_request(format!("{key} 必须为布尔值")));
                }
            }
        }
    }
    Ok(None)
}

fn validate_record_module(module: &str, source: &str) -> Result<(), AppError> {
    let parsed =
        parse_markdown(source).map_err(|_| AppError::bad_request("Frontmatter 格式错误"))?;
    let data = parsed.data;
    for key in [
        "title",
        "name",
        "description",
        "location",
        "device",
        "time",
        "icon",
        "province",
        "city",
        "experience",
        "cover",
    ] {
        if let Some(value) = get(&data, key) {
            if !matches!(value, YamlValue::String(_)) {
                return Err(AppError::bad_request(format!("{key} 必须为字符串")));
            }
        }
    }
    for key in ["draft", "pinned", "comment"] {
        if let Some(value) = get(&data, key) {
            if !matches!(value, YamlValue::Bool(_)) {
                return Err(AppError::bad_request(format!("{key} 必须为布尔值")));
            }
        }
    }
    for key in ["tags", "photos"] {
        if let Some(value) = get(&data, key) {
            let valid = match value {
                YamlValue::Sequence(values) => values
                    .iter()
                    .all(|item| matches!(item, YamlValue::String(_))),
                _ => false,
            };
            if !valid {
                return Err(AppError::bad_request(format!("{key} 必须为字符串数组")));
            }
        }
    }
    if module == "dynamic" && !is_truthy(get(&data, "published")) {
        return Err(AppError::bad_request("动态需要 published 日期"));
    }
    for key in ["published", "date", "updated", "updatedAt"] {
        if let Some(value) = get(&data, key) {
            if !js_date_valid(value) {
                return Err(AppError::bad_request(format!("{key} 日期无效")));
            }
        }
    }
    if module != "dynamic" {
        let title = get_string_trimmed(&data, "title");
        let name = get_string_trimmed(&data, "name");
        if title.is_empty() && name.is_empty() {
            return Err(AppError::bad_request("需要 title 或 name"));
        }
    }
    if module == "places" {
        let lat = get(&data, "lat");
        let lng = get(&data, "lng");
        if let Some(value) = lat {
            if !number_in_range(value, 90.0) {
                return Err(AppError::bad_request("lat 经纬度无效"));
            }
        }
        if let Some(value) = lng {
            if !number_in_range(value, 180.0) {
                return Err(AppError::bad_request("lng 经纬度无效"));
            }
        }
        if lat.is_some() != lng.is_some() {
            return Err(AppError::bad_request("经纬度必须同时填写"));
        }
    }
    if let Some(status) = get(&data, "status") {
        let valid = matches!(status, YamlValue::String(value) if matches!(value.as_str(), "todo" | "active" | "done"));
        if !valid {
            return Err(AppError::bad_request("status 必须为 todo、active 或 done"));
        }
    }
    Ok(())
}

fn get_string_trimmed(data: &Mapping, key: &str) -> String {
    match get(data, key) {
        Some(YamlValue::String(value)) => value.trim().to_string(),
        _ => String::new(),
    }
}

fn number_in_range(value: &YamlValue, limit: f64) -> bool {
    match value {
        YamlValue::Number(number) => number
            .as_f64()
            .map(|number| number.is_finite() && number.abs() <= limit)
            .unwrap_or(false),
        _ => false,
    }
}

fn js_date_valid(value: &YamlValue) -> bool {
    match value {
        YamlValue::String(value) => js_date_string_valid(value),
        YamlValue::Number(number) => number.as_f64().map(f64::is_finite).unwrap_or(false),
        YamlValue::Bool(_) | YamlValue::Null => true,
        _ => false,
    }
}

fn js_date_string_valid(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return false;
    }
    if crate::paths::valid_iso_date(trimmed) {
        return true;
    }
    if chrono::DateTime::parse_from_rfc3339(trimmed).is_ok() {
        return true;
    }
    for format in [
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M",
    ] {
        if chrono::NaiveDateTime::parse_from_str(trimmed, format).is_ok() {
            return true;
        }
    }
    false
}

fn is_json_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(number) => number.as_f64().map(|value| value != 0.0).unwrap_or(false),
        Value::String(value) => !value.is_empty(),
        Value::Array(values) => !values.is_empty(),
        Value::Object(values) => !values.is_empty(),
    }
}

pub fn normalize_announcements(config: &Value) -> Value {
    let mut normalized = config.clone();
    if let Some(items) = normalized.get_mut("items").and_then(Value::as_array_mut) {
        for item in items {
            let Some(object) = item.as_object_mut() else {
                continue;
            };
            let Some(link) = object
                .get("link")
                .and_then(Value::as_str)
                .map(str::trim)
                .map(str::to_string)
            else {
                continue;
            };
            if link.is_empty() {
                object.remove("link");
            } else {
                object.insert("link".to_string(), Value::String(link));
            }
        }
    }
    normalized
}

pub fn validate_announcements(config: &Value) -> Option<String> {
    let Some(object) = config.as_object() else {
        return Some("公告设置格式错误".to_string());
    };
    if !object.get("title").map(Value::is_string).unwrap_or(false)
        || !object
            .get("closable")
            .map(Value::is_boolean)
            .unwrap_or(false)
        || !object.get("items").map(Value::is_array).unwrap_or(false)
    {
        return Some("公告设置格式错误".to_string());
    }
    for (index, item) in object
        .get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        let label = format!("第 {} 条公告", index + 1);
        let Some(item) = item.as_object() else {
            return Some(format!("{label}格式错误"));
        };
        if !item.get("tag").map(Value::is_string).unwrap_or(false)
            || !item
                .get("sort")
                .and_then(Value::as_f64)
                .map(f64::is_finite)
                .unwrap_or(false)
        {
            return Some(format!("{label}格式错误"));
        }
        if !item
            .get("title")
            .and_then(Value::as_str)
            .map(|value| !value.trim().is_empty())
            .unwrap_or(false)
        {
            return Some(format!("{label}标题不能为空"));
        }
        if !item
            .get("content")
            .and_then(Value::as_str)
            .map(|value| !value.trim().is_empty())
            .unwrap_or(false)
        {
            return Some(format!("{label}正文不能为空"));
        }
        let date_ok = item
            .get("time")
            .and_then(Value::as_str)
            .map(|value| crate::paths::valid_iso_date(value) && !value.starts_with("0000-"))
            .unwrap_or(false);
        if !date_ok {
            return Some(format!("{label}日期必须为有效的 YYYY-MM-DD"));
        }
        if let Some(enabled) = item.get("enabled") {
            if !enabled.is_boolean() {
                return Some(format!("{label}启用状态必须为布尔值"));
            }
        }
        if let Some(link) = item.get("link") {
            let valid = link.as_str().map(valid_announcement_link).unwrap_or(false);
            if !valid {
                return Some(format!(
                    "{label}链接必须为单个 / 开头的站内路径或 HTTP(S) 地址，且不能包含反斜杠"
                ));
            }
        }
    }
    None
}

fn valid_announcement_link(value: &str) -> bool {
    let link = value.trim();
    if link.is_empty() {
        return true;
    }
    if link
        .chars()
        .any(|character| character == '\\' || (character as u32) < 32 || (character as u32) == 127)
    {
        return false;
    }
    if link.starts_with('/') {
        return !link.starts_with("//");
    }
    Url::parse(link)
        .map(|url| matches!(url.scheme(), "http" | "https"))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validates_dynamic_records_and_announcements() {
        let valid = "---\npublished: 2026-09-19\ndraft: true\n---\nDraft text";
        assert!(validate_content_source("dynamic", valid).unwrap().is_none());
        let invalid = "---\npublished: invalid\n---\nbody";
        assert!(validate_content_source("dynamic", invalid)
            .unwrap_err()
            .message
            .contains("日期"));
        assert!(validate_content_source("dynamic", "---\n---\nbody").is_err());
        let announcements = json!({
            "title": "公告", "closable": true,
            "items": [{"tag": "更新", "sort": 1, "title": "标题", "content": "正文", "time": "2026-10-01", "link": " /posts/ "}]
        });
        let normalized = normalize_announcements(&announcements);
        assert!(validate_announcements(&normalized).is_none());
        let mut bad = normalized.clone();
        bad["items"][0]["link"] = json!("//evil.test");
        assert!(validate_announcements(&bad).is_some());
    }

    #[test]
    fn friends_are_normalized_and_duplicates_are_rejected() {
        let row = json!({
            "title": "Friend", "desc": "Description", "siteurl": "https://example.test/",
            "imgurl": "https://cdn.example.test/avatar.png"
        });
        let saved = validate_content_source("friends", &json!([row]).to_string())
            .unwrap()
            .unwrap();
        let parsed: Value = serde_json::from_str(&saved).unwrap();
        assert_eq!(parsed[0]["enabled"], true);
        assert_eq!(parsed[0]["weight"], 5);
        let duplicate = json!([
            {"title":"A","desc":"D","siteurl":"https://example.test/","imgurl":"https://cdn.example.test/a.png"},
            {"title":"B","desc":"D","siteurl":"https://EXAMPLE.test:443/#same","imgurl":"https://cdn.example.test/b.png"}
        ]);
        let error = validate_content_source("friends", &duplicate.to_string()).unwrap_err();
        assert!(error.message.contains("重复"));
    }

    #[test]
    fn rejects_executable_frontmatter_and_bad_source_size() {
        for language in ["js", "javascript", "coffee", "coffeescript"] {
            let source = format!("---{language}\n({{ title: \"Safe test data\" }})\n---\nbody");
            assert!(validate_content_source("notebooks", &source).is_err());
        }
        assert!(validate_content_source("notebooks", &"x".repeat(MAX_SOURCE_BYTES + 1)).is_err());
    }
}
