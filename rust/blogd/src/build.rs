use crate::error::AppError;
use crate::util::{now_ms, random_hex, version_stamp};
use serde::Serialize;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant, SystemTime};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{oneshot, Mutex, Notify};

const LOG_MAX_LINES: usize = 200;
const LOG_MAX_LINE_CHARS: usize = 2000;

#[derive(Clone, Debug)]
pub struct BuildConfig {
    pub enabled: bool,
    pub releases_dir: PathBuf,
    pub current_link: PathBuf,
    pub command: String,
    pub cwd: PathBuf,
    pub debounce_ms: u64,
    pub timeout_ms: u64,
    pub keep: usize,
}

impl BuildConfig {
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            releases_dir: PathBuf::new(),
            current_link: PathBuf::new(),
            command: String::new(),
            cwd: PathBuf::new(),
            debounce_ms: 0,
            timeout_ms: 15 * 60 * 1000,
            keep: 3,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct BuildStatus {
    pub state: &'static str,
    pub queued: bool,
    pub version: Option<String>,
    #[serde(rename = "lastSuccessAt")]
    pub last_success_at: Option<i64>,
    #[serde(rename = "lastError")]
    pub last_error: Option<String>,
    #[serde(rename = "lastReason")]
    pub last_reason: Option<String>,
    pub logs: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct BuildResult {
    pub ok: bool,
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

struct PendingRequest {
    reason: String,
    reply: oneshot::Sender<BuildResult>,
}

#[derive(Default)]
struct Inner {
    state: &'static str,
    pending: VecDeque<PendingRequest>,
    version: Option<String>,
    last_success_at: Option<i64>,
    last_error: Option<String>,
    last_reason: Option<String>,
}

type LogBuffer = Arc<StdMutex<VecDeque<String>>>;

/// 串行防抖构建服务：同一时刻只构建一次；防抖窗口内合并请求；
/// 构建期间到达的请求保留到下一轮补跑，避免丢失保存事件。
pub struct BuildService {
    cfg: BuildConfig,
    inner: Arc<Mutex<Inner>>,
    notify: Arc<Notify>,
    logs: LogBuffer,
    worker: StdMutex<Option<tokio::task::JoinHandle<()>>>,
}

impl BuildService {
    pub fn new(cfg: BuildConfig) -> Self {
        let inner = Arc::new(Mutex::new(Inner {
            state: if cfg.enabled { "idle" } else { "disabled" },
            ..Default::default()
        }));
        let notify = Arc::new(Notify::new());
        let logs: LogBuffer = Arc::new(StdMutex::new(VecDeque::new()));
        let sequence = Arc::new(AtomicU64::new(0));
        let worker = if cfg.enabled {
            let worker_cfg = cfg.clone();
            let worker_inner = inner.clone();
            let worker_notify = notify.clone();
            let worker_logs = logs.clone();
            let worker_sequence = sequence.clone();
            Some(tokio::spawn(async move {
                worker_loop(
                    worker_cfg,
                    worker_inner,
                    worker_notify,
                    worker_logs,
                    worker_sequence,
                )
                .await;
            }))
        } else {
            None
        };
        Self {
            cfg,
            inner,
            notify,
            logs,
            worker: StdMutex::new(worker),
        }
    }

    pub fn enabled(&self) -> bool {
        self.cfg.enabled
    }

    pub async fn status(&self) -> BuildStatus {
        let inner = self.inner.lock().await;
        let logs = self
            .logs
            .lock()
            .map(|logs| logs.iter().cloned().collect())
            .unwrap_or_default();
        BuildStatus {
            state: if self.cfg.enabled {
                inner.state
            } else {
                "disabled"
            },
            queued: self.cfg.enabled && !inner.pending.is_empty(),
            version: inner.version.clone(),
            last_success_at: inner.last_success_at,
            last_error: inner.last_error.clone(),
            last_reason: inner.last_reason.clone(),
            logs,
        }
    }

    pub async fn request(&self, reason: impl Into<String>) -> Result<BuildResult, AppError> {
        if !self.cfg.enabled {
            return Err(AppError::unavailable(
                "未配置前台重建（SITE_BUILD_COMMAND）",
            ));
        }
        let (reply, receiver) = oneshot::channel();
        {
            let mut inner = self.inner.lock().await;
            inner.pending.push_back(PendingRequest {
                reason: reason.into(),
                reply,
            });
        }
        self.notify.notify_one();
        receiver
            .await
            .map_err(|_| AppError::internal("前台构建任务已停止"))
    }
}

impl Drop for BuildService {
    fn drop(&mut self) {
        if let Ok(mut worker) = self.worker.lock() {
            if let Some(handle) = worker.take() {
                handle.abort();
            }
        }
    }
}

async fn worker_loop(
    cfg: BuildConfig,
    inner: Arc<Mutex<Inner>>,
    notify: Arc<Notify>,
    logs: LogBuffer,
    sequence: Arc<AtomicU64>,
) {
    loop {
        loop {
            let notified = notify.notified();
            if !inner.lock().await.pending.is_empty() {
                break;
            }
            notified.await;
        }
        if cfg.debounce_ms > 0 {
            {
                let mut state = inner.lock().await;
                if state.pending.is_empty() {
                    continue;
                }
                state.state = "queued";
            }
            tokio::time::sleep(Duration::from_millis(cfg.debounce_ms)).await;
        }
        let (batch, reason) = {
            let mut state = inner.lock().await;
            if state.pending.is_empty() {
                state.state = "idle";
                continue;
            }
            state.state = "building";
            state.last_error = None;
            let batch: Vec<PendingRequest> = state.pending.drain(..).collect();
            let reason = batch[0].reason.clone();
            state.last_reason = Some(reason.clone());
            (batch, reason)
        };
        let seq = sequence.fetch_add(1, Ordering::Relaxed) + 1;
        let publish_result = publish_once(&cfg, &reason, &logs, seq).await;
        let result = {
            let mut state = inner.lock().await;
            match publish_result {
                Ok(version) => {
                    state.version = Some(version.clone());
                    state.last_success_at = Some(now_ms());
                    state.last_error = None;
                    BuildResult {
                        ok: true,
                        version: Some(version),
                        error: None,
                    }
                }
                Err(error) => {
                    state.last_error = Some(error.clone());
                    BuildResult {
                        ok: false,
                        version: state.version.clone(),
                        error: Some(error),
                    }
                }
            }
        };
        for pending in batch {
            let _ = pending.reply.send(result.clone());
        }
        let mut state = inner.lock().await;
        state.state = if state.pending.is_empty() {
            "idle"
        } else if cfg.debounce_ms > 0 {
            "queued"
        } else {
            "idle"
        };
    }
}

fn push_log(logs: &LogBuffer, line: impl Into<String>) {
    let line: String = line.into().chars().take(LOG_MAX_LINE_CHARS).collect();
    if let Ok(mut buffer) = logs.lock() {
        buffer.push_back(line);
        while buffer.len() > LOG_MAX_LINES {
            buffer.pop_front();
        }
    }
}

fn clear_logs(logs: &LogBuffer) {
    if let Ok(mut buffer) = logs.lock() {
        buffer.clear();
    }
}

async fn publish_once(
    cfg: &BuildConfig,
    reason: &str,
    logs: &LogBuffer,
    seq: u64,
) -> Result<String, String> {
    let started = Instant::now();
    let fallback_version = format!("build-{}-{seq}-{}", version_stamp(), random_hex(3));
    let target = cfg.releases_dir.join(&fallback_version);
    clear_logs(logs);
    push_log(logs, format!("[blogd] build start reason={reason}"));
    if let Err(error) = tokio::fs::create_dir_all(&target).await {
        return Err(format!("前台发布失败：无法创建版本目录（{error}）"));
    }
    if let Err(error) = run_build_command(cfg, &target, reason, logs).await {
        let _ = tokio::fs::remove_dir_all(&target).await;
        push_log(logs, format!("[blogd] build failed: {error}"));
        return Err(error);
    }
    let duration_ms = started.elapsed().as_millis() as u64;
    let version = format!("build-{}-{duration_ms}", version_stamp());
    let final_dir = cfg.releases_dir.join(&version);
    let publish_result: Result<(), String> = async {
        if final_dir != target {
            if tokio::fs::try_exists(&final_dir).await.unwrap_or(false) {
                tokio::fs::remove_dir_all(&final_dir)
                    .await
                    .map_err(|error| format!("前台发布失败：{error}"))?;
            }
            tokio::fs::rename(&target, &final_dir)
                .await
                .map_err(|error| format!("前台发布失败：{error}"))?;
        }
        swap_current(&cfg.current_link, &final_dir).await?;
        prune_releases(&cfg.releases_dir, &cfg.current_link, cfg.keep).await?;
        Ok(())
    }
    .await;
    match publish_result {
        Ok(()) => {
            push_log(
                logs,
                format!("[blogd] build published version={version} durationMs={duration_ms}"),
            );
            Ok(version)
        }
        Err(error) => {
            let _ = tokio::fs::remove_dir_all(&final_dir).await;
            let _ = tokio::fs::remove_dir_all(&target).await;
            push_log(logs, format!("[blogd] build failed: {error}"));
            Err(error)
        }
    }
}

async fn run_build_command(
    cfg: &BuildConfig,
    output_dir: &Path,
    reason: &str,
    logs: &LogBuffer,
) -> Result<(), String> {
    let mut command = shell_command(&cfg.command);
    command
        .current_dir(&cfg.cwd)
        .env("SITE_OUTPUT_DIR", output_dir)
        .env("SITE_BUILD_REASON", reason)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = command
        .spawn()
        .map_err(|error| format!("前台构建失败（无法启动构建命令：{error}）"))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let stdout_task = stdout.map(|pipe| {
        let logs = logs.clone();
        tokio::spawn(async move { read_pipe(pipe, logs, "stdout").await })
    });
    let stderr_task = stderr.map(|pipe| {
        let logs = logs.clone();
        tokio::spawn(async move { read_pipe(pipe, logs, "stderr").await })
    });
    let wait_result =
        tokio::time::timeout(Duration::from_millis(cfg.timeout_ms.max(1)), child.wait()).await;
    let result = match wait_result {
        Ok(Ok(status)) => {
            if status.success() {
                Ok(())
            } else {
                Err(format!(
                    "前台构建失败（exit={}）",
                    status
                        .code()
                        .map(|code| code.to_string())
                        .unwrap_or_else(|| "null".to_string())
                ))
            }
        }
        Ok(Err(error)) => Err(format!("前台构建失败（{error}）")),
        Err(_) => {
            kill_process_tree(&mut child).await;
            let _ = child.wait().await;
            Err(format!("前台构建超时（>{}ms）", cfg.timeout_ms))
        }
    };
    if let Some(task) = stdout_task {
        let _ = task.await;
    }
    if let Some(task) = stderr_task {
        let _ = task.await;
    }
    result
}

fn shell_command(command: &str) -> Command {
    #[cfg(windows)]
    {
        let mut cmd = Command::new("cmd");
        // 与 Node `spawn('cmd', ['/c', command])` 一致：命令行必须原样传递，
        // 否则 std 会对整段命令加引号，触发 cmd 的引号剥离规则导致重定向解析失败。
        cmd.arg("/C").raw_arg(command);
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW，避免测试弹出控制台
        cmd
    }
    #[cfg(not(windows))]
    {
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(command);
        cmd
    }
}

async fn read_pipe(pipe: impl tokio::io::AsyncRead + Unpin, logs: LogBuffer, stream: &'static str) {
    let mut reader = BufReader::new(pipe);
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        match reader.read_until(b'\n', &mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let text = String::from_utf8_lossy(&buffer);
                let line = text.trim_end_matches(['\r', '\n']);
                eprintln!("[blogd build {stream}] {line}");
                push_log(&logs, format!("[{stream}] {line}"));
            }
        }
    }
}

async fn kill_process_tree(child: &mut Child) {
    #[cfg(windows)]
    if let Some(pid) = child.id() {
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
    }
    let _ = child.start_kill();
}

async fn swap_current(current_link: &Path, target: &Path) -> Result<(), String> {
    if let Some(parent) = current_link.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|error| format!("前台发布失败：无法创建 current 父目录（{error}）"))?;
    }
    let mut temporary = current_link.as_os_str().to_os_string();
    temporary.push(format!(".{}.{}.tmp", std::process::id(), now_ms()));
    let temporary = PathBuf::from(temporary);
    let _ = tokio::fs::remove_dir_all(&temporary).await;
    let _ = tokio::fs::remove_file(&temporary).await;
    create_directory_link(target, &temporary).await?;
    if tokio::fs::rename(&temporary, current_link).await.is_err() {
        remove_link(current_link).await?;
        tokio::fs::rename(&temporary, current_link)
            .await
            .map_err(|error| {
                let _ = std::fs::remove_dir_all(&temporary);
                format!("前台发布失败：无法切换 current（{error}）")
            })?;
    }
    Ok(())
}

