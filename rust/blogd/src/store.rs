use crate::config::{ContentConfig, Provider, StorageMode};
use crate::error::AppError;
use crate::github::{resolve_branch, GithubStore};
use crate::paths::{is_markdown_file, normalize_repo_prefix, valid_file_path, valid_repo};
use crate::session::sha256_hex;
use crate::state::AppState;
use crate::util::random_uuid;
use async_trait::async_trait;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::AsyncWriteExt;
use tokio::sync::Mutex;

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct CommitInfo {
    pub sha: String,
    pub url: String,
}

#[derive(Clone, Debug)]
pub struct StoredFile {
    pub source: String,
    pub version: String,
}

#[derive(Clone, Debug, Default)]
pub struct SaveResult {
    pub version: Option<String>,
    pub commit: Option<CommitInfo>,
    pub mirror: Option<Value>,
}

#[async_trait]
pub trait ContentStore: Send + Sync {
    async fn read(&self, file: &str) -> Result<Option<StoredFile>, AppError>;
    async fn read_binary(&self, file: &str) -> Result<Option<Vec<u8>>, AppError>;
    async fn list(&self, prefix: &str) -> Result<Vec<String>, AppError>;
    async fn write(
        &self,
        file: &str,
        bytes: Option<Vec<u8>>,
        expected: Option<String>,
        message: Option<&str>,
    ) -> Result<SaveResult, AppError>;
}

/// 本地内容仓库：SHA-256 版本、逐段路径校验、符号链接拒绝、全局写锁。
pub struct LocalStore {
    root: PathBuf,
    write_lock: Mutex<()>,
}

