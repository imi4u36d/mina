//! Long-lived `pi --mode rpc` subprocess management.
//!
//! The frontend talks to pi through JSONL on stdin/stdout. Every tab owns an
//! independent process, keyed by a caller-supplied tab id. Commands are written
//! by [`pi_request`] and correlated by id; session events are forwarded to the
//! webview as `pi-event` Tauri events tagged with their tab id.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::oneshot;

/// Session-specific env vars inherited from an enclosing pi/agent process.
/// They must not leak into mina's own pi process or it will attach to the
/// caller's session instead of creating its own.
const PI_ENV_PREFIXES: &[&str] = &[
    "PI_SESSION",
    "PI_TOOL_CALL",
    "PI_TOUCH",
    "PI_TERMINAL_OWNER",
    "ORCA_PI_",
];

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PiStartOptions {
    /// Working directory for the agent. Empty means the user's home directory.
    pub cwd: Option<String>,
    /// Session file to resume. Empty/absent starts a fresh pi session.
    pub session_file: Option<String>,
    /// Pass `--approve` so project-local resources are trusted for this run.
    #[serde(default)]
    pub approve_project: bool,
    /// Optional `--tools` allowlist. Used by plan/read-only modes.
    #[serde(default)]
    pub tools: Option<String>,
    /// Per-session permission mode consumed by the bundled `mina-guard`
    /// extension. Never shared between tabs.
    #[serde(default)]
    pub mode: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiBundleInfo {
    pub available: bool,
    pub version: Option<String>,
    pub path: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiStatus {
    pub running: bool,
    pub pid: Option<u32>,
    pub stderr_tail: String,
}

/// Managed Tauri state holding one pi process per frontend tab.
#[derive(Default)]
pub struct PiState {
    sessions: Mutex<HashMap<String, Arc<PiSession>>>,
    counter: AtomicU64,
    start_lock: tokio::sync::Mutex<()>,
}

impl PiState {
    fn next_id(&self) -> String {
        format!("mina-{}", self.counter.fetch_add(1, Ordering::Relaxed) + 1)
    }

    /// The map lock is never held across I/O, so poisoning can only come from a
    /// panic inside this module's short critical sections; recover the data.
    fn sessions(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<PiSession>>> {
        self.sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn session(&self, tab_id: &str) -> Option<Arc<PiSession>> {
        self.sessions().get(tab_id).cloned()
    }

    fn insert(&self, tab_id: String, session: Arc<PiSession>) {
        self.sessions().insert(tab_id, session);
    }

    /// Remove and return the session registered for `tab_id`.
    fn take(&self, tab_id: &str) -> Option<Arc<PiSession>> {
        self.sessions().remove(tab_id)
    }

    /// Close stdin of one tab's process, then kill it if it does not exit promptly.
    pub fn stop(&self, tab_id: &str) {
        if let Some(session) = self.take(tab_id) {
            session.stop();
        }
    }

    /// Stop every tab's process. The shutdowns run in parallel so one slow
    /// process cannot delay the others (and the closing window).
    pub fn stop_all(&self) {
        let sessions: Vec<Arc<PiSession>> = self
            .sessions()
            .drain()
            .map(|(_, session)| session)
            .collect();
        std::thread::scope(|scope| {
            for session in sessions {
                scope.spawn(move || session.stop());
            }
        });
    }
}

/// Normalize a caller-supplied tab id. Empty ids cannot address a session, so
/// they are rejected rather than silently sharing an entry.
fn tab_key(tab_id: &str) -> Result<String, String> {
    let tab_id = tab_id.trim();
    if tab_id.is_empty() {
        return Err("tabId 不能为空".to_string());
    }
    Ok(tab_id.to_string())
}

struct PiSession {
    tab_id: String,
    child: Mutex<Child>,
    stdin: Mutex<Option<ChildStdin>>,
    pending: Mutex<HashMap<String, oneshot::Sender<Value>>>,
    stderr_tail: Mutex<VecDeque<String>>,
    exited: AtomicBool,
    stopped: AtomicBool,
}

impl PiSession {
    fn write(&self, record: &Value) -> Result<(), String> {
        let mut guard = self
            .stdin
            .lock()
            .map_err(|_| "pi stdin lock poisoned".to_string())?;
        let stdin = guard.as_mut().ok_or_else(|| "pi 进程已关闭".to_string())?;
        serde_json::to_writer(&mut *stdin, record).map_err(|e| format!("写入 pi 失败: {e}"))?;
        stdin
            .write_all(b"\n")
            .and_then(|_| stdin.flush())
            .map_err(|e| format!("写入 pi 失败: {e}"))
    }

    fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.exited.store(true, Ordering::SeqCst);
        // Closing stdin asks pi to shut down in an orderly way.
        if let Ok(mut guard) = self.stdin.lock() {
            let _ = guard.take();
        }
        self.pending.lock().map(|mut pending| pending.clear()).ok();

        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let exited = self
                .child
                .lock()
                .ok()
                .and_then(|mut child| child.try_wait().ok().flatten())
                .is_some();
            if exited {
                break;
            }
            if Instant::now() >= deadline {
                if let Ok(mut child) = self.child.lock() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                break;
            }
            std::thread::sleep(Duration::from_millis(60));
        }
    }
}

fn expand_tilde(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(raw)
}

#[cfg(not(windows))]
fn login_shell_command() -> Command {
    let shell = std::env::var("SHELL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "/bin/zsh".to_string());
    let mut cmd = Command::new(shell);
    // Login shell so the user's PATH and API key env vars are available to a GUI app.
    // `$0` is the bundled executable and `$@` the remaining arguments, both preserved
    // verbatim without string concatenation.
    cmd.arg("-lc").arg(
        r#"export NO_PROXY="${NO_PROXY:+$NO_PROXY,}127.0.0.1,localhost,::1"; export no_proxy="${no_proxy:+$no_proxy,}127.0.0.1,localhost,::1"; exec "$0" "$@""#,
    );
    cmd
}

/// Resolve the bundled Pi executable from Tauri resources (or dev resources dir).
/// Never falls back to a user-installed `pi` on `$PATH`.
fn resolve_bundled_pi(app: &AppHandle) -> Result<PathBuf, String> {
    let exe = if cfg!(windows) { "pi.exe" } else { "pi" };
    let mut candidates: Vec<PathBuf> = Vec::new();

    if let Ok(resource_dir) = app.path().resource_dir() {
        candidates.push(resource_dir.join("pi").join(exe));
        candidates.push(resource_dir.join("resources").join("pi").join(exe));
    }

    if let Ok(current_exe) = std::env::current_exe()
        && let Some(exe_dir) = current_exe.parent()
    {
        candidates.push(exe_dir.join("../Resources/pi").join(exe));
        candidates.push(exe_dir.join("pi").join(exe));
    }

    #[cfg(debug_assertions)]
    {
        candidates.push(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("resources")
                .join("pi")
                .join(exe),
        );
    }

    for candidate in candidates {
        if candidate.is_file() {
            return Ok(candidate);
        }
    }

    Err("未找到内置 Pi Agent，请先运行 npm run fetch:pi 下载引擎。".to_string())
}

/// Resolve the bundled Mina guard extension. Missing in a stripped build is
/// non-fatal: pi still runs, but per-tool approvals are unavailable.
fn resolve_bundled_guard(app: &AppHandle) -> Option<PathBuf> {
    let file = "mina-guard.ts";
    let mut candidates: Vec<PathBuf> = Vec::new();

    if let Ok(resource_dir) = app.path().resource_dir() {
        candidates.push(resource_dir.join("extensions").join(file));
        candidates.push(resource_dir.join("resources").join("extensions").join(file));
    }

    if let Ok(current_exe) = std::env::current_exe()
        && let Some(exe_dir) = current_exe.parent()
    {
        candidates.push(exe_dir.join("../Resources/extensions").join(file));
        candidates.push(exe_dir.join("extensions").join(file));
    }

    #[cfg(debug_assertions)]
    {
        candidates.push(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("resources")
                .join("extensions")
                .join(file),
        );
    }

    candidates.into_iter().find(|candidate| candidate.is_file())
}

fn read_bundled_version(bin: &std::path::Path) -> Option<String> {
    let meta_path = bin.parent()?.join(".mina-pi-meta.json");
    let raw = std::fs::read_to_string(meta_path).ok()?;
    let value: Value = serde_json::from_str(&raw).ok()?;
    value
        .get("version")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

fn spawn_pi(app: &AppHandle, tab_id: &str, opts: PiStartOptions) -> Result<Arc<PiSession>, String> {
    let bin = resolve_bundled_pi(app)?;

    let mut args: Vec<String> = vec!["--mode".to_string(), "rpc".to_string()];
    args.push("--no-mcp".to_string());
    if let Some(file) = opts
        .session_file
        .as_deref()
        .map(str::trim)
        .filter(|f| !f.is_empty())
    {
        args.push("--session".to_string());
        args.push(expand_tilde(file).to_string_lossy().into_owned());
    }
    if opts.approve_project {
        args.push("--approve".to_string());
    }
    if let Some(tools) = opts
        .tools
        .as_deref()
        .map(str::trim)
        .filter(|tools| !tools.is_empty())
    {
        args.push("--tools".to_string());
        args.push(tools.to_string());
    }
    if let Some(guard) = resolve_bundled_guard(app) {
        args.push("--extension".to_string());
        args.push(guard.to_string_lossy().into_owned());
    }

    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = login_shell_command();
        c.arg(&bin).args(&args);
        c
    };

    #[cfg(windows)]
    let mut cmd = {
        let mut c = Command::new(&bin);
        c.args(&args);
        c
    };

    let requested_cwd = opts
        .cwd
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(expand_tilde);
    if let Some(dir) = requested_cwd {
        if !dir.is_dir() {
            return Err(format!("工作目录不存在: {}", dir.display()));
        }
        cmd.current_dir(dir);
    } else {
        return Err("请先选择工作目录".to_string());
    }

    // Drop inherited agent-session environment.
    let inherited: Vec<String> = std::env::vars_os()
        .filter_map(|(key, _)| key.into_string().ok())
        .filter(|key| PI_ENV_PREFIXES.iter().any(|prefix| key.starts_with(prefix)))
        .collect();
    for key in inherited {
        cmd.env_remove(key);
    }

    // The guard extension reads the same policy/audit files as the host UI.
    let _ = crate::policy::ensure_policy(app);
    if let Ok(path) = crate::policy::policy_path(app) {
        cmd.env("MINA_POLICY_PATH", path);
    }
    if let Ok(path) = crate::policy::audit_path(app) {
        cmd.env("MINA_AUDIT_PATH", path);
    }
    cmd.env("MINA_TAB_ID", tab_id);
    let mode = match opts.mode.as_deref().map(str::trim) {
        Some("read-only") => "read-only",
        Some("auto") => "auto",
        Some("full") => "full",
        _ => "standard",
    };
    cmd.env("MINA_POLICY_MODE", mode);

    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("无法启动内置 Pi（{}）: {e}", bin.display()))?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| "无法获取 pi stdin".to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "无法获取 pi stdout".to_string())?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "无法获取 pi stderr".to_string())?;

    let session = Arc::new(PiSession {
        tab_id: tab_id.to_string(),
        child: Mutex::new(child),
        stdin: Mutex::new(Some(stdin)),
        pending: Mutex::new(HashMap::new()),
        stderr_tail: Mutex::new(VecDeque::new()),
        exited: AtomicBool::new(false),
        stopped: AtomicBool::new(false),
    });

    let stdout_session = session.clone();
    let stdout_app = app.clone();
    std::thread::spawn(move || read_stdout(stdout_app, stdout_session, stdout));

    let stderr_session = session.clone();
    let stderr_app = app.clone();
    std::thread::spawn(move || read_stderr(stderr_app, stderr_session, stderr));

    Ok(session)
}

