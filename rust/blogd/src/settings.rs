use crate::config::{ContentConfig, Provider, ProviderConfig, StorageMode};
use crate::error::AppError;
use crate::paths::valid_repo;
use crate::state::AppState;
use crate::util::random_uuid;
use serde_json::{json, Map, Value};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsMode {
    Server,
    RepoAuto,
    Repo,
}

impl SettingsMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Server => "server",
            Self::RepoAuto => "repo-auto",
            Self::Repo => "repo",
        }
    }

    /// Node `canonicalMode` 兼容旧名称 `server-github` / `github`。
    pub fn canonical(value: &str) -> Option<Self> {
        match value.trim() {
            "server" => Some(Self::Server),
            "repo-auto" | "server-github" => Some(Self::RepoAuto),
            "repo" | "github" => Some(Self::Repo),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default)]
struct ProviderOverride {
    repo: Option<String>,
    branch: Option<String>,
    token: Option<String>,
}

fn override_from_object(object: Option<&Map<String, Value>>) -> ProviderOverride {
    let field = |key: &str| {
        object
            .and_then(|object| object.get(key))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    ProviderOverride {
        repo: field("repo"),
        branch: field("branch"),
        token: field("token"),
    }
}

fn target_config(
    base: &ContentConfig,
    mode: SettingsMode,
    provider: Provider,
    override_cfg: &ProviderOverride,
) -> ContentConfig {
    let mut next = base.clone();
    let config = next.provider_config_mut(provider);
    apply_override(config, override_cfg);
    next.provider = provider;
    match mode {
        SettingsMode::Server => {
            next.storage_mode = StorageMode::Server;
            next.mirror = None;
        }
        SettingsMode::RepoAuto => {
            next.storage_mode = StorageMode::Server;
            next.mirror = Some(provider);
        }
        SettingsMode::Repo => {
            next.storage_mode = StorageMode::Repo;
            next.mirror = None;
        }
    }
    next
}

fn apply_override(config: &mut ProviderConfig, override_cfg: &ProviderOverride) {
    if let Some(repo) = &override_cfg.repo {
        config.repo = repo.clone();
    }
    if let Some(branch) = &override_cfg.branch {
        config.branch = branch.clone();
    }
    if let Some(token) = &override_cfg.token {
        config.token = token.clone();
    }
}

async fn read_saved_json(path: Option<&Path>) -> Value {
    let Some(path) = path else {
        return json!({});
    };
    match tokio::fs::read_to_string(path).await {
        Ok(text) => match serde_json::from_str::<Value>(&text) {
            Ok(value) if value.is_object() => value,
            Ok(_) => {
                eprintln!("[blogd] 站点设置文件不是对象，已忽略");
                json!({})
            }
            Err(error) => {
                eprintln!("[blogd] 读取站点设置失败: {error}");
                json!({})
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(error) => {
            eprintln!("[blogd] 读取站点设置失败: {error}");
            json!({})
        }
    }
}

/// 启动时恢复站点设置；与 Node 一样，仅当保存的配置仍完整有效时才覆盖环境变量默认值。
pub async fn load_saved_settings(initial: ContentConfig) -> ContentConfig {
    let saved = read_saved_json(initial.settings_file.as_deref()).await;
    let Some(mode) = saved
        .get("mode")
        .and_then(Value::as_str)
        .and_then(SettingsMode::canonical)
    else {
        return initial;
    };
    let provider = saved
        .get("provider")
        .and_then(Value::as_str)
        .and_then(Provider::parse)
        .unwrap_or(initial.provider);
    let saved_provider = saved
        .get("providers")
        .and_then(|providers| providers.get(provider.as_str()))
        .and_then(Value::as_object);
    let override_cfg = override_from_object(saved_provider);
    let next = target_config(&initial, mode, provider, &override_cfg);
    if mode != SettingsMode::Server {
        let config = next.provider_config(provider);
        if !valid_repo(&config.repo) || config.token.is_empty() {
            eprintln!("[blogd] 恢复站点部署方式失败，保留环境变量默认配置");
            return initial;
        }
    }
    next
}

fn provider_public_json(config: &ProviderConfig) -> Value {
    json!({
        "repo": config.repo,
        "branch": config.branch,
        "tokenReady": config.token_ready(),
    })
}

pub fn site_settings_json(config: &ContentConfig, build_enabled: bool) -> Value {
    let mode = match config.storage_mode {
        StorageMode::Server if config.mirror.is_some() => "repo-auto",
        StorageMode::Server => "server",
        StorageMode::Repo => "repo",
    };
    let active = config.active_provider_config();
    json!({
        "mode": mode,
        "storageMode": config.storage_mode.as_str(),
        "mirror": config.mirror.map(Provider::as_str),
        "provider": config.provider.as_str(),
        "repo": active.repo,
        "branch": active.branch,
        "tokenReady": active.token_ready(),
        "providers": {
            "github": provider_public_json(&config.github),
            "cnb": provider_public_json(&config.cnb),
        },
        "buildEnabled": build_enabled,
    })
}

async fn write_saved_json(path: &Path, value: &Value) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "站点设置文件路径无效".to_string())?;
    tokio::fs::create_dir_all(parent)
        .await
        .map_err(|error| error.to_string())?;
    let mut bytes = serde_json::to_vec_pretty(value).map_err(|error| error.to_string())?;
    bytes.push(b'\n');
    let temporary = parent.join(format!("site-settings.{}.tmp", random_uuid()));
    let result = async {
        tokio::fs::write(&temporary, &bytes).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = tokio::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600))
                .await;
        }
        tokio::fs::rename(&temporary, path).await
    }
    .await;
    if let Err(error) = result {
        let _ = tokio::fs::remove_file(&temporary).await;
        return Err(error.to_string());
    }
    Ok(())
}

