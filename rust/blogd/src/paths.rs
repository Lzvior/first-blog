/// 路径规则与 Node `writing-handler.mjs` / `content-management.mjs` 保持一致：
/// 逐段校验 Unicode 字母数字开头，拒绝 `..`、空段、反斜杠与过长路径。
pub const POSTS_DIR: &str = "src/content/posts";
pub const LIST_SKIP_DIRS: [&str; 3] = ["assets", "image", "node_modules"];

pub fn is_valid_segment(segment: &str) -> bool {
    if segment.is_empty() || segment.contains("..") {
        return false;
    }
    let mut chars = segment.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_alphanumeric() {
        return false;
    }
    chars.all(|character| character.is_alphanumeric() || matches!(character, '.' | '_' | '-'))
}

pub fn valid_file_path(file: &str) -> bool {
    if file.is_empty()
        || file.chars().count() >= 220
        || file.starts_with('/')
        || file.ends_with('/')
    {
        return false;
    }
    file.split('/').all(is_valid_segment)
}

pub fn is_markdown_file(file: &str) -> bool {
    let lower = file.to_ascii_lowercase();
    lower.ends_with(".md") || lower.ends_with(".mdx")
}

pub fn is_post_path(path: &str, posts_dir: &str) -> bool {
    let Some(relative) = path.strip_prefix(&format!("{posts_dir}/")) else {
        return false;
    };
    if !is_markdown_file(relative) {
        return false;
    }
    let segments: Vec<&str> = relative.split('/').collect();
    if segments.iter().any(|segment| !is_valid_segment(segment)) {
        return false;
    }
    if segments.len() == 1 && LIST_SKIP_DIRS.contains(&segments[0]) {
        return false;
    }
    true
}

pub fn normalize_repo_prefix(value: &str) -> String {
    value.trim().trim_matches('/').to_string()
}

pub fn valid_repo(repo: &str) -> bool {
    let mut parts = repo.split('/');
    let (Some(owner), Some(name), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let valid = |part: &str| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && part.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '_' | '.' | '-')
            })
    };
    valid(owner) && valid(name)
}

pub fn valid_iso_date(value: &str) -> bool {
    if value.len() != 10 {
        return false;
    }
    let bytes = value.as_bytes();
    if bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    if bytes
        .iter()
        .enumerate()
        .any(|(index, byte)| index != 4 && index != 7 && !byte.is_ascii_digit())
    {
        return false;
    }
    match chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d") {
        Ok(date) => date.format("%Y-%m-%d").to_string() == value,
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_rules_reject_traversal_and_skip_directories() {
        assert!(valid_file_path("src/content/posts/note.md"));
        assert!(valid_file_path(
            "src/content/posts/cloudflare优选.assets/cover.png"
        ));
        for invalid in [
            "../secret.md",
            "x/../../secret.md",
            "/outside.md",
            "x//note.md",
            "x\\note.md",
        ] {
            assert!(!valid_file_path(invalid), "{invalid}");
        }
        assert!(is_post_path("src/content/posts/note.md", POSTS_DIR));
        assert!(is_post_path("src/content/posts/sub/note.mdx", POSTS_DIR));
        // Node 契约：`image/note.md` 这类二级段是合法文章路径；仅 `note.txt` 被扩展名过滤。
        assert!(is_post_path("src/content/posts/image/note.md", POSTS_DIR));
        assert!(!is_post_path("src/content/posts/note.txt", POSTS_DIR));
    }

    #[test]
    fn repo_and_calendar_validation() {
        assert!(valid_repo("owner/repo"));
        assert!(!valid_repo("owner/repo/extra"));
        assert!(!valid_repo("../repo"));
        assert!(valid_iso_date("2026-02-28"));
        assert!(!valid_iso_date("2026-02-30"));
    }
}
