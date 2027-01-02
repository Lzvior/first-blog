use serde_yaml::{Mapping, Value as YamlValue};

/// 解析结果。`data` 始终为对象；根节点不是对象时视为格式错误。
#[derive(Debug, Clone)]
pub struct ParsedMarkdown {
    pub data: Mapping,
    pub content: String,
}

/// 与 `safe-matter.mjs` 的边界一致：只接受 YAML/JSON Frontmatter，禁用 JS 引擎。
/// 实现沿用 gray-matter 的定界规则（`---` 开头，`\n---` 结束）。
pub fn parse_markdown(source: &str) -> Result<ParsedMarkdown, String> {
    let text = source.strip_prefix('\u{feff}').unwrap_or(source);
    if !text.starts_with("---") || text[3..].starts_with('-') {
        return Ok(ParsedMarkdown {
            data: Mapping::new(),
            content: source.to_string(),
        });
    }
    let after_open = &text[3..];
    let (language_raw, rest) = match after_open.find('\n') {
        Some(index) => (&after_open[..index], &after_open[index..]),
        None => (after_open, ""),
    };
    let language = language_raw.trim().to_lowercase();
    if !matches!(language.as_str(), "" | "yaml" | "yml" | "json") {
        return Err("Frontmatter 仅支持 YAML 或 JSON".to_string());
    }

    let (matter_raw, content_raw) = match rest.find("\n---") {
        Some(index) => (&rest[..index], &rest[index + 4..]),
        None => (rest, ""),
    };
    let mut content = content_raw;
    if let Some(stripped) = content.strip_prefix('\r') {
        content = stripped;
    }
    if let Some(stripped) = content.strip_prefix('\n') {
        content = stripped;
    }

    let block_without_comments = matter_raw
        .split('\n')
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    let block = block_without_comments.trim();
    let data = if block.is_empty() {
        Mapping::new()
    } else if language == "json" {
        let json: serde_json::Value =
            serde_json::from_str(block).map_err(|_| "Frontmatter JSON 格式错误".to_string())?;
        let yaml =
            serde_yaml::to_value(json).map_err(|_| "Frontmatter JSON 格式错误".to_string())?;
        match yaml {
            YamlValue::Mapping(mapping) => mapping,
            YamlValue::Null => Mapping::new(),
            _ => return Err("Frontmatter 必须为对象".to_string()),
        }
    } else {
        let yaml: YamlValue =
            serde_yaml::from_str(block).map_err(|_| "Frontmatter YAML 格式错误".to_string())?;
        match yaml {
            YamlValue::Mapping(mapping) => mapping,
            YamlValue::Null => Mapping::new(),
            _ => return Err("Frontmatter 必须为对象".to_string()),
        }
    };
    Ok(ParsedMarkdown {
        data,
        content: content.to_string(),
    })
}

/// 与 gray-matter + js-yaml 的输出格式兼容：`---\n...\n---\n{content}`。
pub fn stringify_markdown(content: &str, data: &Mapping) -> Result<String, String> {
    let yaml = serde_yaml::to_string(data).map_err(|error| error.to_string())?;
    let yaml = yaml.trim();
    if yaml == "{}" {
        return Ok(ensure_trailing_newline(content));
    }
    let normalized = yaml
        .lines()
        .map(unquote_date_line)
        .collect::<Vec<_>>()
        .join("\n");
    let mut output = format!("---\n{normalized}\n---\n{content}");
    if !output.ends_with('\n') {
        output.push('\n');
    }
    Ok(output)
}

fn ensure_trailing_newline(content: &str) -> String {
    let mut output = content.to_string();
    if !output.ends_with('\n') {
        output.push('\n');
    }
    output
}

/// Node `buildMarkdown` 会把 `published`/`updated` 的日期引号去掉。
fn unquote_date_line(line: &str) -> String {
    for key in ["published", "updated"] {
        let prefix = format!("{key}: '");
        if let Some(rest) = line.strip_prefix(&prefix) {
            if let Some(date) = rest.strip_suffix('\'') {
                if crate::paths::valid_iso_date(date) {
                    return format!("{key}: {date}");
                }
            }
        }
    }
    line.to_string()
}

pub fn get<'a>(mapping: &'a Mapping, key: &str) -> Option<&'a YamlValue> {
    mapping.get(YamlValue::String(key.to_string()))
}