pub async fn save_site_settings(state: &AppState, payload: &Value) -> Result<Value, AppError> {
    let _guard = state.settings_lock.lock().await;
    let Some(payload_object) = payload.as_object() else {
        return Err(AppError::bad_request("不支持的部署方式"));
    };
    let Some(mode) = payload_object
        .get("mode")
        .and_then(Value::as_str)
        .and_then(SettingsMode::canonical)
    else {
        return Err(AppError::bad_request("不支持的部署方式"));
    };
    let current = state.content.read().await.clone();
    let saved = read_saved_json(current.settings_file.as_deref()).await;
    let saved_providers = saved.get("providers").and_then(Value::as_object);
    let provider = match payload_object.get("provider") {
        Some(value) => {
            let text = value.as_str().unwrap_or("").trim().to_ascii_lowercase();
            if text == "cnb" {
                Provider::Cnb
            } else {
                Provider::Github
            }
        }
        None => saved
            .get("provider")
            .and_then(Value::as_str)
            .and_then(Provider::parse)
            .unwrap_or(current.provider),
    };
    let saved_provider_object = saved_providers
        .and_then(|providers| providers.get(provider.as_str()))
        .and_then(Value::as_object);
    let mut override_cfg = override_from_object(saved_provider_object);
    let field = |key: &str| {
        payload_object
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    if let Some(repo) = field("repo") {
        override_cfg.repo = Some(repo);
    }
    if let Some(branch) = field("branch") {
        override_cfg.branch = Some(branch);
    }
    if let Some(token) = field("token") {
        override_cfg.token = Some(token);
    }
    let next = target_config(&current, mode, provider, &override_cfg);
    if mode != SettingsMode::Server {
        let config = next.provider_config(provider);
        let label = if provider == Provider::Cnb {
            "CNB"
        } else {
            "GitHub"
        };
        if !valid_repo(&config.repo) {
            return Err(AppError::bad_request(format!(
                "请填写 {label} 仓库地址（格式 org/repo）"
            )));
        }
        if config.token.is_empty() {
            return Err(AppError::bad_request(format!(
                "未配置 {label} Token，请填写访问令牌后再切换"
            )));
        }
        if provider == Provider::Cnb {
            return Err(AppError::not_implemented(
                "CNB 存储适配器尚未实现，不能切换到 CNB 仓库模式（TODO）",
            ));
        }
    }

    if let Some(path) = &next.settings_file {
        let mut providers = saved_providers.cloned().unwrap_or_default();
        let mut provider_saved = saved_provider_object.cloned().unwrap_or_default();
        if let Some(repo) = &override_cfg.repo {
            provider_saved.insert("repo".to_string(), Value::String(repo.clone()));
        }
        if let Some(branch) = &override_cfg.branch {
            provider_saved.insert("branch".to_string(), Value::String(branch.clone()));
        }
        if let Some(token) = &override_cfg.token {
            provider_saved.insert("token".to_string(), Value::String(token.clone()));
        }
        providers.insert(provider.as_str().to_string(), Value::Object(provider_saved));
        let saved_value = json!({
            "mode": mode.as_str(),
            "provider": provider.as_str(),
            "providers": Value::Object(providers),
        });
        if let Err(error) = write_saved_json(path, &saved_value).await {
            return Err(AppError::internal(format!("保存站点设置失败：{error}")));
        }
    }
    {
        let mut guard = state.content.write().await;
        *guard = next;
    }
    Ok(site_settings_json(
        &state.content.read().await.clone(),
        state.build.enabled(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_config() -> ContentConfig {
        ContentConfig {
            storage_mode: StorageMode::Server,
            mirror: None,
            provider: Provider::Github,
            github: ProviderConfig {
                repo: "owner/blog".into(),
                branch: "main".into(),
                token: "test-only".into(),
            },
            cnb: ProviderConfig::default(),
            server_root: None,
            data_root: None,
            repo_prefix: "user".into(),
            settings_file: None,
        }
    }

    #[test]
    fn target_modes_map_to_storage_and_mirror() {
        let base = base_config();
        let override_cfg = ProviderOverride {
            repo: Some("new/repo".into()),
            branch: Some("dev".into()),
            token: None,
        };
        let server = target_config(&base, SettingsMode::Server, Provider::Github, &override_cfg);
        assert_eq!(server.storage_mode, StorageMode::Server);
        assert!(server.mirror.is_none());
        let auto = target_config(
            &base,
            SettingsMode::RepoAuto,
            Provider::Github,
            &override_cfg,
        );
        assert_eq!(auto.storage_mode, StorageMode::Server);
        assert_eq!(auto.mirror, Some(Provider::Github));
        let repo = target_config(&base, SettingsMode::Repo, Provider::Github, &override_cfg);
        assert_eq!(repo.storage_mode, StorageMode::Repo);
        assert!(repo.mirror.is_none());
        assert_eq!(repo.github.repo, "new/repo");
        assert_eq!(repo.github.token, "test-only");
    }

    #[test]
    fn public_settings_never_expose_tokens() {
        let value = site_settings_json(&base_config(), true);
        assert_eq!(value["mode"], "server");
        assert_eq!(value["tokenReady"], true);
        assert!(value["providers"]["github"].get("token").is_none());
        assert_eq!(value["buildEnabled"], true);
    }
}