impl LocalStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        let root = std::path::absolute(&root).unwrap_or(root);
        Self {
            root,
            write_lock: Mutex::new(()),
        }
    }

    fn is_link_or_reparse(metadata: &std::fs::Metadata) -> bool {
        if metadata.file_type().is_symlink() {
            return true;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
            if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return true;
            }
        }
        false
    }

    async fn target(&self, file: &str) -> Result<PathBuf, AppError> {
        if !valid_file_path(file) {
            return Err(AppError::bad_request("路径无效"));
        }
        let full = self.root.join(file);
        if !full.starts_with(&self.root) {
            return Err(AppError::bad_request("路径越界"));
        }
        let mut current = self.root.clone();
        for segment in file.split('/') {
            current.push(segment);
            match tokio::fs::symlink_metadata(&current).await {
                Ok(metadata) => {
                    if Self::is_link_or_reparse(&metadata) {
                        return Err(AppError::bad_request("不允许符号链接路径"));
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(AppError::internal(format!("读取路径失败：{error}")));
                }
            }
        }
        Ok(full)
    }

    async fn read_raw(&self, file: &str) -> Result<Option<(Vec<u8>, String)>, AppError> {
        let full = self.target(file).await?;
        match tokio::fs::read(&full).await {
            Ok(bytes) => {
                let version = sha256_hex(&bytes);
                Ok(Some((bytes, version)))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(AppError::internal(format!("读取内容失败：{error}"))),
        }
    }
}

#[async_trait]
impl ContentStore for LocalStore {
    async fn read(&self, file: &str) -> Result<Option<StoredFile>, AppError> {
        Ok(self
            .read_raw(file)
            .await?
            .map(|(bytes, version)| StoredFile {
                source: String::from_utf8_lossy(&bytes).into_owned(),
                version,
            }))
    }

    async fn read_binary(&self, file: &str) -> Result<Option<Vec<u8>>, AppError> {
        Ok(self.read_raw(file).await?.map(|(bytes, _)| bytes))
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>, AppError> {
        let directory = self.target(prefix).await?;
        let mut results = Vec::new();
        let mut stack = vec![(directory, prefix.to_string())];
        while let Some((dir, relative)) = stack.pop() {
            let mut reader = match tokio::fs::read_dir(&dir).await {
                Ok(reader) => reader,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(AppError::internal(format!("读取目录失败：{error}"))),
            };
            while let Some(entry) = reader
                .next_entry()
                .await
                .map_err(|error| AppError::internal(format!("读取目录失败：{error}")))?
            {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with('.') {
                    continue;
                }
                let file_type = entry
                    .file_type()
                    .await
                    .map_err(|error| AppError::internal(format!("读取文件类型失败：{error}")))?;
                if file_type.is_symlink() {
                    continue;
                }
                let file = format!("{relative}/{name}");
                if file_type.is_dir() {
                    stack.push((entry.path(), file));
                } else if file_type.is_file() && is_markdown_file(&name) {
                    results.push(file);
                }
            }
        }
        results.sort();
        Ok(results)
    }

    async fn write(
        &self,
        file: &str,
        bytes: Option<Vec<u8>>,
        expected: Option<String>,
        _message: Option<&str>,
    ) -> Result<SaveResult, AppError> {
        let _guard = self.write_lock.lock().await;
        let full = self.target(file).await?;
        let previous = self.read_raw(file).await?;
        let previous_version = previous.as_ref().map(|(_, version)| version.clone());
        if previous_version != expected {
            return Err(AppError::conflict("版本冲突，请重新读取后合并"));
        }
        let Some(bytes) = bytes else {
            if previous.is_none() {
                return Err(AppError::conflict("版本冲突，请重新读取后合并"));
            }
            match tokio::fs::remove_file(&full).await {
                Ok(()) => {
                    return Ok(SaveResult::default());
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Err(AppError::conflict("版本冲突，请重新读取后合并"));
                }
                Err(error) => return Err(AppError::internal(format!("删除内容失败：{error}"))),
            }
        };
        let parent = full
            .parent()
            .ok_or_else(|| AppError::internal("目标路径无效"))?;
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|error| AppError::internal(format!("创建目录失败：{error}")))?;
        let file_name = full
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| "content".to_string());
        let temporary = parent.join(format!("{file_name}.{}.tmp", random_uuid()));
        let write_result = async {
            // Windows 上 File::create 偶发 PermissionDenied（继承属性/杀毒拦截）；
            // 失败时带上路径与错误，便于排查，不静默吞掉。
            let mut handle = tokio::fs::File::create(&temporary).await.map_err(|error| {
                std::io::Error::new(
                    error.kind(),
                    format!("无法写入临时文件 {}: {error}", temporary.display()),
                )
            })?;
            handle.write_all(&bytes).await?;
            handle.flush().await?;
            drop(handle);
            tokio::fs::rename(&temporary, &full).await
        }
        .await;
        if let Err(error) = write_result {
            let _ = tokio::fs::remove_file(&temporary).await;
            return Err(AppError::internal(format!("写入内容失败：{error}")));
        }
        Ok(SaveResult {
            version: Some(sha256_hex(&bytes)),
            ..Default::default()
        })
    }
}

/// 远端仓库部署前缀包装：内容路径在仓库内加 `WRITING_REPO_PREFIX`。
pub struct PrefixedStore {
    inner: Arc<dyn ContentStore>,
    prefix: String,
}

impl PrefixedStore {
    pub fn new(inner: Arc<dyn ContentStore>, prefix: impl AsRef<str>) -> Self {
        Self {
            inner,
            prefix: normalize_repo_prefix(prefix.as_ref()),
        }
    }

    fn prefixed(&self, file: &str) -> String {
        if self.prefix.is_empty() {
            file.to_string()
        } else {
            format!("{}/{file}", self.prefix)
        }
    }
}

#[async_trait]
impl ContentStore for PrefixedStore {
    async fn read(&self, file: &str) -> Result<Option<StoredFile>, AppError> {
        self.inner.read(&self.prefixed(file)).await
    }

