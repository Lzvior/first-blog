use crate::build::BuildConfig;
use crate::imgbed::ImgbedConfig;
use crate::session::{AuthConfig, ProxyConfig};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    Github,
    Cnb,
}

impl Provider {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Github => "github",
            Self::Cnb => "cnb",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "github" => Some(Self::Github),
            "cnb" => Some(Self::Cnb),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageMode {
    Server,
    Repo,
}

impl StorageMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Server => "server",
            Self::Repo => "repo",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ProviderConfig {
    pub repo: String,
    pub branch: String,
    pub token: String,
}

impl ProviderConfig {
    pub fn token_ready(&self) -> bool {
        !self.token.is_empty()
    }
}

#[derive(Clone, Debug)]
pub struct ContentConfig {
    pub storage_mode: StorageMode,
    pub mirror: Option<Provider>,
    pub provider: Provider,
    pub github: ProviderConfig,
    pub cnb: ProviderConfig,
    /// `WRITING_SERVER_ROOT`，server 模式本地存储根目录。
    pub server_root: Option<PathBuf>,
    /// `WRITING_SERVER_ROOT || CONTENT_ROOT`，友链申请队列与站点设置文件所在的数据根。
    pub data_root: Option<PathBuf>,
    pub repo_prefix: String,
    pub settings_file: Option<PathBuf>,
}

impl ContentConfig {
    pub fn provider_config(&self, provider: Provider) -> &ProviderConfig {
        match provider {
            Provider::Github => &self.github,
            Provider::Cnb => &self.cnb,
        }
    }

    pub fn provider_config_mut(&mut self, provider: Provider) -> &mut ProviderConfig {
        match provider {
            Provider::Github => &mut self.github,
            Provider::Cnb => &mut self.cnb,
        }
    }