fn read_stdout(app: AppHandle, session: Arc<PiSession>, stdout: std::process::ChildStdout) {
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            continue;
        }
        let record: Value = match serde_json::from_str(trimmed) {
            Ok(value) => value,
            Err(_) => {
                // Extensions occasionally print human-readable status lines to
                // stdout. They are not protocol records; keep them out of the
                // UI but retain the text for diagnostics.
                if let Ok(mut tail) = session.stderr_tail.lock() {
                    if tail.len() >= 80 {
                        tail.pop_front();
                    }
                    tail.push_back(format!(
                        "[stdout] {}",
                        trimmed.chars().take(4000).collect::<String>()
                    ));
                }
                continue;
            }
        };

        if record.get("type").and_then(Value::as_str) == Some("response")
            && let Some(id) = record.get("id").and_then(Value::as_str)
        {
            let sender = session
                .pending
                .lock()
                .ok()
                .and_then(|mut pending| pending.remove(id));
            if let Some(sender) = sender {
                let _ = sender.send(record);
                continue;
            }
        }

        let _ = app.emit(
            "pi-event",
            json!({ "tabId": session.tab_id.as_str(), "record": record }),
        );
    }

    session.exited.store(true, Ordering::SeqCst);
    session
        .pending
        .lock()
        .map(|mut pending| pending.clear())
        .ok();

    // Give the OS a moment to reap the child so the exit code is available.
    let mut code = None;
    for _ in 0..10 {
        if let Ok(mut child) = session.child.lock() {
            match child.try_wait() {
                Ok(Some(status)) => {
                    code = status.code();
                    break;
                }
                Ok(None) => {}
                Err(_) => break,
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    let stderr_tail = session
        .stderr_tail
        .lock()
        .map(|tail| tail.iter().cloned().collect::<Vec<_>>().join("\n"))
        .unwrap_or_default();
    let pid = session.child.lock().ok().map(|child| child.id());
    let _ = app.emit(
        "pi-exit",
        json!({
            "tabId": session.tab_id.as_str(),
            "code": code,
            "stderr": stderr_tail,
            "pid": pid,
            "stopped": session.stopped.load(Ordering::SeqCst),
        }),
    );
}

fn read_stderr(_app: AppHandle, session: Arc<PiSession>, stderr: std::process::ChildStderr) {
    let mut reader = BufReader::new(stderr);
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        let text: String = line.trim_end().chars().take(4000).collect();
        if text.is_empty() {
            continue;
        }
        if let Ok(mut tail) = session.stderr_tail.lock() {
            if tail.len() >= 80 {
                tail.pop_front();
            }
            tail.push_back(text);
        }
    }
}

async fn request(
    session: &PiSession,
    id: &str,
    command: Value,
    timeout: Duration,
) -> Result<Value, String> {
    if session.exited.load(Ordering::SeqCst) {
        return Err("pi 进程已退出".to_string());
    }
    let (tx, rx) = oneshot::channel();
    session
        .pending
        .lock()
        .map_err(|_| "pi pending lock poisoned".to_string())?
        .insert(id.to_string(), tx);

    let mut command = command;
    if let Some(object) = command.as_object_mut() {
        object.insert("id".to_string(), json!(id));
    }
    if let Err(error) = session.write(&command) {
        if let Ok(mut pending) = session.pending.lock() {
            pending.remove(id);
        }
        return Err(error);
    }

    match tokio::time::timeout(timeout, rx).await {
        Ok(Ok(record)) => Ok(record),
        Ok(Err(_)) => Err("pi 进程已退出".to_string()),
        Err(_) => {
            if let Ok(mut pending) = session.pending.lock() {
                pending.remove(id);
            }
            Err(format!("pi 请求超时（{} 秒）", timeout.as_secs()))
        }
    }
}

fn response_data(record: Value) -> Result<Value, String> {
    if record.get("success").and_then(Value::as_bool) == Some(true) {
        Ok(record.get("data").cloned().unwrap_or(Value::Null))
    } else {
        Err(record
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("pi 命令执行失败")
            .to_string())
    }
}

/// Report availability and version of the bundled Pi binary.
#[tauri::command]
pub fn pi_info(app: AppHandle) -> PiBundleInfo {
    match resolve_bundled_pi(&app) {
        Ok(path) => {
            let version = read_bundled_version(&path);
            PiBundleInfo {
                available: true,
                version,
                path: Some(path.to_string_lossy().into_owned()),
            }
        }
        Err(_) => PiBundleInfo {
            available: false,
            version: None,
            path: None,
        },
    }
}

/// Start (or reuse) the pi RPC process for `tab_id` and return `get_state` data.
#[tauri::command]
pub async fn pi_start(
    app: AppHandle,
    state: State<'_, PiState>,
    tab_id: String,
    opts: PiStartOptions,
) -> Result<Value, String> {
    let tab_id = tab_key(&tab_id)?;
    // Serializing starts across tabs is acceptable: a start is short relative
    // to a session's lifetime and keeps spawn ordering deterministic.
    let _guard = state.start_lock.lock().await;

    if let Some(existing) = state.session(&tab_id) {
        if !existing.exited.load(Ordering::SeqCst) {
            let id = state.next_id();
            let record = request(
                &existing,
                &id,
                json!({ "type": "get_state" }),
                Duration::from_secs(20),
            )
            .await?;
            return response_data(record);
        }
        // The tab's previous process is gone; replace it.
        state.take(&tab_id);
        existing.stop();
    }

    let session = spawn_pi(&app, &tab_id, opts)?;
    state.insert(tab_id.clone(), session.clone());

    let id = state.next_id();
    let result = request(
        &session,
        &id,
        json!({ "type": "get_state" }),
        Duration::from_secs(60),
    )
    .await;

    match result {
        Ok(record) => response_data(record),
        Err(error) => {
            let stderr = session
                .stderr_tail
                .lock()
                .map(|tail| tail.iter().cloned().collect::<Vec<_>>().join("\n"))
                .unwrap_or_default();
            state.take(&tab_id);
            session.stop();
            if stderr.trim().is_empty() {
                Err(error)
            } else {
                Err(format!("{error}\n{stderr}"))
            }
        }
    }
}

/// Send a command for `tab_id` and wait for its correlated response record.
#[tauri::command]
pub async fn pi_request(
    state: State<'_, PiState>,
    tab_id: String,
    command: Value,
) -> Result<Value, String> {
    let tab_id = tab_key(&tab_id)?;
    let session = state
        .session(&tab_id)
        .ok_or_else(|| "Pi 未启动".to_string())?;
    let id = state.next_id();
    request(&session, &id, command, Duration::from_secs(180)).await
}

/// Fire-and-forget write, used for `extension_ui_response`.
#[tauri::command]
pub fn pi_write(state: State<'_, PiState>, tab_id: String, command: Value) -> Result<(), String> {
    let tab_id = tab_key(&tab_id)?;
    let session = state
        .session(&tab_id)
        .ok_or_else(|| "Pi 未启动".to_string())?;
    session.write(&command)
}

/// Report the process state for `tab_id`; unknown tabs are simply not running.
#[tauri::command]
pub fn pi_status(state: State<'_, PiState>, tab_id: String) -> PiStatus {
    let session = state.session(tab_id.trim());
    let Some(session) = session else {
        return PiStatus {
            running: false,
            pid: None,
            stderr_tail: String::new(),
        };
    };
    let running = !session.exited.load(Ordering::SeqCst);
    let pid = session
        .child
        .lock()
        .ok()
        .map(|child| child.id())
        .filter(|_| running);
    let stderr_tail = session
        .stderr_tail
        .lock()
        .map(|tail| tail.iter().cloned().collect::<Vec<_>>().join("\n"))
        .unwrap_or_default();
    PiStatus {
        running,
        pid,
        stderr_tail,
    }
}

#[tauri::command]
pub fn pi_stop(state: State<'_, PiState>, tab_id: String) {
    state.stop(tab_id.trim());
}

/// Stop every tab's process. The window close handler uses this directly.
#[tauri::command]
pub fn pi_stop_all(state: State<'_, PiState>) {
    state.stop_all();
}