    async fn read_binary(&self, file: &str) -> Result<Option<Vec<u8>>, AppError> {
        self.inner.read_binary(&self.prefixed(file)).await
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>, AppError> {
        if self.prefix.is_empty() {
            return self.inner.list(prefix).await;
        }
        let files = self.inner.list(&self.prefixed(prefix)).await?;
        let strip = format!("{}/", self.prefix);
        Ok(files
            .into_iter()
            .filter_map(|file| file.strip_prefix(&strip).map(str::to_string))
            .collect())
    }

    async fn write(
        &self,
        file: &str,
        bytes: Option<Vec<u8>>,
        expected: Option<String>,
        message: Option<&str>,
    ) -> Result<SaveResult, AppError> {
        self.inner
            .write(&self.prefixed(file), bytes, expected, message)
            .await
    }
}

/// server + 镜像：先写主存储，再单向同步远端；镜像失败只报告、不回滚。
pub struct MirroredStore {
    primary: Arc<dyn ContentStore>,
    mirror: Arc<dyn ContentStore>,
    provider: Provider,
}

impl MirroredStore {
    pub fn new(
        primary: Arc<dyn ContentStore>,
        mirror: Arc<dyn ContentStore>,
        provider: Provider,
    ) -> Self {
        Self {
            primary,
            mirror,
            provider,
        }
    }
}

#[async_trait]
impl ContentStore for MirroredStore {
    async fn read(&self, file: &str) -> Result<Option<StoredFile>, AppError> {
        self.primary.read(file).await
    }