    pub fn active_provider_config(&self) -> &ProviderConfig {
        self.provider_config(self.provider)
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub ui_dir: PathBuf,
    pub auth: AuthConfig,
    pub content: ContentConfig,
    pub build: BuildConfig,
    pub imgbed: ImgbedConfig,
    pub public_allowed_origin: String,
    pub proxy: ProxyConfig,
    pub friend_webhook: Option<String>,
    pub github_api_base: String,
}

fn truthy(value: Option<String>) -> bool {
    value
        .map(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
        .unwrap_or(false)
}

fn parse_u64(value: Option<String>, default: u64) -> u64 {
    value
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(default)
}

fn make_absolute(base: &Path, value: &str) -> PathBuf {
    let path = PathBuf::from(value);
    if path.is_absolute() {
        path
    } else {
        base.join(path)
    }
}

fn resolve_ui_dir(explicit: Option<String>, cwd: &Path) -> PathBuf {
    if let Some(value) = explicit.filter(|value| !value.trim().is_empty()) {
        return make_absolute(cwd, value.trim());
    }
    for candidate in ["admin/dist", "../admin/dist", "../../admin/dist"] {
        let path = make_absolute(cwd, candidate);
        if path.join("index.html").is_file() {
            return path;
        }
    }
    make_absolute(cwd, "admin/dist")
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    pub fn from_lookup<F>(lookup: F) -> Result<Self, String>
    where
        F: Fn(&str) -> Option<String>,
    {
        let cwd = std::env::current_dir().map_err(|error| format!("无法读取当前目录：{error}"))?;
        let text = |key: &str| {
            lookup(key)
                .map(|value| value.trim().to_string())
                .unwrap_or_default()
        };
        let nonempty = |key: &str| lookup(key).filter(|value| !value.trim().is_empty());

        let host = nonempty("HOST")
            .map(|value| value.trim().to_string())
            .unwrap_or_else(|| "127.0.0.1".to_string());
        let port_raw = nonempty("PORT").unwrap_or_else(|| "8788".to_string());
        let port = port_raw
            .trim()
            .parse::<u16>()
            .map_err(|_| format!("PORT 必须为有效端口：{port_raw}"))?;
        let ui_dir = resolve_ui_dir(lookup("UI_DIR"), &cwd);

        let auth = AuthConfig::from_values(
            lookup("WRITING_PASSWORD")
                .filter(|value| !value.is_empty())
                .as_deref(),
            lookup("WRITING_PASSWORD_HASH").as_deref(),
            lookup("WRITING_SESSION_SECRET")
                .filter(|value| !value.is_empty())
                .as_deref(),
        );

        let vercel_owner = nonempty("VERCEL_GIT_REPO_OWNER").map(|value| value.trim().to_string());
        let vercel_slug = nonempty("VERCEL_GIT_REPO_SLUG").map(|value| value.trim().to_string());
        let explicit_github_repo = text("WRITING_GITHUB_REPO");
        let github_repo = if !explicit_github_repo.is_empty() {
            explicit_github_repo
        } else if let (Some(owner), Some(slug)) = (vercel_owner, vercel_slug) {
            format!("{owner}/{slug}")
        } else {
            String::new()
        };
        // Node 使用 `env.GITHUB_TOKEN ?? env.GH_TOKEN`：GITHUB_TOKEN 即使为空也不再回退。
        let github_token = match lookup("GITHUB_TOKEN") {
            Some(value) => value.trim().to_string(),
            None => text("GH_TOKEN"),
        };
        let github_branch = text("WRITING_GITHUB_BRANCH");
        let github = ProviderConfig {
            repo: github_repo.clone(),
            branch: github_branch.clone(),
            token: github_token.clone(),
        };

        let cnb_branch_raw = text("CNB_BRANCH");
        let cnb = ProviderConfig {
            repo: text("CNB_REPO"),
            branch: if !cnb_branch_raw.is_empty() {
                cnb_branch_raw
            } else if !github_branch.is_empty() {
                github_branch.clone()
            } else {
                "main".to_string()
            },
            token: text("CNB_TOKEN"),
        };

        let has_cnb = !cnb.repo.is_empty() || !cnb.token.is_empty();
        let has_github = !github_repo.is_empty() || !github_token.is_empty() || {
            lookup("VERCEL_GIT_REPO_OWNER").is_some() && lookup("VERCEL_GIT_REPO_SLUG").is_some()
        };
        let provider = match Provider::parse(&text("WRITING_STORAGE_PROVIDER")) {
            Some(provider) => provider,
            None if has_cnb && !has_github => Provider::Cnb,
            None => Provider::Github,
        };
        let storage_mode = if text("WRITING_STORAGE_MODE").eq_ignore_ascii_case("server") {
            StorageMode::Server
        } else {
            StorageMode::Repo
        };
        let mirror = if storage_mode == StorageMode::Server {
            Provider::parse(&text("WRITING_REPO_MIRROR"))
        } else {
            None
        };
        let server_root =
            nonempty("WRITING_SERVER_ROOT").map(|value| make_absolute(&cwd, value.trim()));
        let content_root = nonempty("CONTENT_ROOT").map(|value| make_absolute(&cwd, value.trim()));
        let data_root = server_root.clone().or(content_root);
        let settings_file = match nonempty("WRITING_SITE_SETTINGS_FILE") {
            Some(value) => Some(make_absolute(&cwd, value.trim())),
            None => data_root
                .as_ref()
                .map(|root| root.join("site-settings.json")),
        };
        let content = ContentConfig {
            storage_mode,
            mirror,
            provider,
            github,
            cnb,
            server_root,
            data_root,
            repo_prefix: text("WRITING_REPO_PREFIX").trim_matches('/').to_string(),
            settings_file,
        };

        let releases_raw = text("SITE_RELEASES_DIR");
        let current_raw = text("SITE_CURRENT_LINK");
        let command = text("SITE_BUILD_COMMAND");
        let enabled = !releases_raw.is_empty() && !current_raw.is_empty() && !command.is_empty();
        let build_cwd = match nonempty("SITE_BUILD_CWD") {
            Some(value) => make_absolute(&cwd, value.trim()),
            None => cwd.clone(),
        };
        let build = if enabled {
            BuildConfig {
                enabled: true,
                releases_dir: make_absolute(&cwd, &releases_raw),
                current_link: make_absolute(&cwd, &current_raw),
                command,
                cwd: build_cwd,
                debounce_ms: parse_u64(lookup("SITE_BUILD_DEBOUNCE_MS"), 15000),
                timeout_ms: parse_u64(lookup("SITE_BUILD_TIMEOUT_MS"), 15 * 60 * 1000).max(1),
                keep: parse_u64(lookup("SITE_BUILD_KEEP"), 3).max(1) as usize,
            }
        } else {
            BuildConfig::disabled()
        };

        let public_allowed_origin = match nonempty("PUBLIC_ALLOWED_ORIGIN") {
            Some(value) => value.trim().to_string(),
            None => "*".to_string(),
        };
        let proxy = ProxyConfig {
            trust_proxy_headers: truthy(lookup("TRUST_PROXY_HEADERS")),
            trust_cf_headers: truthy(lookup("TRUST_CF_HEADERS")),
            vercel: text("VERCEL") == "1",
            cf_pages: text("CF_PAGES") == "1",
        };
        let friend_webhook = nonempty("FRIEND_APPLY_WEBHOOK")
            .or_else(|| nonempty("WECHAT_WORK_WEBHOOK"))
            .map(|value| value.trim().to_string());

        Ok(Self {
            host,
            port,
            ui_dir,
            auth,
            content,
            build,
            imgbed: ImgbedConfig {
                base_url: text("IMGBED_BASE_URL"),
                token: text("IMGBED_API_TOKEN"),
            },
            public_allowed_origin,
            proxy,
            friend_webhook,
            github_api_base: "https://api.github.com".to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn config(values: &[(&str, &str)]) -> Config {
        let map: HashMap<String, String> = values
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect();
        Config::from_lookup(|key| map.get(key).cloned()).unwrap()
    }

    #[test]
    fn resolves_auth_precedence_and_storage_modes() {
        let cfg = config(&[
            ("WRITING_PASSWORD", "plain-password"),
            ("WRITING_PASSWORD_HASH", "ignored-hash"),
            ("WRITING_STORAGE_MODE", "server"),
            ("WRITING_SERVER_ROOT", "data"),
            ("WRITING_REPO_MIRROR", "github"),
            ("WRITING_GITHUB_REPO", "owner/blog"),
            ("GITHUB_TOKEN", "test-only"),
        ]);
        assert!(cfg.auth.verify_password("plain-password"));
        assert!(!cfg.auth.verify_password("ignored-hash"));
        assert_eq!(cfg.content.storage_mode, StorageMode::Server);
        assert_eq!(cfg.content.mirror, Some(Provider::Github));
        assert_eq!(
            cfg.content
                .settings_file
                .as_ref()
                .unwrap()
                .file_name()
                .unwrap(),
            "site-settings.json"
        );
        assert!(cfg.build.enabled == false);
    }

    #[test]
    fn resolves_provider_fallbacks_and_build_flags() {
        let cfg = config(&[
            ("CNB_REPO", "owner/repo"),
            ("CNB_TOKEN", "test-only"),
            ("SITE_RELEASES_DIR", "releases"),
            ("SITE_CURRENT_LINK", "current"),
            ("SITE_BUILD_COMMAND", "echo ok"),
        ]);
        assert_eq!(cfg.content.provider, Provider::Cnb);
        assert!(cfg.build.enabled);
        assert_eq!(cfg.build.debounce_ms, 15000);
        assert_eq!(cfg.build.keep, 3);
        assert_eq!(cfg.build.cwd, std::env::current_dir().unwrap());
    }

    #[test]
    fn github_token_uses_nullish_not_fallback_when_present_empty() {
        let cfg = config(&[("GITHUB_TOKEN", ""), ("GH_TOKEN", "fallback-token")]);
        assert!(cfg.content.github.token.is_empty());
    }
}