async fn create_directory_link(target: &Path, link: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        let status = Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(link)
            .arg(target)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await
            .map_err(|error| format!("前台发布失败：无法创建目录联接（{error}）"))?;
        if !status.success() {
            return Err("前台发布失败：无法创建目录联接（mklink /J）".to_string());
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        tokio::fs::symlink(target, link)
            .await
            .map_err(|error| format!("前台发布失败：无法创建 current 符号链接（{error}）"))
    }
}

async fn remove_link(path: &Path) -> Result<(), String> {
    let Ok(metadata) = tokio::fs::symlink_metadata(path).await else {
        return Ok(());
    };
    if metadata.file_type().is_symlink() || metadata.file_type().is_dir() {
        #[cfg(windows)]
        {
            if tokio::fs::remove_dir(path).await.is_ok() {
                return Ok(());
            }
        }
        #[cfg(not(windows))]
        {
            let _ = metadata;
        }
        tokio::fs::remove_file(path)
            .await
            .map_err(|error| format!("前台发布失败：无法移除旧 current（{error}）"))
    } else {
        tokio::fs::remove_file(path)
            .await
            .map_err(|error| format!("前台发布失败：无法移除旧 current（{error}）"))
    }
}

async fn prune_releases(
    releases_dir: &Path,
    current_link: &Path,
    keep: usize,
) -> Result<(), String> {
    let active_name = tokio::fs::read_link(current_link)
        .await
        .ok()
        .and_then(|target| target.file_name().map(|name| name.to_os_string()));
    let mut entries: Vec<(String, SystemTime)> = Vec::new();
    let mut reader = tokio::fs::read_dir(releases_dir)
        .await
        .map_err(|error| format!("前台发布失败：无法读取 releases（{error}）"))?;
    while let Ok(Some(entry)) = reader.next_entry().await {
        let Ok(file_type) = entry.file_type().await else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let modified = entry
            .metadata()
            .await
            .ok()
            .and_then(|metadata| metadata.modified().ok())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        entries.push((name, modified));
    }
    let keep = keep.max(1);
    let excess = entries.len().saturating_sub(keep);
    if excess == 0 {
        return Ok(());
    }
    entries.sort_by(|left, right| left.1.cmp(&right.1).then_with(|| left.0.cmp(&right.0)));
    let mut removed = 0;
    for (name, _) in entries {
        if removed >= excess {
            break;
        }
        if active_name
            .as_deref()
            .map(|active| active == std::ffi::OsStr::new(&name))
            .unwrap_or(false)
        {
            continue;
        }
        if tokio::fs::remove_dir_all(releases_dir.join(&name))
            .await
            .is_ok()
        {
            removed += 1;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn test_config(
        root: &Path,
        command: &str,
        debounce_ms: u64,
        timeout_ms: u64,
        keep: usize,
    ) -> BuildConfig {
        BuildConfig {
            enabled: true,
            releases_dir: root.join("releases"),
            current_link: root.join("current"),
            command: command.to_string(),
            cwd: root.to_path_buf(),
            debounce_ms,
            timeout_ms,
            keep,
        }
    }

    #[cfg(windows)]
    const WRITE_OK: &str = "echo ok> \"%SITE_OUTPUT_DIR%\\index.html\"";
    #[cfg(not(windows))]
    const WRITE_OK: &str = "printf ok > \"$SITE_OUTPUT_DIR/index.html\"";

    async fn release_count(root: &Path) -> usize {
        let mut reader = tokio::fs::read_dir(root.join("releases")).await.unwrap();
        let mut count = 0;
        while reader.next_entry().await.unwrap().is_some() {
            count += 1;
        }
        count
    }

    #[tokio::test]
    async fn successful_build_publishes_version_and_updates_status() {
        let dir = tempdir().unwrap();
        let service = BuildService::new(test_config(dir.path(), WRITE_OK, 0, 5000, 3));
        let result = service.request("save").await.unwrap();
        assert!(result.ok);
        let version = result.version.clone().unwrap();
        assert!(version.starts_with("build-"));
        assert_eq!(
            std::fs::read_to_string(dir.path().join("current").join("index.html"))
                .unwrap()
                .trim(),
            "ok"
        );
        let status = service.status().await;
        assert_eq!(status.state, "idle");
        assert_eq!(status.version.as_deref(), Some(version.as_str()));
        assert!(status.last_success_at.is_some());
        assert!(status.last_error.is_none());
        assert!(status.logs.iter().any(|line| line.contains("build start")));
    }

    #[tokio::test]
    async fn failed_build_keeps_previous_release_and_cleans_failed_output() {
        // 与线上语义一致：单个常驻服务实例内，失败的构建不得切换或丢失上一版本。
        let dir = tempdir().unwrap();
        let script = dir.path().join("build.cmd");
        std::fs::write(&script, "@echo ok> \"%SITE_OUTPUT_DIR%\\index.html\"\r\n").unwrap();
        let service = BuildService::new(test_config(
            dir.path(),
            &format!("\"{}\"", script.display()),
            0,
            5000,
            3,
        ));
        let first = service.request("first").await.unwrap();
        assert!(first.ok);
        let current_before = std::fs::read_link(dir.path().join("current")).unwrap();
        std::fs::write(
            &script,
            "@echo broken> \"%SITE_OUTPUT_DIR%\\index.html\"\r\n@exit /b 1\r\n",
        )
        .unwrap();
        let failed = service.request("second").await.unwrap();
        assert!(!failed.ok);
        assert!(failed.error.unwrap().contains("前台构建失败"));
        let status = service.status().await;
        assert_eq!(status.state, "idle");
        assert_eq!(status.version, first.version);
        assert_eq!(
            std::fs::read_link(dir.path().join("current")).unwrap(),
            current_before
        );
        assert_eq!(release_count(dir.path()).await, 1);
    }

    #[tokio::test]
    async fn debounce_coalesces_burst_into_one_build() {
        let dir = tempdir().unwrap();
        let service = Arc::new(BuildService::new(test_config(
            dir.path(),
            WRITE_OK,
            80,
            5000,
            3,
        )));
        let first = {
            let service = service.clone();
            tokio::spawn(async move { service.request("one").await.unwrap() })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;
        let status = service.status().await;
        assert_eq!(status.state, "queued");
        assert!(status.queued);
        let second = {
            let service = service.clone();
            tokio::spawn(async move { service.request("two").await.unwrap() })
        };
        let (first, second) = (first.await.unwrap(), second.await.unwrap());
        assert!(first.ok && second.ok);
        assert_eq!(first.version, second.version);
        assert_eq!(release_count(dir.path()).await, 1);
    }

    #[cfg(windows)]
    const SLOW_OK: &str = "ping -n 2 127.0.0.1 >nul & echo ok> \"%SITE_OUTPUT_DIR%\\index.html\"";
    #[cfg(not(windows))]
    const SLOW_OK: &str = "sleep 0.3; printf ok > \"$SITE_OUTPUT_DIR/index.html\"";

    #[tokio::test]
    async fn request_during_build_triggers_one_follow_up() {
        let dir = tempdir().unwrap();
        let service = Arc::new(BuildService::new(test_config(
            dir.path(),
            SLOW_OK,
            0,
            5000,
            3,
        )));
        let first = {
            let service = service.clone();
            tokio::spawn(async move { service.request("one").await.unwrap() })
        };
        tokio::time::sleep(Duration::from_millis(50)).await;
        let second = {
            let service = service.clone();
            tokio::spawn(async move { service.request("two").await.unwrap() })
        };
        let (first, second) = (first.await.unwrap(), second.await.unwrap());
        assert!(first.ok && second.ok);
        assert_ne!(first.version, second.version);
        assert_eq!(release_count(dir.path()).await, 2);
    }

    #[cfg(windows)]
    const SLOW_FAIL: &str = "ping -n 6 127.0.0.1 >nul";
    #[cfg(not(windows))]
    const SLOW_FAIL: &str = "sleep 5";

    #[tokio::test]
    async fn timeout_kills_command_and_reports_error() {
        let dir = tempdir().unwrap();
        let service = BuildService::new(test_config(dir.path(), SLOW_FAIL, 0, 200, 3));
        let result = service.request("timeout").await.unwrap();
        assert!(!result.ok);
        assert!(result.error.unwrap().contains("超时"));
        assert_eq!(release_count(dir.path()).await, 0);
    }

    #[tokio::test]
    async fn prune_keeps_most_recent_releases_and_active_one() {
        let dir = tempdir().unwrap();
        let service = BuildService::new(test_config(dir.path(), WRITE_OK, 0, 5000, 2));
        for reason in ["1", "2", "3"] {
            assert!(service.request(reason).await.unwrap().ok);
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(release_count(dir.path()).await, 2);
        assert!(dir.path().join("current").join("index.html").exists());
    }
}