pub fn get_string(mapping: &Mapping, key: &str) -> Option<String> {
    match get(mapping, key) {
        Some(YamlValue::String(value)) => Some(value.clone()),
        Some(YamlValue::Number(value)) => Some(value.to_string()),
        Some(YamlValue::Bool(value)) => Some(value.to_string()),
        _ => None,
    }
}

/// 近似 JavaScript `String(value ?? '')`；对象/数组不用于文章元数据。
pub fn js_string(value: Option<&YamlValue>) -> String {
    match value {
        None | Some(YamlValue::Null) => String::new(),
        Some(YamlValue::String(value)) => value.clone(),
        Some(YamlValue::Bool(value)) => value.to_string(),
        Some(YamlValue::Number(value)) => value.to_string(),
        Some(YamlValue::Sequence(values)) => values
            .iter()
            .map(|value| js_string(Some(value)))
            .collect::<Vec<_>>()
            .join(","),
        Some(YamlValue::Mapping(_)) => "[object Object]".to_string(),
        Some(YamlValue::Tagged(tagged)) => js_string(Some(&tagged.value)),
    }
}

/// Node `formatDate`：Date → ISO 日期；其他值取字符串前 10 个字符。
pub fn format_date(value: Option<&YamlValue>) -> String {
    match value {
        None | Some(YamlValue::Null) => String::new(),
        Some(YamlValue::String(value)) => value.chars().take(10).collect(),
        Some(YamlValue::Number(value)) => value.to_string().chars().take(10).collect(),
        Some(YamlValue::Bool(value)) => value.to_string().chars().take(10).collect(),
        Some(YamlValue::Sequence(_)) | Some(YamlValue::Mapping(_)) => String::new(),
        Some(YamlValue::Tagged(tagged)) => format_date(Some(&tagged.value)),
    }
}

pub fn is_truthy(value: Option<&YamlValue>) -> bool {
    match value {
        None | Some(YamlValue::Null) => false,
        Some(YamlValue::Bool(value)) => *value,
        Some(YamlValue::Number(value)) => {
            value.as_f64().map(|number| number != 0.0).unwrap_or(false)
        }
        Some(YamlValue::String(value)) => !value.is_empty(),
        Some(YamlValue::Sequence(values)) => !values.is_empty(),
        Some(YamlValue::Mapping(values)) => !values.is_empty(),
        Some(YamlValue::Tagged(tagged)) => is_truthy(Some(&tagged.value)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_yaml_json_and_rejects_executable_engines() {
        for source in [
            "---\ntitle: Note\n---\nBody",
            "---yaml\ntitle: Note\n---\nBody",
            "---YML\ntitle: Note\n---\nBody",
            "---json\n{\"title\":\"Note\"}\n---\nBody",
        ] {
            let parsed = parse_markdown(source).unwrap();
            assert_eq!(get_string(&parsed.data, "title").as_deref(), Some("Note"));
            assert_eq!(parsed.content, "Body");
        }
        for language in ["js", "javascript", "coffee", "coffeescript"] {
            let source = format!("---{language}\n({{ title: \"Safe test data\" }})\n---\nbody");
            assert!(parse_markdown(&source).unwrap_err().contains("Frontmatter"));
        }
    }

    #[test]
    fn round_trips_dates_and_preserves_custom_fields() {
        let source = "---\ntitle: Existing\ncustom: keep\npublished: 2026-09-19\n---\nbody";
        let parsed = parse_markdown(source).unwrap();
        let mut data = parsed.data;
        data.insert(
            YamlValue::String("title".into()),
            YamlValue::String("Updated".into()),
        );
        data.insert(
            YamlValue::String("published".into()),
            YamlValue::String("2026-09-30".into()),
        );
        data.insert(
            YamlValue::String("tags".into()),
            YamlValue::Sequence(vec![YamlValue::String("rust".into())]),
        );
        let output = stringify_markdown("edited", &data).unwrap();
        assert!(output.starts_with("---\n"));
        assert!(output.contains("custom: keep"));
        assert!(output.contains("published: 2026-09-30"));
        let reparsed = parse_markdown(&output).unwrap();
        assert_eq!(
            get_string(&reparsed.data, "title").as_deref(),
            Some("Updated")
        );
        assert_eq!(reparsed.content, "edited\n");
    }
}