    async fn read_binary(&self, file: &str) -> Result<Option<Vec<u8>>, AppError> {
        self.primary.read_binary(file).await
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>, AppError> {
        self.primary.list(prefix).await
    }

    async fn write(
        &self,
        file: &str,
        bytes: Option<Vec<u8>>,
        expected: Option<String>,
        message: Option<&str>,
    ) -> Result<SaveResult, AppError> {
        let mut saved = self
            .primary
            .write(file, bytes.clone(), expected, message)
            .await?;
        let provider = self.provider.as_str();
        let remote = match self.mirror.read(file).await {
            Ok(remote) => remote,
            Err(error) => {
                saved.mirror = Some(json!({
                    "ok": false, "provider": provider, "error": error.message
                }));
                return Ok(saved);
            }
        };
        if bytes.is_none() && remote.is_none() {
            saved.mirror = Some(json!({ "ok": true, "provider": provider, "skipped": true }));
            return Ok(saved);
        }
        match self
            .mirror
            .write(file, bytes, remote.map(|file| file.version), message)
            .await
        {
            Ok(mirrored) => {
                let mut info = Map::new();
                info.insert("ok".to_string(), Value::Bool(true));
                info.insert("provider".to_string(), Value::String(provider.to_string()));
                if let Some(commit) = mirrored.commit.clone() {
                    saved.commit = Some(commit.clone());
                    if let Ok(commit_value) = serde_json::to_value(commit) {
                        info.insert("commit".to_string(), commit_value);
                    }
                }
                saved.mirror = Some(Value::Object(info));
            }
            Err(error) => {
                saved.mirror = Some(json!({
                    "ok": false, "provider": provider, "error": error.message
                }));
            }
        }
        Ok(saved)
    }
}

pub fn ensure_storage_ready(cfg: &ContentConfig, provider: Provider) -> Result<(), AppError> {
    let config = cfg.provider_config(provider);
    if !valid_repo(&config.repo) {
        let hint = if provider == Provider::Cnb {
            "目标仓库未配置（需设置 CNB_REPO，格式为 org/repo）"
        } else {
            "目标仓库未配置（需设置 WRITING_GITHUB_REPO 或将站点部署在 Vercel）"
        };
        return Err(AppError::bad_request(hint));
    }
    if config.token.is_empty() {
        let hint = if provider == Provider::Cnb {
            "未配置 CNB_TOKEN 环境变量（请在部署平台环境变量中添加后重新部署）"
        } else {
            "未配置 GITHUB_TOKEN 环境变量（Vercel 项目设置中添加后需重新部署）"
        };
        return Err(AppError::internal(hint));
    }
    Ok(())
}

async fn build_remote(
    state: &AppState,
    cfg: &ContentConfig,
    provider: Provider,
) -> Result<(Arc<dyn ContentStore>, String), AppError> {
    if provider == Provider::Cnb {
        return Err(AppError::not_implemented("CNB 存储适配器尚未实现（TODO）"));
    }
    ensure_storage_ready(cfg, provider)?;
    let config = cfg.provider_config(provider);
    let branch = resolve_branch(
        &state.http,
        &state.github_api_base,
        &config.repo,
        &config.token,
        &config.branch,
    )
    .await?;
    let store: Arc<dyn ContentStore> = Arc::new(GithubStore::new(
        state.http.clone(),
        state.github_api_base.clone(),
        config.repo.clone(),
        branch.clone(),
        config.token.clone(),
    ));
    Ok((store, branch))
}

fn with_prefix(store: Arc<dyn ContentStore>, prefix: &str) -> Arc<dyn ContentStore> {
    if normalize_repo_prefix(prefix).is_empty() {
        store
    } else {
        Arc::new(PrefixedStore::new(store, prefix))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MirrorPolicy {
    Default,
    Disabled,
}

pub struct BuiltStore {
    pub store: Arc<dyn ContentStore>,
    pub branch: String,
}

pub async fn build_store(
    state: &AppState,
    cfg: &ContentConfig,
    mirror_policy: MirrorPolicy,
) -> Result<BuiltStore, AppError> {
    match cfg.storage_mode {
        StorageMode::Server => {
            let root = cfg
                .server_root
                .as_ref()
                .ok_or_else(|| AppError::internal("服务器存储模式需要 WRITING_SERVER_ROOT"))?;
            let primary: Arc<dyn ContentStore> = Arc::new(LocalStore::new(root.clone()));
            if let Some(mirror_provider) = cfg.mirror {
                if mirror_policy == MirrorPolicy::Default {
                    let (remote, _) = build_remote(state, cfg, mirror_provider).await?;
                    let remote = with_prefix(remote, &cfg.repo_prefix);
                    let store: Arc<dyn ContentStore> =
                        Arc::new(MirroredStore::new(primary, remote, mirror_provider));
                    return Ok(BuiltStore {
                        store,
                        branch: cfg.active_provider_config().branch.clone(),
                    });
                }
            }
            Ok(BuiltStore {
                store: primary,
                branch: cfg.active_provider_config().branch.clone(),
            })
        }
        StorageMode::Repo => {
            let (remote, branch) = build_remote(state, cfg, cfg.provider).await?;
            Ok(BuiltStore {
                store: with_prefix(remote, &cfg.repo_prefix),
                branch,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ContentConfig;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tempfile::tempdir;

    struct FailingRemote {
        fail_read: AtomicBool,
    }

    #[async_trait]
    impl ContentStore for FailingRemote {
        async fn read(&self, _file: &str) -> Result<Option<StoredFile>, AppError> {
            if self.fail_read.load(Ordering::Relaxed) {
                Err(AppError::internal("upstream unavailable"))
            } else {
                Ok(None)
            }
        }
        async fn read_binary(&self, _file: &str) -> Result<Option<Vec<u8>>, AppError> {
            Ok(None)
        }
        async fn list(&self, _prefix: &str) -> Result<Vec<String>, AppError> {
            Ok(Vec::new())
        }
        async fn write(
            &self,
            _file: &str,
            _bytes: Option<Vec<u8>>,
            _expected: Option<String>,
            _message: Option<&str>,
        ) -> Result<SaveResult, AppError> {
            Err(AppError::internal("upstream unavailable"))
        }
    }

    #[tokio::test]
    async fn local_store_writes_reads_and_detects_stale_versions() {
        let dir = tempdir().unwrap();
        let store = LocalStore::new(dir.path());
        let saved = store
            .write(
                "src/content/posts/note.md",
                Some(b"# Note".to_vec()),
                None,
                None,
            )
            .await
            .unwrap();
        let version = saved.version.unwrap();
        let read = store
            .read("src/content/posts/note.md")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(read.source, "# Note");
        assert_eq!(read.version, version);
        assert_eq!(
            store.list("src/content/posts").await.unwrap(),
            vec!["src/content/posts/note.md"]
        );
        let error = store
            .write(
                "src/content/posts/note.md",
                Some(b"stale".to_vec()),
                Some("stale".to_string()),
                None,
            )
            .await
            .unwrap_err();
        assert_eq!(error.status.as_u16(), 409);
        store
            .write("src/content/posts/note.md", None, Some(version), None)
            .await
            .unwrap();
        assert!(store
            .read("src/content/posts/note.md")
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn local_store_rejects_traversal_and_symlinks() {
        let dir = tempdir().unwrap();
        let store = LocalStore::new(dir.path());
        for invalid in [
            "../secret.md",
            "x/../../secret.md",
            "/outside.md",
            "x//note.md",
        ] {
            let error = store.read(invalid).await.unwrap_err();
            assert_eq!(error.status.as_u16(), 400, "{invalid}");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.path(), dir.path().join("linked")).unwrap();
            let error = store.read("linked/secret.md").await.unwrap_err();
            assert!(error.message.contains("符号链接"));
        }
    }

    #[tokio::test]
    async fn simultaneous_local_writes_only_one_succeeds() {
        let dir = tempdir().unwrap();
        let store = Arc::new(LocalStore::new(dir.path()));
        let version = store
            .write("notes/Note.md", Some(b"original".to_vec()), None, None)
            .await
            .unwrap()
            .version
            .unwrap();
        let first = {
            let store = store.clone();
            let version = version.clone();
            tokio::spawn(async move {
                store
                    .write(
                        "notes/Note.md",
                        Some(b"first update".to_vec()),
                        Some(version),
                        None,
                    )
                    .await
            })
        };
        let second = {
            let store = store.clone();
            tokio::spawn(async move {
                store
                    .write(
                        "notes/Note.md",
                        Some(b"second update".to_vec()),
                        Some(version),
                        None,
                    )
                    .await
            })
        };
        let (first, second) = (first.await.unwrap(), second.await.unwrap());
        assert_eq!(usize::from(first.is_ok()) + usize::from(second.is_ok()), 1);
        let rejected = first.err().or_else(|| second.err()).unwrap();
        assert_eq!(rejected.status.as_u16(), 409);
    }

    #[tokio::test]
    async fn prefix_and_mirror_preserve_local_data_on_remote_failure() {
        let dir = tempdir().unwrap();
        let primary = Arc::new(LocalStore::new(dir.path().join("primary")));
        let remote = Arc::new(LocalStore::new(dir.path().join("remote")));
        let store = MirroredStore::new(
            primary.clone(),
            Arc::new(PrefixedStore::new(remote.clone(), "user")),
            Provider::Github,
        );
        let saved = store
            .write(
                "src/content/posts/mirrored.md",
                Some(b"# Mirrored".to_vec()),
                None,
                None,
            )
            .await
            .unwrap();
        assert_eq!(saved.mirror.as_ref().unwrap()["ok"], true);
        assert_eq!(
            primary
                .read("src/content/posts/mirrored.md")
                .await
                .unwrap()
                .unwrap()
                .source,
            "# Mirrored"
        );
        assert_eq!(
            remote
                .read("user/src/content/posts/mirrored.md")
                .await
                .unwrap()
                .unwrap()
                .source,
            "# Mirrored"
        );
        assert_eq!(
            remote.list("user/src/content/posts").await.unwrap(),
            vec!["user/src/content/posts/mirrored.md"]
        );

        let failing = Arc::new(FailingRemote {
            fail_read: AtomicBool::new(true),
        });
        let store = MirroredStore::new(
            Arc::new(LocalStore::new(dir.path().join("primary2"))),
            failing,
            Provider::Github,
        );
        let saved = store
            .write(
                "src/content/posts/kept.md",
                Some(b"# Kept".to_vec()),
                None,
                None,
            )
            .await
            .unwrap();
        assert_eq!(saved.mirror.as_ref().unwrap()["ok"], false);
        assert_eq!(
            store
                .read("src/content/posts/kept.md")
                .await
                .unwrap()
                .unwrap()
                .source,
            "# Kept"
        );
    }

    #[test]
    fn storage_readiness_messages_match_contract() {
        let cfg = ContentConfig {
            storage_mode: StorageMode::Repo,
            mirror: None,
            provider: Provider::Github,
            github: Default::default(),
            cnb: Default::default(),
            server_root: None,
            data_root: None,
            repo_prefix: String::new(),
            settings_file: None,
        };
        let error = ensure_storage_ready(&cfg, Provider::Github).unwrap_err();
        assert!(error.message.contains("WRITING_GITHUB_REPO"));
    }
}
