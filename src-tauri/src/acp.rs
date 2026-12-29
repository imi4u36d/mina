// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

//! ACP client for running `omp acp` as a per-conversation coding agent.
//!
//! MINA speaks newline-delimited JSON-RPC 2.0 over the child's stdio. Each
//! conversation owns at most one long-lived omp session so the agent keeps its
//! context across turns; the frontend only sees the existing `chat://*` event
//! channel plus `acp://permission` for tool approvals.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::auto_approval::AutoApprovalLayout;
use crate::chat::{
    attachment_block, normalize_permission_mode, omp_approval_mode, ChatMessage, SendReceipt,
    ToolCall, ToolResult, UserAttachment,
};
use crate::logs::now_seconds;

/// Bound on session handshake: a broken binary must fail the command instead
/// of leaving the settings/chat UI waiting forever.
const SESSION_INIT_TIMEOUT: Duration = Duration::from_secs(60);

/// Bound on switching a live omp session's config option (model).
const CONFIG_SWITCH_TIMEOUT: Duration = Duration::from_secs(15);

#[cfg(not(test))]
const AUTO_APPROVAL_READY_TIMEOUT: Duration = Duration::from_secs(5);
#[cfg(test)]
const AUTO_APPROVAL_READY_TIMEOUT: Duration = Duration::from_millis(500);

/// Event/command host injected into the manager. Tests use an in-memory
/// collector so none of the protocol logic needs a Tauri app handle.
pub trait AcpEmitter: Send + Sync + 'static {
    fn emit(&self, event: &str, payload: Value);
    fn log(&self, _level: &str, _text: &str) {}
    fn append_turn(&self, _thread_id: &str, _user: &ChatMessage, _assistant: &ChatMessage) {}
    fn persist_message(&self, _thread_id: &str, _message: &ChatMessage) {}
}

impl AcpEmitter for crate::state::AppState {
    fn emit(&self, event: &str, payload: Value) {
        crate::state::AppState::emit(self, event, payload);
    }

    fn log(&self, level: &str, text: &str) {
        self.log_line("omp", level, text);
    }

    fn append_turn(&self, thread_id: &str, user: &ChatMessage, assistant: &ChatMessage) {
        self.chat.append(thread_id, user.clone());
        self.chat.append(thread_id, assistant.clone());
    }

    fn persist_message(&self, thread_id: &str, message: &ChatMessage) {
        self.chat.replace(thread_id, message.clone());
    }
}

/// One model offered by omp's ACP `configOptions` (id `model`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpModelOption {
    pub value: String,
    pub name: String,
    pub description: Option<String>,
}

/// omp's available chat models. `current` is the model omp's own config
/// selects by default; a thread without an override uses it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpModelCatalog {
    pub current: Option<String>,
    pub options: Vec<AcpModelOption>,
}

#[derive(Clone, Debug)]
struct AcpProviderRule {
    aliases: HashSet<String>,
    models: HashSet<String>,
}

/// MINA provider state applied to omp's ACP model catalog. An empty provider
/// registry preserves standalone omp behavior; once MINA has providers, only
/// models reachable through an enabled MINA provider are allowed.
#[derive(Clone, Debug, Default)]
pub struct AcpModelPolicy {
    configured: bool,
    rules: Vec<AcpProviderRule>,
}

impl AcpModelPolicy {
    pub fn from_providers(providers: &[crate::providers::ProviderView]) -> Self {
        let rules = providers
            .iter()
            .filter(|provider| provider.enabled)
            .map(|provider| {
                let mut aliases = HashSet::new();
                for value in [
                    provider.name.as_str(),
                    provider.template.as_str(),
                    provider.id.as_str(),
                ] {
                    aliases.extend(provider_aliases(value));
                }
                let models = provider
                    .models
                    .iter()
                    .filter(|model| model.has_capability("chat"))
                    .map(|model| model.id.clone())
                    .collect();
                AcpProviderRule { aliases, models }
            })
            .collect();
        Self {
            configured: !providers.is_empty(),
            rules,
        }
    }

    fn allows(&self, selector: &str) -> bool {
        if !self.configured {
            return true;
        }
        let Some((provider, model)) = selector.split_once('/') else {
            return self.rules.iter().any(|rule| rule.models.contains(selector));
        };
        let provider = normalize_acp_alias(provider);
        self.rules.iter().any(|rule| {
            (rule.aliases.contains(&provider) && rule.models.contains(model))
                || model.split_once('/').is_some_and(|(route, model_id)| {
                    rule.aliases.contains(&normalize_acp_alias(route))
                        && rule.models.contains(model_id)
                })
        })
    }
}

fn normalize_acp_alias(value: &str) -> String {
    let mut normalized = String::new();
    let mut pending_separator = false;
    for character in value.trim().chars() {
        if character.is_alphanumeric() {
            if pending_separator && !normalized.is_empty() {
                normalized.push('-');
            }
            normalized.extend(character.to_lowercase());
            pending_separator = false;
        } else {
            pending_separator = true;
        }
    }
    normalized
}

fn provider_aliases(value: &str) -> Vec<String> {
    let normalized = normalize_acp_alias(value);
    let mut aliases = vec![normalized.clone()];
    for prefix in ["本机-", "本地-", "local-", "localhost-"] {
        if let Some(alias) = normalized.strip_prefix(prefix) {
            aliases.push(alias.to_string());
        }
    }
    for suffix in ["-local", "-localhost"] {
        if let Some(alias) = normalized.strip_suffix(suffix) {
            aliases.push(alias.to_string());
        }
    }
    aliases
        .into_iter()
        .filter(|alias| !alias.is_empty())
        .collect()
}

fn filter_acp_model_catalog(catalog: &AcpModelCatalog, policy: &AcpModelPolicy) -> AcpModelCatalog {
    if !policy.configured {
        return catalog.clone();
    }
    let options: Vec<_> = catalog
        .options
        .iter()
        .filter(|option| policy.allows(&option.value))
        .cloned()
        .collect();
    let current = match catalog.current.as_deref() {
        Some(current) if options.iter().any(|option| option.value == current) => {
            Some(current.to_string())
        }
        _ => options.first().map(|option| option.value.clone()),
    };
    AcpModelCatalog { current, options }
}

fn acp_model_allowed(
    catalog: Option<&AcpModelCatalog>,
    policy: &AcpModelPolicy,
    model: &str,
) -> bool {
    if !policy.configured {
        return true;
    }
    match catalog {
        Some(catalog) => catalog.options.iter().any(|option| option.value == model),
        None => policy.allows(model),
    }
}

/// A per-manager temporary overlay. OMP accepts JSON-quoted YAML scalars, so
/// model IDs are escaped without interpolating them into YAML syntax.
struct AcpModelOverlay {
    path: PathBuf,
    models: Vec<String>,
}

impl AcpModelOverlay {
    fn new() -> Self {
        Self {
            path: std::env::temp_dir().join(format!(
                "mina-acp-enabled-models-{}.yml",
                uuid::Uuid::new_v4()
            )),
            models: Vec::new(),
        }
    }

    fn write(&mut self, catalog: &AcpModelCatalog) -> Result<(), String> {
        let models: Vec<String> = catalog
            .options
            .iter()
            .map(|option| option.value.clone())
            .collect();
        if self.models == models && self.path.exists() {
            return Ok(());
        }
        let mut content = String::from("enabledModels:\n");
        for model in &models {
            let encoded = serde_json::to_string(model).map_err(|error| error.to_string())?;
            content.push_str("  - ");
            content.push_str(&encoded);
            content.push('\n');
        }
        // 先写完整临时文件再 rename，避免 provider 连续切换时 omp 读到半截 YAML。
        let temporary = self
            .path
            .with_extension(format!("tmp-{}", uuid::Uuid::new_v4()));
        let write_result = (|| -> Result<(), String> {
            std::fs::write(&temporary, content)
                .map_err(|error| format!("无法写入 omp 模型白名单：{error}"))?;
            std::fs::rename(&temporary, &self.path)
                .map_err(|error| format!("无法替换 omp 模型白名单：{error}"))?;
            Ok(())
        })();
        if write_result.is_err() {
            let _ = std::fs::remove_file(&temporary);
        }
        write_result?;
        self.models = models;
        Ok(())
    }
}

impl Drop for AcpModelOverlay {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Everything the manager needs to start one prompt turn.
pub struct PromptRequest {
    pub thread_id: String,
    pub workspace_id: Option<String>,
    pub persona_id: Option<String>,
    pub title: Option<String>,
    /// Thread-scoped omp model override (ACP config option `model`).
    pub model: Option<String>,
    pub text: String,
    /// 本轮附件：图片路径，编成 ACP image 内容块随文本块一起发送。
    pub images: Vec<String>,
    /// 本轮附件：文本/代码文件，正文作为额外文本块随 prompt 发送。
    pub files: Vec<UserAttachment>,
    pub cwd: PathBuf,
    pub home: PathBuf,
}

/// One pure translation step from an ACP `session/update` payload to what the
/// existing chat event channel understands. Kept free of app handles so the
/// mapping is covered by plain unit tests.
#[derive(Debug, PartialEq)]
enum ChatOut {
    Delta {
        content: String,
        reasoning: String,
    },
    Tool {
        call_id: String,
        name: String,
        arguments: String,
        status: String,
        result: Option<String>,
    },
    Done {
        stop_reason: String,
        usage: Option<Value>,
    },
    Ignore,
}

/// Translation of one `params.update` object from `session/update`.
fn translate_update(update: &Value) -> Vec<ChatOut> {
    let kind = update
        .get("sessionUpdate")
        .and_then(Value::as_str)
        .unwrap_or("");
    match kind {
        "agent_message_chunk" => {
            let content = update
                .get("content")
                .and_then(content_text)
                .unwrap_or_default();
            vec![ChatOut::Delta {
                content,
                reasoning: String::new(),
            }]
        }
        "agent_thought_chunk" => {
            let reasoning = update
                .get("content")
                .and_then(content_text)
                .unwrap_or_default();
            vec![ChatOut::Delta {
                content: String::new(),
                reasoning,
            }]
        }
        "tool_call" => {
            let title = update
                .get("title")
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty());
            let kind = update
                .get("kind")
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty());
            let name = title.or(kind).unwrap_or("tool").to_string();
            let call_id = update
                .get("toolCallId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            vec![ChatOut::Tool {
                call_id,
                name,
                arguments: String::new(),
                status: "running".into(),
                result: None,
            }]
        }
        "tool_call_update" => {
            let call_id = update
                .get("toolCallId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let result = update.get("content").and_then(content_text);
            let status = map_tool_status(update.get("status").and_then(Value::as_str));
            vec![ChatOut::Tool {
                call_id,
                name: String::new(),
                arguments: String::new(),
                status: status.into(),
                result,
            }]
        }
        // usage_update / available_commands_update / session_info_update / plan
        // and unknown future kinds do not change the chat transcript in v1.
        _ => vec![ChatOut::Ignore],
    }
}

fn map_tool_status(status: Option<&str>) -> &'static str {
    match status {
        Some("in_progress" | "pending" | "running") => "running",
        _ => "done",
    }
}

/// Extracts human-readable text from ACP content: a bare string, a `{text}`
/// chunk, or an array of content blocks (tool result content nests the block
/// under `content`).
fn content_text(content: &Value) -> Option<String> {
    match content {
        Value::String(text) => Some(text.clone()),
        Value::Array(items) => {
            let mut joined = String::new();
            let mut found = false;
            for item in items {
                if let Some(text) = content_text(item) {
                    joined.push_str(&text);
                    found = true;
                }
            }
            found.then_some(joined)
        }
        Value::Object(map) => {
            if let Some(text) = map.get("text").and_then(Value::as_str) {
                return Some(text.to_string());
            }
            map.get("content").and_then(content_text)
        }
        _ => None,
    }
}

struct ActiveTurn {
    turn_id: String,
    assistant: ChatMessage,
    content: String,
    reasoning: String,
    tool_calls: Vec<ToolCall>,
    tool_results: Vec<ToolResult>,
    started_at: f64,
    first_token_at: Option<f64>,
    last_checkpoint: Option<std::time::Instant>,
}

impl ActiveTurn {
    fn new(assistant: ChatMessage) -> Self {
        Self {
            turn_id: assistant.id.clone(),
            assistant,
            content: String::new(),
            reasoning: String::new(),
            tool_calls: Vec::new(),
            tool_results: Vec::new(),
            started_at: now_seconds(),
            first_token_at: None,
            last_checkpoint: None,
        }
    }

    fn elapsed(&self) -> f64 {
        (now_seconds() - self.started_at).max(0.0)
    }

    fn finished_base(&self) -> ChatMessage {
        let mut message = self.assistant.clone();
        message.content = self.content.clone();
        message.reasoning = if self.reasoning.is_empty() {
            None
        } else {
            Some(self.reasoning.clone())
        };
        message.tool_calls = self.tool_calls.clone();
        message.tool_results = self.tool_results.clone();
        message.streaming = false;
        message.seconds = Some(self.elapsed());
        message
    }

    fn finalize_done(self, stop_reason: &str, usage: Option<&Value>) -> ChatMessage {
        let seconds = self.elapsed();
        let first_token_seconds = self
            .first_token_at
            .map(|at| (at - self.started_at).max(0.0));
        let tokens = parse_usage(usage);
        let mut message = self.finished_base();
        message.prompt_tokens = tokens.prompt_tokens;
        message.completion_tokens = tokens.completion_tokens;
        message.reasoning_tokens = tokens.reasoning_tokens;
        message.cached_tokens = tokens.cached_tokens;
        message.finish_reason = Some(stop_reason.to_string());
        message.interrupted = stop_reason == "cancelled";
        message.first_token_seconds = first_token_seconds;
        message.thinking_seconds = first_token_seconds;
        if let Some(completion) = tokens.completion_tokens {
            let decode = (seconds - first_token_seconds.unwrap_or(0.0)).max(0.05);
            if completion > 0 {
                message.tokens_per_second = Some(completion as f64 / decode);
            }
        }
        message
    }

    fn finalize_error(self, error: &str) -> ChatMessage {
        let mut message = self.finished_base();
        message.interrupted = true;
        message.error = Some(error.to_string());
        message
    }

    /// Whether a mid-turn checkpoint is due (throttled; see
    /// `crate::chat::CHECKPOINT_INTERVAL`).
    fn checkpoint_due(&self) -> bool {
        self.last_checkpoint
            .map(|at| at.elapsed() >= crate::chat::CHECKPOINT_INTERVAL)
            .unwrap_or(true)
    }

    /// In-flight snapshot for storage: keeps `streaming` set so a restart
    /// still marks the turn interrupted. Stamps the throttle window.
    fn checkpoint_message(&mut self) -> ChatMessage {
        let mut message = self.finished_base();
        message.streaming = true;
        self.last_checkpoint = Some(std::time::Instant::now());
        message
    }
}

#[derive(Default)]
struct UsageTokens {
    prompt_tokens: Option<u64>,
    completion_tokens: Option<u64>,
    reasoning_tokens: Option<u64>,
    cached_tokens: Option<u64>,
}

fn parse_usage(usage: Option<&Value>) -> UsageTokens {
    let Some(usage) = usage else {
        return UsageTokens::default();
    };
    let pick = |keys: &[&str]| {
        keys.iter()
            .find_map(|key| usage.get(*key).and_then(Value::as_u64))
    };
    UsageTokens {
        prompt_tokens: pick(&[
            "inputTokens",
            "promptTokens",
            "input_tokens",
            "prompt_tokens",
        ]),
        completion_tokens: pick(&[
            "outputTokens",
            "completionTokens",
            "output_tokens",
            "completion_tokens",
        ]),
        reasoning_tokens: pick(&["reasoningTokens", "reasoning_tokens"]),
        cached_tokens: pick(&[
            "cachedInputTokens",
            "cachedTokens",
            "cached_tokens",
            "cacheReadTokens",
        ]),
    }
}

#[derive(Clone)]
struct ResumableSession {
    session_id: String,
    model: String,
    cwd: PathBuf,
}

/// resume 尝试只在成功建立会话后失效；任何提前返回都会清掉残留，
/// 下一次启动才会回退到 session/new，而不是重复失败同一个 session_id。
struct ResumableSessionGuard {
    sessions: Arc<Mutex<HashMap<String, ResumableSession>>>,
    thread_id: String,
    armed: bool,
}

impl ResumableSessionGuard {
    fn new(sessions: Arc<Mutex<HashMap<String, ResumableSession>>>, thread_id: &str) -> Self {
        Self {
            sessions,
            thread_id: thread_id.to_string(),
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for ResumableSessionGuard {
    fn drop(&mut self) {
        if self.armed {
            self.sessions.lock().remove(&self.thread_id);
        }
    }
}

struct SessionHandle {
    session_id: String,
    model: String,
    permission_mode: String,
    /// 启动该 omp 会话时的工作目录；工作区切换后据此重建会话。
    cwd: PathBuf,
    pid: Option<u32>,
    writer: mpsc::UnboundedSender<Value>,
    reader: JoinHandle<()>,
    next_id: Arc<AtomicU64>,
    pending: Arc<Mutex<HashMap<u64, oneshot::Sender<Value>>>>,
    pending_permissions: Arc<Mutex<HashMap<i64, oneshot::Sender<Option<String>>>>>,
    running: Arc<AtomicBool>,
    cancel: CancellationToken,
    turn: Arc<Mutex<Option<ActiveTurn>>>,
    handle_id: u64,
}

#[derive(Clone)]
struct SessionClient {
    session_id: String,
    model: String,
    permission_mode: String,
    pid: Option<u32>,
    handle_id: u64,
    writer: mpsc::UnboundedSender<Value>,
    next_id: Arc<AtomicU64>,
    pending: Arc<Mutex<HashMap<u64, oneshot::Sender<Value>>>>,
    pending_permissions: Arc<Mutex<HashMap<i64, oneshot::Sender<Option<String>>>>>,
    running: Arc<AtomicBool>,
    cancel: CancellationToken,
    turn: Arc<Mutex<Option<ActiveTurn>>>,
}

impl SessionHandle {
    fn client(&self) -> SessionClient {
        SessionClient {
            session_id: self.session_id.clone(),
            model: self.model.clone(),
            permission_mode: self.permission_mode.clone(),
            pid: self.pid,
            handle_id: self.handle_id,
            writer: self.writer.clone(),
            next_id: self.next_id.clone(),
            pending: self.pending.clone(),
            pending_permissions: self.pending_permissions.clone(),
            running: self.running.clone(),
            cancel: self.cancel.clone(),
            turn: self.turn.clone(),
        }
    }
}

impl SessionClient {
    fn context(
        &self,
        sessions: Arc<Mutex<HashMap<String, SessionHandle>>>,
        thread_id: &str,
        emitter: Arc<dyn AcpEmitter>,
    ) -> TaskContext {
        TaskContext {
            sessions,
            thread_id: thread_id.to_string(),
            handle_id: self.handle_id,
            pid: self.pid,
            writer: self.writer.clone(),
            next_id: self.next_id.clone(),
            pending: self.pending.clone(),
            pending_permissions: self.pending_permissions.clone(),
            running: self.running.clone(),
            cancel: self.cancel.clone(),
            turn: self.turn.clone(),
            emitter,
            auto_approval: Arc::new(AutoApprovalStatus::new()),
        }
    }
}

struct AutoApprovalStatus {
    loaded: AtomicBool,
    notify: tokio::sync::Notify,
}

impl AutoApprovalStatus {
    fn new() -> Self {
        Self {
            loaded: AtomicBool::new(false),
            notify: tokio::sync::Notify::new(),
        }
    }
}

#[derive(Clone)]
struct TaskContext {
    sessions: Arc<Mutex<HashMap<String, SessionHandle>>>,
    thread_id: String,
    handle_id: u64,
    pid: Option<u32>,
    writer: mpsc::UnboundedSender<Value>,
    next_id: Arc<AtomicU64>,
    pending: Arc<Mutex<HashMap<u64, oneshot::Sender<Value>>>>,
    pending_permissions: Arc<Mutex<HashMap<i64, oneshot::Sender<Option<String>>>>>,
    running: Arc<AtomicBool>,
    cancel: CancellationToken,
    turn: Arc<Mutex<Option<ActiveTurn>>>,
    emitter: Arc<dyn AcpEmitter>,
    auto_approval: Arc<AutoApprovalStatus>,
}

/// `send_prompt` 受理的回合及其引导状态。`turn_id` 是终态操作的身份凭据：
/// 只有仍持有线程当前记录的引导/派发任务才能发射终态事件；`busy` 为每回合
/// 独立的 Arc，旧句柄 teardown 与 `fail_session` 的复位永远碰不到新回合。
#[derive(Clone)]
struct TurnRecord {
    turn_id: String,
    busy: Arc<AtomicBool>,
    token: CancellationToken,
    model: Option<String>,
    permission_mode: String,
    text: String,
    images: Vec<String>,
    files: Vec<UserAttachment>,
    cwd: PathBuf,
    home: PathBuf,
    assistant: ChatMessage,
}

/// 受理时模型未知的占位值；`session/new` 未回读模型时也用它兜底，
/// `run_bootstrap` 在 `session/new` 返回后把真实模型回填进回合消息。
const ACCEPTED_MODEL: &str = "omp";

pub struct AcpManager {
    sessions: Arc<Mutex<HashMap<String, SessionHandle>>>,
    next_handle_id: AtomicU64,
    /// Serializes the spawn/initialize handshake so two sends on one fresh
    /// thread cannot start two omp children.
    create_lock: tokio::sync::Mutex<()>,
    /// Hermetic tests point this at a scripted fake; production resolves the
    /// real binary through `omp::detect`.
    binary_override: Option<PathBuf>,
    /// thread_id → 当前受理的回合记录。受理时插入；`stop`/`stop_silent` 摘除；
    /// 忙碌位复位后才允许被新受理替换。引导/派发任务的终态发射与派发前
    /// 检查都按 `turn_id` 校验身份，旧任务不再持有当前记录时静默中止。
    turns: Arc<Mutex<HashMap<String, TurnRecord>>>,
    /// Raw omp catalog cache. Provider policy is applied on every read so a
    /// toggle does not require restarting MINA or losing disabled models.
    model_catalog: Mutex<Option<AcpModelCatalog>>,
    support_dir: PathBuf,
    thread_permission_modes: Arc<Mutex<HashMap<String, String>>>,
    resumable_sessions: Arc<Mutex<HashMap<String, ResumableSession>>>,
    auto_approval_lock: Arc<tokio::sync::Mutex<()>>,
    model_policy: Mutex<AcpModelPolicy>,
    model_overlay: Mutex<AcpModelOverlay>,
}

impl Default for AcpManager {
    fn default() -> Self {
        Self::new()
    }
}

impl AcpManager {
    pub fn new() -> Self {
        Self {
            sessions: Arc::new(Mutex::new(HashMap::new())),
            next_handle_id: AtomicU64::new(1),
            create_lock: tokio::sync::Mutex::new(()),
            binary_override: None,
            turns: Arc::new(Mutex::new(HashMap::new())),
            model_catalog: Mutex::new(None),
            support_dir: crate::paths::Paths::discover().support,
            thread_permission_modes: Arc::new(Mutex::new(HashMap::new())),
            resumable_sessions: Arc::new(Mutex::new(HashMap::new())),
            auto_approval_lock: Arc::new(tokio::sync::Mutex::new(())),
            model_policy: Mutex::new(AcpModelPolicy::default()),
            model_overlay: Mutex::new(AcpModelOverlay::new()),
        }
    }

    #[cfg(test)]
    fn with_binary(binary: PathBuf) -> Self {
        let mut manager = Self::new();
        manager.binary_override = Some(binary);
        manager
    }

    pub fn set_model_policy(&self, policy: AcpModelPolicy) {
        *self.model_policy.lock() = policy;
    }

    fn model_policy(&self) -> AcpModelPolicy {
        self.model_policy.lock().clone()
    }

    fn apply_model_policy(
        &self,
        catalog: &AcpModelCatalog,
        policy: &AcpModelPolicy,
    ) -> Result<AcpModelCatalog, String> {
        let filtered = filter_acp_model_catalog(catalog, policy);
        if policy.configured {
            if filtered.options.is_empty() {
                return Err("没有可用于 code 模式的已启用模型".into());
            }
            self.model_overlay.lock().write(&filtered)?;
        }
        Ok(filtered)
    }

    fn model_overlay_path(&self) -> Option<PathBuf> {
        let overlay = self.model_overlay.lock();
        overlay.path.exists().then(|| overlay.path.clone())
    }

    /// 线程的当前回合记录是否仍是 `turn_id`：引导/派发任务发射终态与派发
    /// 前的身份校验依据。
    fn owns_turn(&self, thread_id: &str, turn_id: &str) -> bool {
        self.turns
            .lock()
            .get(thread_id)
            .map(|record| record.turn_id == turn_id)
            .unwrap_or(false)
    }

    fn session_client(&self, thread_id: &str) -> Option<SessionClient> {
        let sessions = self.sessions.lock();
        sessions.get(thread_id).map(SessionHandle::client)
    }

    /// Returns the live session only when it was started in `cwd`; a workspace
    /// switch changes the directory, so the old child must not be reused.
    fn session_client_at(&self, thread_id: &str, cwd: &Path) -> Option<SessionClient> {
        let sessions = self.sessions.lock();
        let handle = sessions.get(thread_id)?;
        (handle.cwd == cwd).then(|| handle.client())
    }

    /// 当前会话的工作目录（没有会话时返回 `None`），供命令与测试确认
    /// 工作区切换后已经换成新的 omp 子进程。
    pub fn session_cwd(&self, thread_id: &str) -> Option<PathBuf> {
        self.sessions
            .lock()
            .get(thread_id)
            .map(|handle| handle.cwd.clone())
    }

    pub fn with_support_dir(mut self, support_dir: PathBuf) -> Self {
        self.support_dir = support_dir;
        self
    }

    fn thread_permission_mode(&self, thread_id: &str) -> String {
        self.thread_permission_modes
            .lock()
            .get(thread_id)
            .cloned()
            .unwrap_or_else(|| "ask".into())
    }

    pub fn set_thread_permission_mode(&self, thread_id: &str, mode: &str) {
        self.thread_permission_modes.lock().insert(
            thread_id.to_string(),
            normalize_permission_mode(mode).to_string(),
        );
    }

    async fn ensure_auto_approval(&self, binary: &Path) -> Result<AutoApprovalLayout, String> {
        let _guard = self.auto_approval_lock.lock().await;
        crate::auto_approval::ensure(binary, &self.support_dir).await
    }

    /// ACP 只有启动时才能设置原生审批模式；空闲会话切换模式时重建，并尽量恢复原会话。
    pub async fn set_permission_mode(
        &self,
        thread_id: &str,
        mode: &str,
        cwd: &Path,
        home: &Path,
    ) -> Result<(), String> {
        let normalized = normalize_permission_mode(mode);
        let busy = self
            .turns
            .lock()
            .get(thread_id)
            .map(|record| record.busy.load(Ordering::SeqCst))
            .unwrap_or(false);
        let active = self
            .sessions
            .lock()
            .get(thread_id)
            .map(|handle| handle.turn.lock().is_some())
            .unwrap_or(false);
        if busy || active {
            return Err("omp 正在处理当前会话，请先停止或等待完成".into());
        }
        let current_mode = self
            .session_client(thread_id)
            .map(|client| client.permission_mode);
        if normalized == "auto" {
            let binary = self.resolve_binary(home).await?;
            self.ensure_auto_approval(&binary).await?;
        }
        self.set_thread_permission_mode(thread_id, normalized);
        if current_mode.as_deref() == Some(normalized) {
            return Ok(());
        }
        let stale = self.sessions.lock().remove(thread_id);
        if let Some(handle) = stale {
            if handle.cwd == cwd {
                self.resumable_sessions.lock().insert(
                    thread_id.to_string(),
                    ResumableSession {
                        session_id: handle.session_id.clone(),
                        model: handle.model.clone(),
                        cwd: handle.cwd.clone(),
                    },
                );
            } else {
                self.resumable_sessions.lock().remove(thread_id);
            }
            let _ = self.teardown_session(handle);
        }
        Ok(())
    }

    async fn resolve_binary(&self, home: &Path) -> Result<PathBuf, String> {
        if let Some(binary) = &self.binary_override {
            return Ok(binary.clone());
        }
        let status = crate::omp::detect(home).await;
        if status.installed {
            if let Some(path) = status.path {
                return Ok(PathBuf::from(path));
            }
        }
        Err(match status.note {
            Some(note) => format!("未检测到可用的 omp（{note}），请到设置中安装或更新 omp"),
            None => "未检测到 omp，请到设置中安装 omp 后再试".to_string(),
        })
    }

    /// 列出 omp 可用的对话模型（读取 `omp acp` 的 `session/new` 配置项）。
    /// 结果按进程缓存：omp 配置文件变更后重启 MINA 生效，与 omp 自己
    /// 读取配置的节奏一致。
    pub async fn models(&self, home: &Path) -> Result<AcpModelCatalog, String> {
        if let Some(catalog) = self.model_catalog.lock().clone() {
            let policy = self.model_policy();
            return self.apply_model_policy(&catalog, &policy);
        }
        let _guard = self.create_lock.lock().await;
        if let Some(catalog) = self.model_catalog.lock().clone() {
            let policy = self.model_policy();
            return self.apply_model_policy(&catalog, &policy);
        }
        let binary = self.resolve_binary(home).await?;
        let mut command = Command::new(&binary);
        command
            .arg("acp")
            .current_dir(home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .process_group(0);
        let mut child = command
            .spawn()
            .map_err(|error| format!("无法启动 omp acp：{error}"))?;
        let pid = child.id();
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| "omp stdin 未管道化".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "omp stdout 未管道化".to_string())?;
        let probe = async {
            let mut lines = BufReader::new(stdout).lines();
            let initialize = json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": initialize_params(),
            });
            write_json_line(&mut stdin, &initialize).await?;
            read_rpc_result(&mut lines, 1).await?;
            let session_new = json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "session/new",
                "params": {
                    "cwd": home.display().to_string(),
                    "mcpServers": [],
                },
            });
            write_json_line(&mut stdin, &session_new).await?;
            let result = read_rpc_result(&mut lines, 2).await?;
            parse_model_catalog(&result)
                .filter(|catalog| !catalog.options.is_empty())
                .ok_or_else(|| "omp 未返回可用模型".to_string())
        };
        let outcome = tokio::time::timeout(SESSION_INIT_TIMEOUT, probe).await;
        kill_process_group(pid);
        let _ = child.kill().await;
        let _ = child.wait().await;
        let catalog = match outcome {
            Ok(result) => result?,
            Err(_) => return Err("omp 模型列表读取超时".into()),
        };
        *self.model_catalog.lock() = Some(catalog.clone());
        let policy = self.model_policy();
        self.apply_model_policy(&catalog, &policy)
    }

    async fn switch_model_on_session(
        &self,
        thread_id: &str,
        client: &SessionClient,
        model: &str,
        catalog: Option<&AcpModelCatalog>,
    ) -> Result<SessionClient, String> {
        if client.model == model {
            return Ok(client.clone());
        }
        if client.running.load(Ordering::SeqCst) {
            return Err("omp 正在处理当前会话，请先停止或等待完成".into());
        }
        if let Some(catalog) = catalog {
            if !catalog.options.iter().any(|option| option.value == model) {
                return Err(format!("omp 没有可用模型：{model}"));
            }
        }
        let result = tokio::time::timeout(
            CONFIG_SWITCH_TIMEOUT,
            request_json(
                &client.writer,
                &client.next_id,
                &client.pending,
                &client.cancel,
                "session/set_config_option",
                json!({
                    "sessionId": client.session_id.clone(),
                    "configId": "model",
                    "value": model,
                }),
            ),
        )
        .await
        .map_err(|_| format!("切换 omp 模型 {model} 超时"))?
        .map_err(|error| format!("无法切换 omp 模型 {model}：{error}"))?;
        let next = parse_session_model(&result).unwrap_or_else(|| model.to_string());
        if let Some(catalog) = catalog {
            if !catalog.options.iter().any(|option| option.value == next) {
                return Err(format!("omp 未接受可用模型：{next}"));
            }
        }
        {
            let mut sessions = self.sessions.lock();
            let Some(handle) = sessions.get_mut(thread_id) else {
                return Err("omp 会话已关闭".into());
            };
            if handle.handle_id != client.handle_id {
                return Err("omp 会话已更换，请重试".into());
            }
            handle.model = next.clone();
        }
        let mut switched = client.clone();
        switched.model = next;
        Ok(switched)
    }

    async fn reuse_session_with_allowed_model(
        &self,
        thread_id: &str,
        cwd: &Path,
        policy: &AcpModelPolicy,
        catalog: Option<&AcpModelCatalog>,
        preferred_model: Option<&str>,
        permission_mode: &str,
    ) -> Result<Option<SessionClient>, String> {
        let Some(client) = self.session_client_at(thread_id, cwd) else {
            return Ok(None);
        };
        if client.permission_mode.as_str() != permission_mode {
            return Ok(None);
        }
        let preferred = preferred_model
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .filter(|value| acp_model_allowed(catalog, policy, value))
            .map(str::to_string);
        if acp_model_allowed(catalog, policy, &client.model) {
            if let Some(preferred) = preferred
                .as_deref()
                .filter(|value| *value != client.model.as_str())
            {
                let switched = self
                    .switch_model_on_session(thread_id, &client, preferred, catalog)
                    .await?;
                return Ok(Some(switched));
            }
            return Ok(Some(client));
        }
        let target = preferred
            .or_else(|| catalog.and_then(|catalog| catalog.current.clone()))
            .ok_or_else(|| "没有可用于 code 模式的已启用模型".to_string())?;
        let switched = self
            .switch_model_on_session(thread_id, &client, &target, catalog)
            .await
            .map_err(|error| format!("当前 omp 模型已被停用，切换失败，会话已保留：{error}"))?;
        Ok(Some(switched))
    }

    /// 切换指定 omp 会话的模型。有常驻会话时走 `session/set_config_option`；
    /// 会话尚未启动时按模型目录校验，首次发送建立会话时再应用。
    pub async fn set_model(
        &self,
        thread_id: &str,
        model: &str,
        home: &Path,
    ) -> Result<String, String> {
        let model = model.trim();
        if model.is_empty() {
            return Err("模型不能为空".into());
        }
        if self
            .turns
            .lock()
            .get(thread_id)
            .map(|record| record.busy.load(Ordering::SeqCst))
            .unwrap_or(false)
        {
            return Err("omp 正在处理当前会话，请先停止或等待完成".into());
        }
        let policy = self.model_policy();
        let needs_catalog = policy.configured || self.session_client(thread_id).is_none();
        let catalog = if needs_catalog {
            Some(self.models(home).await?)
        } else {
            None
        };
        if let Some(catalog) = &catalog {
            if !catalog.options.iter().any(|option| option.value == model) {
                return Err(format!("omp 没有可用模型：{model}"));
            }
        }
        let Some(client) = self.session_client(thread_id) else {
            return Ok(model.to_string());
        };
        self.switch_model_on_session(thread_id, &client, model, catalog.as_ref())
            .await
            .map(|client| client.model)
    }

    /// `outer_cancel` 为引导令牌：握手全程与之竞速，用户在中途按停止时内联
    /// 清理子进程并返回 Err，而不是等满握手超时。
    async fn ensure_session(
        &self,
        thread_id: &str,
        cwd: &Path,
        home: &Path,
        emitter: Arc<dyn AcpEmitter>,
        outer_cancel: Option<&CancellationToken>,
        preferred_model: Option<&str>,
    ) -> Result<SessionClient, String> {
        let permission_mode = self.thread_permission_mode(thread_id);
        self.ensure_session_with_mode(
            thread_id,
            cwd,
            home,
            emitter,
            outer_cancel,
            preferred_model,
            &permission_mode,
        )
        .await
    }

    async fn ensure_session_with_mode(
        &self,
        thread_id: &str,
        cwd: &Path,
        home: &Path,
        emitter: Arc<dyn AcpEmitter>,
        outer_cancel: Option<&CancellationToken>,
        preferred_model: Option<&str>,
        permission_mode: &str,
    ) -> Result<SessionClient, String> {
        let permission_mode = normalize_permission_mode(permission_mode);
        if self.model_policy().configured {
            // 先探测并缓存原始目录；第二次读取会应用探测期间发生的 provider 变化。
            let _ = self.models(home).await?;
        }
        let policy = self.model_policy();
        let catalog = if policy.configured {
            Some(self.models(home).await?)
        } else {
            None
        };
        if let Some(client) = self
            .reuse_session_with_allowed_model(
                thread_id,
                cwd,
                &policy,
                catalog.as_ref(),
                preferred_model,
                permission_mode,
            )
            .await?
        {
            return Ok(client);
        }
        let _guard = self.create_lock.lock().await;
        if let Some(client) = self
            .reuse_session_with_allowed_model(
                thread_id,
                cwd,
                &policy,
                catalog.as_ref(),
                preferred_model,
                permission_mode,
            )
            .await?
        {
            return Ok(client);
        }
        let mut resumable = self
            .resumable_sessions
            .lock()
            .get(thread_id)
            .cloned()
            .filter(|session| session.cwd == cwd);
        // cwd 变了：旧 omp 子进程仍停在原工作区，必须停掉再按新目录重建。
        // 线程此时还存在，正在进行的回合要给 UI 收尾，否则界面会一直转圈。
        let stale = self.sessions.lock().remove(thread_id);
        if let Some(handle) = stale {
            let cwd_changed = handle.cwd != cwd;
            if !cwd_changed {
                let session = ResumableSession {
                    session_id: handle.session_id.clone(),
                    model: handle.model.clone(),
                    cwd: handle.cwd.clone(),
                };
                self.resumable_sessions
                    .lock()
                    .insert(thread_id.to_string(), session.clone());
                resumable = Some(session);
            } else {
                self.resumable_sessions.lock().remove(thread_id);
            }
            let reason = if cwd_changed {
                "工作区已切换，omp 会话已重启"
            } else {
                "权限模式已切换，omp 会话已重启"
            };
            if let Some(active) = self.teardown_session(handle) {
                let turn_id = active.turn_id.clone();
                let message = active.finalize_error(reason);
                emitter.persist_message(thread_id, &message);
                emitter.emit(
                    "chat://error",
                    json!({
                        "threadId": thread_id,
                        "turnId": turn_id,
                        "message": reason,
                        "assistant": message,
                    }),
                );
            }
            emitter.log("info", &format!("{reason}（{}）", cwd.display()));
        }
        let overlay = if policy.configured {
            Some(
                self.model_overlay_path()
                    .ok_or_else(|| "omp 模型白名单未就绪".to_string())?,
            )
        } else {
            None
        };
        let binary = self.resolve_binary(home).await?;
        let auto_approval = if permission_mode == "auto" {
            Some(self.ensure_auto_approval(&binary).await?)
        } else {
            None
        };
        emitter.log(
            "info",
            &format!(
                "启动 omp acp（{permission_mode}）：{}（工作目录 {}）",
                binary.display(),
                cwd.display()
            ),
        );
        let mut command = Command::new(&binary);
        if let Some(overlay) = overlay {
            command.arg("--config").arg(overlay);
        }
        command
            .arg("acp")
            .args(["--approval-mode", omp_approval_mode(permission_mode)])
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            // 独立进程组：停止会话时 SIGKILL 整棵进程树，避免孙进程留下。
            .process_group(0);
        if let Some(layout) = &auto_approval {
            command
                .arg("--config")
                .arg(&layout.overlay)
                .env("PI_AUTO_APPROVAL_CONFIG_PATH", &layout.config)
                .env("PI_AUTO_APPROVAL_LOGS_DIR", &layout.logs);
        }
        let mut child = command
            .spawn()
            .map_err(|error| format!("无法启动 omp acp：{error}"))?;
        let pid = child.id();
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "omp stdin 未管道化".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "omp stdout 未管道化".to_string())?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| "omp stderr 未管道化".to_string())?;

        let (writer, writer_rx) = mpsc::unbounded_channel::<Value>();
        let writer_task = tokio::spawn(writer_loop(stdin, writer_rx));
        let stderr_emitter = emitter.clone();
        let stderr_task = tokio::spawn(async move {
            let reader = BufReader::new(stderr);
            let mut lines = reader.lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let line = line.trim();
                if !line.is_empty() {
                    stderr_emitter.log("debug", &format!("omp stderr: {line}"));
                }
            }
        });

        let next_id = Arc::new(AtomicU64::new(1));
        let pending = Arc::new(Mutex::new(HashMap::new()));
        let pending_permissions = Arc::new(Mutex::new(HashMap::new()));
        // 句柄级 running 位只做会话内簿记：受理位住在 TurnRecord.busy（每回合
        // 独立 Arc），旧句柄 teardown 与 fail_session 碰不到新回合的忙碌位。
        let running = Arc::new(AtomicBool::new(false));
        let cancel = CancellationToken::new();
        let turn = Arc::new(Mutex::new(None));
        let handle_id = self.next_handle_id.fetch_add(1, Ordering::SeqCst);
        let auto_approval_status = Arc::new(AutoApprovalStatus::new());
        let ctx = TaskContext {
            sessions: self.sessions.clone(),
            thread_id: thread_id.to_string(),
            handle_id,
            pid,
            writer: writer.clone(),
            next_id: next_id.clone(),
            pending: pending.clone(),
            pending_permissions: pending_permissions.clone(),
            running: running.clone(),
            cancel: cancel.clone(),
            turn: turn.clone(),
            emitter: emitter.clone(),
            auto_approval: auto_approval_status.clone(),
        };
        let reader_task = tokio::spawn(reader_loop(stdout, ctx.clone()));

        let mut resume_guard = resumable
            .as_ref()
            .map(|_| ResumableSessionGuard::new(self.resumable_sessions.clone(), thread_id));
        let handshake = async {
            let response = tokio::time::timeout(
                SESSION_INIT_TIMEOUT,
                request_json(
                    &writer,
                    &next_id,
                    &pending,
                    &cancel,
                    "initialize",
                    initialize_params(),
                ),
            )
            .await
            .map_err(|_| "omp initialize 超时".to_string())??;
            if let Some(version) = response
                .pointer("/agentInfo/version")
                .and_then(Value::as_str)
            {
                emitter.log("info", &format!("omp ACP 已握手：v{version}"));
            }
            let (method, params) = if let Some(session) = &resumable {
                (
                    "session/resume",
                    json!({
                        "sessionId": session.session_id,
                        "cwd": cwd.display().to_string(),
                        "mcpServers": [],
                    }),
                )
            } else {
                (
                    "session/new",
                    json!({
                        "cwd": cwd.display().to_string(),
                        "mcpServers": [],
                    }),
                )
            };
            tokio::time::timeout(
                SESSION_INIT_TIMEOUT,
                request_json(&writer, &next_id, &pending, &cancel, method, params),
            )
            .await
            .map_err(|_| format!("omp {method} 超时"))?
        };
        // 外层引导令牌与整个握手竞速：取消时内联清理子进程并返回 Err，
        // 上层按「已取消」立即收尾，不必等握手超时（initialize/session/new
        // 各 60s）。
        let raced = if let Some(outer) = outer_cancel {
            tokio::select! {
                result = handshake => Some(result),
                _ = outer.cancelled() => None,
            }
        } else {
            Some(handshake.await)
        };
        let new_result = match raced {
            None => {
                cleanup_failed_spawn(&mut child, &ctx, reader_task, writer_task, stderr_task).await;
                return Err("omp 引导已取消".into());
            }
            Some(Ok(result)) => result,
            Some(Err(error)) => {
                cleanup_failed_spawn(&mut child, &ctx, reader_task, writer_task, stderr_task).await;
                return Err(error);
            }
        };

        if cancel.is_cancelled() {
            cleanup_failed_spawn(&mut child, &ctx, reader_task, writer_task, stderr_task).await;
            return Err("omp acp 会话启动后立即退出".into());
        }

        if auto_approval.is_some() {
            if wait_for_auto_approval(&auto_approval_status, &cancel).await {
                emitter.log("info", "omp 自动审批扩展已加载");
            } else {
                emitter.log("warning", "omp 自动审批扩展未加载，拒绝启动");
                cleanup_failed_spawn(&mut child, &ctx, reader_task, writer_task, stderr_task).await;
                return Err("omp 自动审批扩展未生效，已拒绝启动以避免完全访问".into());
            }
        }

        let session_id = if let Some(session) = &resumable {
            session.session_id.clone()
        } else {
            new_result
                .get("sessionId")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| "omp session/new 未返回 sessionId".to_string())?
                .to_string()
        };
        let initial_catalog = if resumable.is_some() {
            parse_model_catalog(&new_result).or_else(|| self.model_catalog.lock().clone())
        } else {
            parse_model_catalog(&new_result)
        };
        // 只有无 overlay 的探针能写入 raw 目录；session/new 可能已被 enabledModels 过滤。
        if !policy.configured {
            if let Some(catalog) = &initial_catalog {
                *self.model_catalog.lock() = Some(catalog.clone());
            }
        }
        let filtered_catalog = initial_catalog
            .as_ref()
            .map(|catalog| filter_acp_model_catalog(catalog, &policy));
        let session_model = if let Some(session) = &resumable {
            parse_session_model(&new_result).unwrap_or_else(|| session.model.clone())
        } else {
            parse_session_model(&new_result).unwrap_or_else(|| ACCEPTED_MODEL.to_string())
        };
        let mut fallback = None;
        if policy.configured
            && !acp_model_allowed(filtered_catalog.as_ref(), &policy, &session_model)
        {
            fallback = filtered_catalog
                .as_ref()
                .and_then(|catalog| catalog.current.clone());
            if fallback.is_none() {
                cleanup_failed_spawn(&mut child, &ctx, reader_task, writer_task, stderr_task).await;
                return Err("omp 没有可用于 code 模式的已启用模型".into());
            }
        }
        let preferred = preferred_model
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .filter(|value| acp_model_allowed(filtered_catalog.as_ref(), &policy, value))
            .map(str::to_string)
            .or_else(|| fallback.filter(|value| value != &session_model));
        let mut model = session_model.clone();
        // 用户为线程挑过模型：在首个 prompt 前把会话配置切过去。omp 的
        // session/new 只读自身配置默认值，必须显式 set_config_option。
        if let Some(preferred) = preferred.filter(|value| value != &session_model) {
            if let Some(catalog) = &filtered_catalog {
                if !catalog.options.is_empty()
                    && !catalog
                        .options
                        .iter()
                        .any(|option| option.value.as_str() == preferred.as_str())
                {
                    cleanup_failed_spawn(&mut child, &ctx, reader_task, writer_task, stderr_task)
                        .await;
                    return Err(format!("omp 没有可用模型：{preferred}"));
                }
            }
            let switched = tokio::time::timeout(
                CONFIG_SWITCH_TIMEOUT,
                request_json(
                    &writer,
                    &next_id,
                    &pending,
                    &cancel,
                    "session/set_config_option",
                    json!({
                        "sessionId": session_id,
                        "configId": "model",
                        "value": preferred.clone(),
                    }),
                ),
            )
            .await;
            let switched = match switched {
                Ok(Ok(result)) => result,
                Ok(Err(error)) => {
                    cleanup_failed_spawn(&mut child, &ctx, reader_task, writer_task, stderr_task)
                        .await;
                    return Err(format!("无法切换 omp 模型 {preferred}：{error}"));
                }
                Err(_) => {
                    cleanup_failed_spawn(&mut child, &ctx, reader_task, writer_task, stderr_task)
                        .await;
                    return Err(format!("切换 omp 模型 {preferred} 超时"));
                }
            };
            model = parse_session_model(&switched).unwrap_or(preferred);
        }
        if policy.configured && !acp_model_allowed(filtered_catalog.as_ref(), &policy, &model) {
            cleanup_failed_spawn(&mut child, &ctx, reader_task, writer_task, stderr_task).await;
            return Err("omp 未接受可用模型".into());
        }
        emitter.log(
            "info",
            &format!("omp acp 会话就绪：session {session_id} · model {model}"),
        );

        let handle = SessionHandle {
            session_id: session_id.clone(),
            model: model.clone(),
            permission_mode: permission_mode.to_string(),
            cwd: cwd.to_path_buf(),
            pid,
            writer: writer.clone(),
            reader: reader_task,
            next_id: next_id.clone(),
            pending: pending.clone(),
            pending_permissions: pending_permissions.clone(),
            running: running.clone(),
            cancel: cancel.clone(),
            turn: turn.clone(),
            handle_id,
        };
        self.sessions.lock().insert(thread_id.to_string(), handle);
        self.resumable_sessions.lock().remove(thread_id);
        if let Some(guard) = &mut resume_guard {
            guard.disarm();
        }

        let watcher_ctx = ctx;
        tokio::spawn(async move {
            let outcome = child.wait().await;
            let reason = match outcome {
                Ok(status) => format!("omp acp 进程已退出（{status}）"),
                Err(error) => format!("omp acp 进程状态读取失败：{error}"),
            };
            watcher_ctx.emitter.log("info", &reason);
            kill_process_group(pid);
            fail_session(&watcher_ctx, &reason, None, true);
        });

        Ok(SessionClient {
            session_id,
            model,
            permission_mode: permission_mode.to_string(),
            pid,
            handle_id,
            writer,
            next_id,
            pending,
            pending_permissions,
            running,
            cancel,
            turn,
        })
    }

    /// Accepts one prompt turn on the thread's omp session.
    ///
    /// The receipt and `chat://start` are emitted synchronously so the composer
    /// clears and the bubble appears immediately; the session bootstrap (process
    /// spawn + ACP handshake) and the `session/prompt` dispatch run detached in
    /// [`Self::run_bootstrap`], so a cold start never blocks the send IPC.
    /// Bootstrap failures close the accepted turn with `chat://error`; a cancel
    /// during bootstrap closes it as interrupted.
    pub async fn send_prompt(
        self: Arc<Self>,
        request: PromptRequest,
        emitter: Arc<dyn AcpEmitter>,
    ) -> Result<SendReceipt, String> {
        let PromptRequest {
            thread_id,
            workspace_id,
            persona_id,
            title,
            model,
            text,
            images,
            files,
            cwd,
            home,
        } = request;
        let permission_mode = self.thread_permission_mode(&thread_id);
        // 用户消息带上附件路径：气泡缩略图、文件胶囊与历史重载都和 Mina 链路一致。
        let user = ChatMessage::user(text.clone(), None, images.clone(), files.clone());
        let mut assistant = ChatMessage::assistant(ACCEPTED_MODEL.to_string());
        assistant.persona_id = persona_id.clone();
        let turn_id = assistant.id.clone();
        // 受理登记与忙碌检查在锁内原子完成：已有记录且忙碌位未复位即拒绝
        // （语义与原先会话上的 CAS 一致）。busy 为本次回合独立的 Arc，旧
        // 句柄 teardown 与 fail_session 的复位碰不到它。
        {
            let mut turns = self.turns.lock();
            if turns
                .get(&thread_id)
                .map(|existing| existing.busy.load(Ordering::SeqCst))
                .unwrap_or(false)
            {
                return Err("omp 正在处理当前会话，请先停止或等待完成".into());
            }
            turns.insert(
                thread_id.clone(),
                TurnRecord {
                    turn_id: turn_id.clone(),
                    busy: Arc::new(AtomicBool::new(true)),
                    token: CancellationToken::new(),
                    model,
                    permission_mode,
                    text,
                    images,
                    files,
                    cwd,
                    home,
                    assistant: assistant.clone(),
                },
            );
        }
        emitter.append_turn(&thread_id, &user, &assistant);
        emitter.emit(
            "chat://start",
            json!({
                "threadId": thread_id,
                "turnId": turn_id,
                "workspaceId": workspace_id,
                "personaId": persona_id,
                "title": title,
                "user": user,
                "assistant": assistant,
                "engine": "omp",
                "model": ACCEPTED_MODEL,
            }),
        );
        emitter.log("info", &format!("omp 回合开始：{turn_id}"));
        let bootstrap_thread = thread_id.clone();
        let bootstrap_turn = turn_id.clone();
        tokio::spawn(async move {
            self.run_bootstrap(&bootstrap_thread, &bootstrap_turn, emitter)
                .await;
        });

        Ok(SendReceipt {
            thread_id,
            turn_id,
            workspace_id,
            persona_id,
            user,
            assistant,
        })
    }

    /// Completes an accepted turn: establishes the session, promotes the
    /// placeholder assistant to the session's real model, then dispatches
    /// `session/prompt`. Runs detached from the send IPC so a cold start never
    /// blocks the composer. `turn_id` 标识本任务受理的那次接受：记录被
    /// stop/删除接管或被新回合替换时静默中止，不发事件也不派发。
    async fn run_bootstrap(&self, thread_id: &str, turn_id: &str, emitter: Arc<dyn AcpEmitter>) {
        let Some(record) = self.turns.lock().get(thread_id).cloned() else {
            return;
        };
        if record.turn_id != turn_id {
            // 记录已被接管且新回合已受理：本任务不再是线程的当前回合。
            return;
        }
        self.bootstrap_turn(thread_id, &record, &emitter).await;
    }

    /// 引导已受理的回合。所有终态发射都先经 `owns_turn` 身份校验：记录被
    /// stop/stop_silent 接管（终态由接管方发射）或线程已删除时静默中止，
    /// 不留悬空事件；busy 位复位只作用于本回合自己的 Arc。
    async fn bootstrap_turn(
        &self,
        thread_id: &str,
        boot: &TurnRecord,
        emitter: &Arc<dyn AcpEmitter>,
    ) {
        if boot.token.is_cancelled() || !self.owns_turn(thread_id, &boot.turn_id) {
            boot.busy.store(false, Ordering::SeqCst);
            if boot.token.is_cancelled() && self.owns_turn(thread_id, &boot.turn_id) {
                finalize_cancelled_turn(thread_id, boot.assistant.clone(), emitter);
            }
            return;
        }
        let client = match self
            .ensure_session_with_mode(
                thread_id,
                &boot.cwd,
                &boot.home,
                emitter.clone(),
                Some(&boot.token),
                boot.model.as_deref(),
                &boot.permission_mode,
            )
            .await
        {
            Ok(client) => client,
            Err(error) => {
                boot.busy.store(false, Ordering::SeqCst);
                if boot.token.is_cancelled() && self.owns_turn(thread_id, &boot.turn_id) {
                    // 握手被引导令牌竞速中止：按「已取消」收尾，子进程已由
                    // ensure_session 内联清理。
                    finalize_cancelled_turn(thread_id, boot.assistant.clone(), emitter);
                } else if self.owns_turn(thread_id, &boot.turn_id) {
                    fail_accepted_turn(thread_id, boot.assistant.clone(), &error, emitter);
                }
                return;
            }
        };
        if !self.sessions.lock().contains_key(thread_id) {
            // 子进程在握手窗口内退出：fail_session 已清理会话，这里只给已
            // 受理的回合收尾，不再派发 prompt。
            boot.busy.store(false, Ordering::SeqCst);
            if self.owns_turn(thread_id, &boot.turn_id) {
                fail_accepted_turn(
                    thread_id,
                    boot.assistant.clone(),
                    "omp 会话在启动期间退出",
                    emitter,
                );
            }
            return;
        }
        if boot.token.is_cancelled() || !self.owns_turn(thread_id, &boot.turn_id) {
            boot.busy.store(false, Ordering::SeqCst);
            if boot.token.is_cancelled() && self.owns_turn(thread_id, &boot.turn_id) {
                // 会话已建立但回合被取消/接管：会话留作后续回合复用，不停
                // 止它（新回合可能已在复用它）。
                finalize_cancelled_turn(thread_id, boot.assistant.clone(), emitter);
            }
            return;
        }

        client.running.store(true, Ordering::SeqCst);
        let mut assistant = boot.assistant.clone();
        assistant.model = Some(client.model.clone());
        *client.turn.lock() = Some(ActiveTurn::new(assistant.clone()));
        let ctx = client.context(self.sessions.clone(), thread_id, emitter.clone());
        let session_id = client.session_id.clone();
        let text = boot.text.clone();
        let images = boot.images.clone();
        let files = boot.files.clone();
        let token = boot.token.clone();
        let busy = boot.busy.clone();
        let turns = self.turns.clone();
        let dispatch_thread = thread_id.to_string();
        let dispatch_turn = boot.turn_id.clone();
        // 附件编码放在派发前：spawn 的 async move 不能捕获借用的 emitter。
        let mut prompt = Vec::new();
        if !text.is_empty() || (files.is_empty() && images.is_empty()) {
            prompt.push(json!({"type": "text", "text": text}));
        }
        for attachment in files.iter().take(4) {
            prompt.push(json!({"type": "text", "text": attachment_block(attachment)}));
        }
        for image in &images {
            match image_content_block(Path::new(image)) {
                Ok(block) => prompt.push(block),
                Err(error) => emitter.log("warn", &error),
            }
        }
        tokio::spawn(async move {
            // 派发前最后一道取消检查：记录仍是本回合时按「已取消」收尾而不
            // 放行 prompt；已被 stop 接管时终态已发射，静默中止。
            if token.is_cancelled() {
                let owned = turns
                    .lock()
                    .get(&dispatch_thread)
                    .map(|record| record.turn_id == dispatch_turn)
                    .unwrap_or(false);
                if owned {
                    busy.store(false, Ordering::SeqCst);
                    finish_turn(&ctx, json!({"stopReason": "cancelled"}));
                }
                return;
            }
            let result = request_json(
                &ctx.writer,
                &ctx.next_id,
                &ctx.pending,
                &ctx.cancel,
                "session/prompt",
                json!({
                    "sessionId": session_id,
                    "prompt": prompt,
                }),
            )
            .await;
            // 回合已终（响应到达）：先复位忙碌位再发终态事件，新受理不必
            // 等待事件发射；stop 接管时已复位过，此处幂等。
            busy.store(false, Ordering::SeqCst);
            match result {
                Ok(response) => finish_turn(&ctx, response),
                Err(error) => fail_active_turn(&ctx, &error),
            }
        });
    }

    pub fn cancel(&self, thread_id: &str) -> Result<(), String> {
        // 会话尚未建立（引导窗口）时取消引导令牌：握手与令牌竞速并内联清理
        // 子进程，引导任务按「已取消」立即收尾，而不是放行 prompt。
        if let Some(record) = self.turns.lock().get(thread_id).cloned() {
            record.token.cancel();
        }
        let Some(client) = self.session_client(thread_id) else {
            return Ok(());
        };
        client
            .writer
            .send(json!({
                "jsonrpc": "2.0",
                "method": "session/cancel",
                "params": {"sessionId": client.session_id},
            }))
            .map_err(|_| "omp 会话已断开".to_string())?;
        let waiting: Vec<_> = client
            .pending_permissions
            .lock()
            .drain()
            .map(|(_, sender)| sender)
            .collect();
        for sender in waiting {
            let _ = sender.send(None);
        }
        Ok(())
    }

    /// 结束一个会话句柄：停止进程树、取消挂起请求，返回被中断的回合。
    fn teardown_session(&self, handle: SessionHandle) -> Option<ActiveTurn> {
        let active = handle.turn.lock().take();
        handle.running.store(false, Ordering::SeqCst);
        kill_process_group(handle.pid);
        handle.reader.abort();
        handle.cancel.cancel();
        handle.pending.lock().clear();
        handle.pending_permissions.lock().clear();
        active
    }

    pub fn stop(&self, thread_id: &str, emitter: Arc<dyn AcpEmitter>) -> Result<(), String> {
        self.resumable_sessions.lock().remove(thread_id);
        let handle = self.sessions.lock().remove(thread_id);
        // 接管受理记录：取消引导令牌并复位忙碌位。引导中的任务看到记录被
        // 接管即静默中止，终态由本函数发射；已派发回合的 ActiveTurn 由
        // teardown 摘走，finish/fail 成为空操作，不会重复收尾。
        let record = self.turns.lock().remove(thread_id);
        if let Some(record) = &record {
            record.token.cancel();
            record.busy.store(false, Ordering::SeqCst);
        }
        let Some(handle) = handle else {
            // 没有会话句柄：受理回合还在引导，按「已停止」收尾，否则前端
            // 已上屏的流式回合永远等不到终态。
            if let Some(record) = record {
                let message = ActiveTurn::new(record.assistant).finalize_error("已停止 omp 会话");
                emitter.persist_message(thread_id, &message);
                emitter.emit(
                    "chat://error",
                    json!({
                        "threadId": thread_id,
                        "turnId": message.id,
                        "message": "已停止 omp 会话",
                        "assistant": message,
                    }),
                );
            }
            emitter.log("info", "已停止 omp 会话");
            return Ok(());
        };
        if let Some(active) = self.teardown_session(handle) {
            let turn_id = active.turn_id.clone();
            let message = active.finalize_error("已停止 omp 会话");
            emitter.persist_message(thread_id, &message);
            emitter.emit(
                "chat://error",
                json!({
                    "threadId": thread_id,
                    "turnId": turn_id,
                    "message": "已停止 omp 会话",
                    "assistant": message,
                }),
            );
        }
        emitter.log("info", "已停止 omp 会话");
        Ok(())
    }

    /// 静默停止会话：线程即将删除或清理时使用，不再发 `chat://error`，
    /// 避免已不存在的线程留下悬空错误事件。受理记录同样接管：引导中的
    /// 任务取消令牌后静默中止，不留下孤儿子进程。
    pub fn stop_silent(&self, thread_id: &str) {
        self.resumable_sessions.lock().remove(thread_id);
        if let Some(record) = self.turns.lock().remove(thread_id) {
            record.token.cancel();
            record.busy.store(false, Ordering::SeqCst);
        }
        if let Some(handle) = self.sessions.lock().remove(thread_id) {
            let _ = self.teardown_session(handle);
        }
    }

    pub fn respond_permission(
        &self,
        thread_id: &str,
        request_id: i64,
        option_id: Option<String>,
    ) -> Result<(), String> {
        let (pending_permissions, cancel) = {
            let sessions = self.sessions.lock();
            let handle = sessions
                .get(thread_id)
                .ok_or_else(|| "没有运行中的 omp 会话".to_string())?;
            (handle.pending_permissions.clone(), handle.cancel.clone())
        };
        if cancel.is_cancelled() {
            return Err("omp 会话已关闭".into());
        }
        let sender = pending_permissions
            .lock()
            .remove(&request_id)
            .ok_or_else(|| "权限请求已失效".to_string())?;
        sender
            .send(option_id)
            .map_err(|_| "权限请求已失效".to_string())?;
        Ok(())
    }

    /// Kills every live session without emitting chat errors; used on app exit.
    pub fn shutdown(&self) {
        self.resumable_sessions.lock().clear();
        let handles: Vec<SessionHandle> = {
            let mut sessions = self.sessions.lock();
            sessions.drain().map(|(_, handle)| handle).collect()
        };
        for handle in handles {
            *handle.turn.lock() = None;
            handle.running.store(false, Ordering::SeqCst);
            kill_process_group(handle.pid);
            handle.reader.abort();
            handle.cancel.cancel();
            handle.pending.lock().clear();
            handle.pending_permissions.lock().clear();
        }
    }
}

/// 按魔数判定图片 MIME，不信扩展名：扩展名可能与内容不符（如 tiff 字节存成
/// .png），错 MIME 会让 omp 解码失败或误认。白名单外返回 None。
pub(crate) fn sniff_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF8") {
        Some("image/gif")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// 把图片附件编成 ACP image 内容块（`{type, data, mimeType}`，base64 实测
/// omp 19.8.6 接受）；内容不在魔数白名单里时报错，由调用方记日志跳过。
fn image_content_block(path: &Path) -> Result<Value, String> {
    let bytes =
        std::fs::read(path).map_err(|error| format!("无法读取附件 {}: {error}", path.display()))?;
    let mime =
        sniff_image_mime(&bytes).ok_or_else(|| format!("不支持的附件格式: {}", path.display()))?;
    Ok(json!({
        "type": "image",
        "data": base64::engine::general_purpose::STANDARD.encode(bytes),
        "mimeType": mime,
    }))
}

fn initialize_params() -> Value {
    json!({
        "protocolVersion": 1,
        "clientCapabilities": {
            "fs": {"readTextFile": false, "writeTextFile": false},
            "terminal": false,
        },
        "clientInfo": {
            "name": "mina",
            "version": env!("CARGO_PKG_VERSION"),
        },
    })
}

fn parse_model_catalog(result: &Value) -> Option<AcpModelCatalog> {
    let option = result
        .get("configOptions")
        .and_then(Value::as_array)?
        .iter()
        .find(|option| option.get("id").and_then(Value::as_str) == Some("model"))?;
    let current = option
        .get("currentValue")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let options = option
        .get("options")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let value = item.get("value").and_then(Value::as_str)?;
                    Some(AcpModelOption {
                        value: value.to_string(),
                        name: item
                            .get("name")
                            .and_then(Value::as_str)
                            .filter(|name| !name.is_empty())
                            .unwrap_or(value)
                            .to_string(),
                        description: item
                            .get("description")
                            .and_then(Value::as_str)
                            .filter(|description| !description.is_empty())
                            .map(str::to_string),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Some(AcpModelCatalog { current, options })
}

fn parse_session_model(result: &Value) -> Option<String> {
    parse_model_catalog(result).and_then(|catalog| catalog.current)
}

async fn write_json_line(writer: &mut ChildStdin, value: &Value) -> Result<(), String> {
    let mut line = serde_json::to_string(value).map_err(|error| error.to_string())?;
    line.push('\n');
    writer
        .write_all(line.as_bytes())
        .await
        .map_err(|error| format!("写入 omp 失败：{error}"))?;
    writer
        .flush()
        .await
        .map_err(|error| format!("写入 omp 失败：{error}"))
}

async fn read_rpc_result(
    lines: &mut tokio::io::Lines<BufReader<ChildStdout>>,
    id: u64,
) -> Result<Value, String> {
    while let Some(line) = lines
        .next_line()
        .await
        .map_err(|error| format!("读取 omp 失败：{error}"))?
    {
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if message.get("id").and_then(Value::as_u64) != Some(id) {
            continue;
        }
        if let Some(error) = message.get("error") {
            return Err(format_rpc_error(error));
        }
        return Ok(message.get("result").cloned().unwrap_or(Value::Null));
    }
    Err("omp 会话提前退出".into())
}

fn kill_process_group(pid: Option<u32>) {
    if let Some(pid) = pid {
        if pid > 0 {
            unsafe {
                libc::killpg(pid as libc::pid_t, libc::SIGKILL);
            }
        }
    }
}

async fn cleanup_failed_spawn(
    child: &mut Child,
    ctx: &TaskContext,
    reader_task: JoinHandle<()>,
    writer_task: JoinHandle<()>,
    stderr_task: JoinHandle<()>,
) {
    ctx.cancel.cancel();
    reader_task.abort();
    writer_task.abort();
    stderr_task.abort();
    kill_process_group(ctx.pid);
    let _ = child.kill().await;
    let _ = child.wait().await;
    ctx.pending.lock().clear();
    ctx.pending_permissions.lock().clear();
}

async fn writer_loop(mut stdin: ChildStdin, mut receiver: mpsc::UnboundedReceiver<Value>) {
    while let Some(message) = receiver.recv().await {
        let Ok(mut line) = serde_json::to_string(&message) else {
            continue;
        };
        line.push('\n');
        if stdin.write_all(line.as_bytes()).await.is_err() {
            break;
        }
        if stdin.flush().await.is_err() {
            break;
        }
    }
}

async fn request_json(
    writer: &mpsc::UnboundedSender<Value>,
    next_id: &AtomicU64,
    pending: &Mutex<HashMap<u64, oneshot::Sender<Value>>>,
    cancel: &CancellationToken,
    method: &str,
    params: Value,
) -> Result<Value, String> {
    let id = next_id.fetch_add(1, Ordering::SeqCst);
    let (sender, receiver) = oneshot::channel();
    pending.lock().insert(id, sender);
    let message = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    });
    if writer.send(message).is_err() {
        pending.lock().remove(&id);
        return Err("omp 会话已断开".into());
    }
    tokio::select! {
        _ = cancel.cancelled() => {
            pending.lock().remove(&id);
            Err("omp 会话已关闭".into())
        }
        response = receiver => match response {
            Ok(message) => {
                if let Some(error) = message.get("error") {
                    Err(format_rpc_error(error))
                } else {
                    Ok(message.get("result").cloned().unwrap_or(Value::Null))
                }
            }
            Err(_) => Err("omp 会话已断开".into()),
        },
    }
}

fn format_rpc_error(error: &Value) -> String {
    let message = error
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("未知错误");
    match error.get("code").and_then(Value::as_i64) {
        Some(code) => format!("omp ACP 错误 {code}：{message}"),
        None => format!("omp ACP 错误：{message}"),
    }
}

/// Splits a byte stream into newline-delimited JSON values. `\r\n` and blank
/// lines are tolerated; invalid lines are reported per frame so one bad line
/// does not poison the rest of the stream.
#[derive(Default)]
struct LineFramer {
    buffer: Vec<u8>,
}

impl LineFramer {
    fn push(&mut self, chunk: &[u8]) -> Vec<Result<Value, String>> {
        self.buffer.extend_from_slice(chunk);
        let mut frames = Vec::new();
        let mut start = 0;
        while let Some(offset) = self.buffer[start..].iter().position(|byte| *byte == b'\n') {
            let end = start + offset;
            let line = trim_line(&self.buffer[start..end]);
            if !line.is_empty() {
                frames.push(serde_json::from_slice(line).map_err(|error| error.to_string()));
            }
            start = end + 1;
        }
        if start > 0 {
            self.buffer.drain(..start);
        }
        frames
    }

    fn finish(&mut self) -> Vec<Result<Value, String>> {
        let line = trim_line(&self.buffer);
        let frames = if line.is_empty() {
            Vec::new()
        } else {
            vec![serde_json::from_slice(line).map_err(|error| error.to_string())]
        };
        self.buffer.clear();
        frames
    }
}

fn trim_line(bytes: &[u8]) -> &[u8] {
    let mut end = bytes.len();
    while end > 0 && matches!(bytes[end - 1], b'\r' | b' ' | b'\t') {
        end -= 1;
    }
    let mut start = 0;
    while start < end && matches!(bytes[start], b' ' | b'\t') {
        start += 1;
    }
    &bytes[start..end]
}

#[derive(Debug)]
enum Inbound {
    Response {
        id: u64,
        message: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    Unsupported,
}

fn classify_inbound(message: Value) -> Inbound {
    if let Some(method) = message
        .get("method")
        .and_then(Value::as_str)
        .map(str::to_string)
    {
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        return match message.get("id") {
            Some(id) if !id.is_null() => Inbound::Request {
                id: id.clone(),
                method,
                params,
            },
            _ => Inbound::Notification { method, params },
        };
    }
    match message.get("id").and_then(json_id_u64) {
        Some(id) => Inbound::Response { id, message },
        None => Inbound::Unsupported,
    }
}

fn json_id_u64(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_i64().filter(|id| *id >= 0).map(|id| id as u64))
        .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
}

fn json_id_i64(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| {
            value
                .as_u64()
                .filter(|id| *id <= i64::MAX as u64)
                .map(|id| id as i64)
        })
        .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
}

async fn reader_loop(mut stdout: ChildStdout, ctx: TaskContext) {
    let mut framer = LineFramer::default();
    let mut chunk = [0u8; 8192];
    let mut last_error = None;
    loop {
        let read = tokio::select! {
            _ = ctx.cancel.cancelled() => break,
            result = stdout.read(&mut chunk) => result,
        };
        match read {
            Ok(0) => break,
            Ok(count) => {
                for frame in framer.push(&chunk[..count]) {
                    match frame {
                        Ok(message) => dispatch_inbound(message, &ctx),
                        Err(error) => ctx
                            .emitter
                            .log("warning", &format!("omp ACP 输出不是有效 JSON：{error}")),
                    }
                }
            }
            Err(error) => {
                last_error = Some(format!("读取 omp 输出失败：{error}"));
                break;
            }
        }
    }
    if ctx.cancel.is_cancelled() {
        return;
    }
    for frame in framer.finish() {
        match frame {
            Ok(message) => dispatch_inbound(message, &ctx),
            Err(error) => ctx
                .emitter
                .log("warning", &format!("omp ACP 输出不是有效 JSON：{error}")),
        }
    }
    let reason = last_error.unwrap_or_else(|| "omp acp 进程已关闭输出".to_string());
    ctx.emitter.log("warning", &reason);
    fail_session(&ctx, &reason, ctx.pid, false);
}

async fn wait_for_auto_approval(status: &AutoApprovalStatus, cancel: &CancellationToken) -> bool {
    tokio::time::timeout(AUTO_APPROVAL_READY_TIMEOUT, async {
        loop {
            if status.loaded.load(Ordering::SeqCst) {
                return true;
            }
            tokio::select! {
                _ = cancel.cancelled() => return false,
                _ = status.notify.notified() => {}
            }
        }
    })
    .await
    .unwrap_or(false)
}

fn dispatch_inbound(message: Value, ctx: &TaskContext) {
    match classify_inbound(message) {
        Inbound::Response { id, message } => {
            let sender = ctx.pending.lock().remove(&id);
            if let Some(sender) = sender {
                let _ = sender.send(message);
            }
        }
        Inbound::Notification { method, params } => {
            if method == "session/update" {
                if let Some(update) = params.get("update") {
                    if update.get("sessionUpdate").and_then(Value::as_str)
                        == Some("available_commands_update")
                    {
                        let loaded = update
                            .get("availableCommands")
                            .and_then(Value::as_array)
                            .map(|commands| {
                                commands.iter().any(|command| {
                                    command.get("name").and_then(Value::as_str)
                                        == Some("auto-approval")
                                })
                            })
                            .unwrap_or(false);
                        ctx.auto_approval.loaded.store(loaded, Ordering::SeqCst);
                        ctx.auto_approval.notify.notify_one();
                    }
                    for out in translate_update(update) {
                        apply_chat_out(out, ctx);
                    }
                }
            }
        }
        Inbound::Request { id, method, params } => {
            if method == "session/request_permission" {
                handle_permission_request(id, params, ctx);
            } else {
                let _ = ctx.writer.send(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {"code": -32601, "message": "not supported"},
                }));
            }
        }
        Inbound::Unsupported => ctx.emitter.log("debug", "忽略无法识别的 omp ACP 消息"),
    }
}

fn permission_title(params: &Value) -> String {
    let Some(tool) = params.get("toolCall") else {
        return "需要工具执行权限".into();
    };
    if let Some(title) = tool
        .get("title")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    {
        return title.to_string();
    }
    if let Some(kind) = tool
        .get("kind")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    {
        return kind.to_string();
    }
    "需要工具执行权限".into()
}

fn handle_permission_request(id: Value, params: Value, ctx: &TaskContext) {
    let Some(request_id) = json_id_i64(&id) else {
        let _ = ctx.writer.send(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {"code": -32600, "message": "invalid request id"},
        }));
        return;
    };
    let title = permission_title(&params);
    let options = params.get("options").cloned().unwrap_or_else(|| json!([]));
    let (sender, receiver) = oneshot::channel::<Option<String>>();
    ctx.pending_permissions.lock().insert(request_id, sender);
    ctx.emitter.emit(
        "acp://permission",
        json!({
            "threadId": ctx.thread_id,
            "requestId": request_id,
            "title": title,
            "options": options,
        }),
    );
    let writer = ctx.writer.clone();
    let cancel = ctx.cancel.clone();
    tokio::spawn(async move {
        let outcome = match receiver.await {
            Ok(Some(option_id)) => json!({
                "outcome": {
                    "outcome": "selected",
                    "optionId": option_id,
                }
            }),
            Ok(None) => json!({"outcome": {"outcome": "cancelled"}}),
            // 会话已断开或请求已清理，不再向死去/已结束的进程发回包。
            Err(_) => return,
        };
        if cancel.is_cancelled() {
            return;
        }
        let _ = writer.send(json!({
            "jsonrpc": "2.0",
            "id": request_id,
            "result": outcome,
        }));
    });
}

fn apply_chat_out(out: ChatOut, ctx: &TaskContext) {
    match out {
        ChatOut::Delta { content, reasoning } => {
            let (turn_id, checkpoint) = {
                let mut guard = ctx.turn.lock();
                let Some(active) = guard.as_mut() else {
                    return;
                };
                if active.first_token_at.is_none() && (!content.is_empty() || !reasoning.is_empty())
                {
                    active.first_token_at = Some(now_seconds());
                }
                active.content.push_str(&content);
                active.reasoning.push_str(&reasoning);
                let checkpoint = if content.is_empty() && reasoning.is_empty() {
                    None
                } else {
                    active.checkpoint_due().then(|| active.checkpoint_message())
                };
                (active.turn_id.clone(), checkpoint)
            };
            if content.is_empty() && reasoning.is_empty() {
                return;
            }
            ctx.emitter.emit(
                "chat://delta",
                json!({
                    "threadId": ctx.thread_id,
                    "turnId": turn_id,
                    "content": content,
                    "reasoning": reasoning,
                    "toolCalls": [],
                }),
            );
            // An app kill mid-turn must not lose what omp already streamed:
            // the turn only persists at finalize, so checkpoint while it runs.
            persist_checkpoint(ctx, checkpoint);
        }
        ChatOut::Tool {
            call_id,
            name,
            arguments,
            status,
            result,
        } => {
            let (turn_id, call_name, call_arguments, checkpoint) = {
                let mut guard = ctx.turn.lock();
                let Some(active) = guard.as_mut() else {
                    return;
                };
                let mut resolved_name = name.clone();
                let mut resolved_arguments = arguments.clone();
                if let Some(existing) = active.tool_calls.iter_mut().find(|call| call.id == call_id)
                {
                    if !resolved_name.is_empty() {
                        existing.name = resolved_name.clone();
                    }
                    if !resolved_arguments.is_empty() {
                        existing.arguments = resolved_arguments.clone();
                    }
                    if resolved_name.is_empty() {
                        resolved_name = existing.name.clone();
                    }
                    if resolved_arguments.is_empty() {
                        resolved_arguments = existing.arguments.clone();
                    }
                } else {
                    active.tool_calls.push(ToolCall {
                        id: call_id.clone(),
                        name: name.clone(),
                        arguments: arguments.clone(),
                    });
                }
                if status == "done" {
                    let content = result.clone().unwrap_or_default();
                    if let Some(existing) = active
                        .tool_results
                        .iter_mut()
                        .find(|item| item.call_id == call_id)
                    {
                        existing.content = content;
                    } else {
                        active.tool_results.push(ToolResult {
                            call_id: call_id.clone(),
                            content,
                        });
                    }
                }
                // Tool state changes checkpoint unconditionally: in_progress
                // and completed can land inside one throttle window, and the
                // model may then stay silent while the tool runs — a gated
                // write could lose the finished call or its result on a kill.
                let checkpoint = Some(active.checkpoint_message());
                (
                    active.turn_id.clone(),
                    resolved_name,
                    resolved_arguments,
                    checkpoint,
                )
            };
            let mut payload = json!({
                "threadId": ctx.thread_id,
                "turnId": turn_id,
                "call": {
                    "id": call_id,
                    "name": call_name,
                    "arguments": call_arguments,
                },
                "status": status,
            });
            if let Some(result) = result {
                payload["result"] = json!(result.chars().take(4000).collect::<String>());
            }
            ctx.emitter.emit("chat://tool", payload);
            persist_checkpoint(ctx, checkpoint);
        }
        ChatOut::Done { .. } | ChatOut::Ignore => {}
    }
}

/// Writes an in-flight checkpoint, but only while the same turn is still the
/// active one. `stop()`/`fail_active_turn`/`finish_turn` finalize on other
/// tasks; a checkpoint computed before them must not land after and clobber
/// the settled message with a stale `streaming` snapshot. Re-taking the lock
/// for the check and the write keeps them in one critical section: those
/// paths need the same lock to take the active turn and persist the final.
fn persist_checkpoint(ctx: &TaskContext, checkpoint: Option<ChatMessage>) {
    let Some(message) = checkpoint else {
        return;
    };
    // Check and write share one critical section: the finalize paths need
    // this same lock to take the active turn, so they cannot slip in between.
    // The write is a short history flush; the lock orders turn-before-chat
    // everywhere in the crate, so holding it across persist cannot deadlock.
    let guard = ctx.turn.lock();
    if guard
        .as_ref()
        .map(|active| active.turn_id == message.id)
        .unwrap_or(false)
    {
        ctx.emitter.persist_message(&ctx.thread_id, &message);
    }
}

fn finish_turn(ctx: &TaskContext, result: Value) {
    let active = ctx.turn.lock().take();
    ctx.running.store(false, Ordering::SeqCst);
    ctx.pending_permissions.lock().clear();
    let Some(active) = active else {
        return;
    };
    let stop_reason = result
        .get("stopReason")
        .and_then(Value::as_str)
        .unwrap_or("end_turn")
        .to_string();
    let usage = result.get("usage");
    let turn_id = active.turn_id.clone();
    let duration = active.elapsed();
    let message = active.finalize_done(&stop_reason, usage);
    ctx.emitter.persist_message(&ctx.thread_id, &message);
    ctx.emitter.emit(
        "chat://done",
        json!({
            "threadId": ctx.thread_id,
            "turnId": turn_id,
            "message": message,
            "interrupted": stop_reason == "cancelled",
            "duration": duration,
        }),
    );
    ctx.emitter.log(
        "info",
        &format!("omp 回合完成：{turn_id} stop={stop_reason}（{duration:.1}s）"),
    );
}

fn fail_active_turn(ctx: &TaskContext, error: &str) {
    ctx.running.store(false, Ordering::SeqCst);
    let active = ctx.turn.lock().take();
    let Some(active) = active else {
        return;
    };
    let turn_id = active.turn_id.clone();
    let message = active.finalize_error(error);
    ctx.emitter.persist_message(&ctx.thread_id, &message);
    ctx.emitter.emit(
        "chat://error",
        json!({
            "threadId": ctx.thread_id,
            "turnId": turn_id,
            "message": error,
            "assistant": message,
        }),
    );
    ctx.emitter
        .log("error", &format!("omp 回合失败：{turn_id} {error}"));
}

/// 受理回合在会话引导失败时的收尾：与 `fail_active_turn` 同构，但不经过会话
/// 句柄——此时可能根本没有会话。
fn fail_accepted_turn(
    thread_id: &str,
    assistant: ChatMessage,
    error: &str,
    emitter: &Arc<dyn AcpEmitter>,
) {
    let message = ActiveTurn::new(assistant).finalize_error(error);
    emitter.persist_message(thread_id, &message);
    emitter.emit(
        "chat://error",
        json!({
            "threadId": thread_id,
            "turnId": message.id,
            "message": error,
            "assistant": message,
        }),
    );
    emitter.log("error", &format!("omp 回合失败：{} {error}", message.id));
}

/// 引导期间用户按下停止：与运行中取消同语义，按 `cancelled` 收尾
/// （`chat://done` + interrupted），不放行 prompt。
fn finalize_cancelled_turn(thread_id: &str, assistant: ChatMessage, emitter: &Arc<dyn AcpEmitter>) {
    let message = ActiveTurn::new(assistant).finalize_done("cancelled", None);
    emitter.persist_message(thread_id, &message);
    emitter.emit(
        "chat://done",
        json!({
            "threadId": thread_id,
            "turnId": message.id,
            "message": message,
            "interrupted": true,
            "duration": message.seconds.unwrap_or(0.0),
        }),
    );
    emitter.log(
        "info",
        &format!("omp 回合已取消（启动期间）：{}", message.id),
    );
}

fn fail_session(ctx: &TaskContext, reason: &str, kill_pid: Option<u32>, abort_reader: bool) {
    if let Some(pid) = kill_pid {
        kill_process_group(Some(pid));
    }
    let removed = {
        let mut sessions = ctx.sessions.lock();
        let current = sessions.get(&ctx.thread_id).map(|handle| handle.handle_id);
        if current == Some(ctx.handle_id) {
            sessions.remove(&ctx.thread_id)
        } else {
            None
        }
    };
    if let Some(handle) = removed {
        if abort_reader {
            handle.reader.abort();
        }
        handle.cancel.cancel();
    }
    ctx.cancel.cancel();
    ctx.pending.lock().clear();
    ctx.pending_permissions.lock().clear();
    ctx.running.store(false, Ordering::SeqCst);
    let active = ctx.turn.lock().take();
    if let Some(active) = active {
        let turn_id = active.turn_id.clone();
        let message = active.finalize_error(reason);
        ctx.emitter.persist_message(&ctx.thread_id, &message);
        ctx.emitter.emit(
            "chat://error",
            json!({
                "threadId": ctx.thread_id,
                "turnId": turn_id,
                "message": reason,
                "assistant": message,
            }),
        );
        ctx.emitter
            .log("error", &format!("omp 回合失败：{turn_id} {reason}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[derive(Default)]
    struct TestEmitter {
        events: Mutex<Vec<(String, Value)>>,
        logs: Mutex<Vec<String>>,
        persisted: Mutex<Vec<ChatMessage>>,
    }

    impl AcpEmitter for TestEmitter {
        fn emit(&self, event: &str, payload: Value) {
            self.events.lock().push((event.to_string(), payload));
        }

        fn log(&self, level: &str, text: &str) {
            self.logs.lock().push(format!("{level}: {text}"));
        }

        fn append_turn(&self, _thread_id: &str, _user: &ChatMessage, _assistant: &ChatMessage) {}

        fn persist_message(&self, _thread_id: &str, message: &ChatMessage) {
            self.persisted.lock().push(message.clone());
        }
    }

    impl TestEmitter {
        fn named(&self, name: &str) -> Vec<Value> {
            self.events
                .lock()
                .iter()
                .filter(|(event, _)| event == name)
                .map(|(_, payload)| payload.clone())
                .collect()
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("mina-acp-test-{}-{}", name, uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_script(path: &Path, body: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn scripted_session_binary(root: &Path, log: &Path) -> PathBuf {
        let script = root.join("omp");
        let body = format!(
            r#"LOG="{log}"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      case "$line" in
        *'"params":{{"clientCapabilities":{{'*'"protocolVersion":1}}}}'*)
          ;;
        *)
          printf '\173"jsonrpc":"2.0","id":%s,"error":\173"code":-32602,"message":"initialize params missing top-level clientCapabilities"\175\175\n' "$id"
          continue
          ;;
      esac
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1,"agentInfo":{{"name":"scripted","version":"0"}},"authMethods":[],"agentCapabilities":{{}}}}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      printf '%s\n' "$PWD" >> "$LOG"
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"sess-scripted","configOptions":[{{"id":"model","currentValue":"scripted-model"}}]}}}}\n' "$id"
      ;;
  esac
done"#,
            log = log.display()
        );
        write_script(&script, &body);
        script
    }

    const POLICY_DISABLED_MODEL: &str = "magpie/opencode-go/deepseek-v4.1-flash";
    const POLICY_ALLOWED_MODEL: &str = "magpie/mimi/chat-model";
    const POLICY_OTHER_MODEL: &str = "magpie/mimi/other-model";

    fn policy_for_test(magpie_enabled: bool, mimi_models: &[&str]) -> AcpModelPolicy {
        use crate::providers::{ProviderModel, ProviderView};

        let providers = vec![
            ProviderView {
                id: "magpie-id".into(),
                name: "Magpie".into(),
                template: "custom".into(),
                enabled: magpie_enabled,
                models: vec![ProviderModel {
                    id: "opencode-go/deepseek-v4.1-flash".into(),
                    ..Default::default()
                }],
                ..Default::default()
            },
            ProviderView {
                id: "mimi-id".into(),
                name: "本机 MIMI".into(),
                template: "mimi-local".into(),
                enabled: true,
                models: mimi_models
                    .iter()
                    .map(|id| ProviderModel {
                        id: (*id).into(),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            },
        ];
        AcpModelPolicy::from_providers(&providers)
    }

    fn policy_fake_omp(root: &Path) -> PathBuf {
        let script = root.join("omp");
        let log = root.join("stdin.log");
        let args_log = root.join("args.log");
        let observed = root.join("observed.yml");
        let readback_marker = root.join("readback-disabled");
        let body = r#"LOG="__LOG__"
ARGS_LOG="__ARGS_LOG__"
OBSERVED="__OBSERVED__"
READBACK_MARKER="__READBACK_MARKER__"
printf '%s\n' "$*" >> "$ARGS_LOG"
if [ "$1" = "--config" ]; then
  cp "$2" "$OBSERVED"
fi
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$LOG"
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  value=$(printf '%s' "$line" | sed -n 's/.*"value":"\([^"]*\)".*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentCapabilities":{}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"sess-policy-%s","configOptions":[{"id":"model","currentValue":"__DISABLED__","options":[{"value":"__DISABLED__","name":"Disabled"},{"value":"__ALLOWED__","name":"Allowed"},{"value":"__OTHER__","name":"Other"}]}]}}\n' "$id" "$$"
      ;;
    *'"method":"session/set_config_option"'*)
      if [ -f "$READBACK_MARKER" ]; then
        current="__DISABLED__"
      else
        current="$value"
      fi
      printf '{"jsonrpc":"2.0","id":%s,"result":{"configOptions":[{"id":"model","currentValue":"%s","options":[{"value":"__DISABLED__","name":"Disabled"},{"value":"__ALLOWED__","name":"Allowed"},{"value":"__OTHER__","name":"Other"}]}]}}\n' "$id" "$current"
      ;;
    *'"method":"session/prompt"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id"
      ;;
  esac
done"#
            .replace("__LOG__", &log.display().to_string())
            .replace("__ARGS_LOG__", &args_log.display().to_string())
            .replace("__OBSERVED__", &observed.display().to_string())
            .replace("__READBACK_MARKER__", &readback_marker.display().to_string())
            .replace("__DISABLED__", POLICY_DISABLED_MODEL)
            .replace("__ALLOWED__", POLICY_ALLOWED_MODEL)
            .replace("__OTHER__", POLICY_OTHER_MODEL);
        write_script(&script, &body);
        script
    }

    fn overlay_filtering_fake_omp(root: &Path) -> PathBuf {
        let script = root.join("omp");
        let observed = root.join("observed.yml");
        let body = r#"OBSERVED="__OBSERVED__"
if [ "$1" = "--config" ]; then
  config="$2"
  cp "$config" "$OBSERVED"
  allowed=$(sed -n 's/^  - "\(.*\)"$/\1/p' "$config" | tr '\n' ' ')
else
  allowed="__DISABLED__ __ALLOWED__ __OTHER__ "
fi
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentCapabilities":{}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      options=""
      current=""
      for model in __DISABLED__ __ALLOWED__ __OTHER__; do
        for allowed_model in $allowed; do
          if [ "$allowed_model" = "$model" ]; then
            if [ -z "$current" ]; then current="$model"; fi
            item=$(printf '{"value":"%s","name":"%s"}' "$model" "$model")
            if [ -n "$options" ]; then
              options="$options,$item"
            else
              options="$item"
            fi
            break
          fi
        done
      done
      if [ -z "$current" ]; then current="__DISABLED__"; fi
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"sess-overlay-%s","configOptions":[{"id":"model","currentValue":"%s","options":[%s]}]}}\n' "$id" "$$" "$current" "$options"
      ;;
  esac
done"#
            .replace("__OBSERVED__", &observed.display().to_string())
            .replace("__DISABLED__", POLICY_DISABLED_MODEL)
            .replace("__ALLOWED__", POLICY_ALLOWED_MODEL)
            .replace("__OTHER__", POLICY_OTHER_MODEL);
        write_script(&script, &body);
        script
    }

    fn pid_alive(pid: u32) -> bool {
        unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
    }

    async fn wait_pid_dead(pid: u32, limit: Duration) {
        let deadline = tokio::time::Instant::now() + limit;
        while pid_alive(pid) {
            assert!(
                tokio::time::Instant::now() < deadline,
                "omp 子进程 {pid} 仍然存活"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn wait_for_event(
        emitter: &TestEmitter,
        name: &str,
        minimum: usize,
        limit: Duration,
    ) -> Vec<Value> {
        let deadline = tokio::time::Instant::now() + limit;
        loop {
            let events = emitter.named(name);
            if events.len() >= minimum {
                return events;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "等待事件 {name} 超时（已有 {}）",
                events.len()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    #[test]
    fn line_framer_splits_newline_delimited_json_across_chunks() {
        let mut framer = LineFramer::default();
        assert!(framer.push(br#"{"jsonrpc":"2.0","id":1,"#).is_empty());
        let frames = framer.push(
            b"\"result\":{\"ok\":true}}\n\n{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{}}",
        );
        assert_eq!(frames.len(), 1);
        let first = frames[0].as_ref().unwrap();
        assert_eq!(first["id"], 1);
        assert_eq!(first["result"]["ok"], true);
        let tail = framer.finish();
        assert_eq!(tail.len(), 1);
        assert_eq!(tail[0].as_ref().unwrap()["method"], "session/update");

        let mut broken = LineFramer::default();
        let frames = broken.push(b"not json\n");
        assert_eq!(frames.len(), 1);
        assert!(frames[0].is_err());
    }

    #[test]
    fn classify_inbound_distinguishes_response_notification_and_request() {
        let response = json!({"jsonrpc":"2.0","id":9,"result":{"ok":true}});
        match classify_inbound(response.clone()) {
            Inbound::Response { id, message } => {
                assert_eq!(id, 9);
                assert_eq!(message, response);
            }
            other => panic!("expected response, got {other:?}"),
        }
        let notification = json!({
            "jsonrpc":"2.0",
            "method":"session/update",
            "params":{"sessionId":"s-1"},
        });
        match classify_inbound(notification) {
            Inbound::Notification { method, params } => {
                assert_eq!(method, "session/update");
                assert_eq!(params["sessionId"], "s-1");
            }
            other => panic!("expected notification, got {other:?}"),
        }
        let request = json!({
            "jsonrpc":"2.0",
            "id":42,
            "method":"session/request_permission",
            "params":{"options":[]},
        });
        match classify_inbound(request) {
            Inbound::Request { id, method, params } => {
                assert_eq!(id, json!(42));
                assert_eq!(method, "session/request_permission");
                assert_eq!(params["options"], json!([]));
            }
            other => panic!("expected request, got {other:?}"),
        }
    }

    #[test]
    fn translate_update_maps_acp_updates_to_chat_outputs() {
        let cases = vec![
            (
                json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"你好"}}),
                vec![ChatOut::Delta {
                    content: "你好".into(),
                    reasoning: String::new(),
                }],
            ),
            (
                json!({"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"思考"}}),
                vec![ChatOut::Delta {
                    content: String::new(),
                    reasoning: "思考".into(),
                }],
            ),
            (
                json!({"sessionUpdate":"tool_call","toolCallId":"call-1","title":"运行命令","kind":"execute","status":"pending"}),
                vec![ChatOut::Tool {
                    call_id: "call-1".into(),
                    name: "运行命令".into(),
                    arguments: String::new(),
                    status: "running".into(),
                    result: None,
                }],
            ),
            (
                json!({"sessionUpdate":"tool_call","toolCallId":"call-2","kind":"read"}),
                vec![ChatOut::Tool {
                    call_id: "call-2".into(),
                    name: "read".into(),
                    arguments: String::new(),
                    status: "running".into(),
                    result: None,
                }],
            ),
            (
                json!({"sessionUpdate":"tool_call_update","toolCallId":"call-1","status":"completed","content":[{"type":"content","content":{"type":"text","text":"输出"}},{"type":"content","content":{"type":"text","text":"完成"}}]}),
                vec![ChatOut::Tool {
                    call_id: "call-1".into(),
                    name: String::new(),
                    arguments: String::new(),
                    status: "done".into(),
                    result: Some("输出完成".into()),
                }],
            ),
            (
                json!({"sessionUpdate":"tool_call_update","toolCallId":"call-1","status":"in_progress"}),
                vec![ChatOut::Tool {
                    call_id: "call-1".into(),
                    name: String::new(),
                    arguments: String::new(),
                    status: "running".into(),
                    result: None,
                }],
            ),
            (
                json!({"sessionUpdate":"usage_update","size":100,"used":10,"cost":0.1}),
                vec![ChatOut::Ignore],
            ),
            (
                json!({"sessionUpdate":"available_commands_update","availableCommands":[]}),
                vec![ChatOut::Ignore],
            ),
            (
                json!({"sessionUpdate":"session_info_update","title":"标题"}),
                vec![ChatOut::Ignore],
            ),
            (
                json!({"sessionUpdate":"plan","entries":[]}),
                vec![ChatOut::Ignore],
            ),
        ];
        for (update, expected) in cases {
            assert_eq!(translate_update(&update), expected, "update: {update}");
        }
    }

    #[tokio::test]
    async fn permission_mode_can_be_saved_without_omp_binary() {
        let manager = AcpManager::new();
        manager
            .set_permission_mode(
                "thread-without-omp",
                "full",
                Path::new("/tmp"),
                Path::new("/definitely/missing/omp-home"),
            )
            .await
            .unwrap();
        assert_eq!(manager.thread_permission_mode("thread-without-omp"), "full");
    }

    #[tokio::test]
    async fn permission_modes_reconfigure_and_resume_acp_session() {
        let root = temp_dir("permission-modes");
        let log = root.join("protocol.log");
        let script = root.join("omp");
        write_script(
            &script,
            &format!(
                r#"printf 'ARGS:%s\n' "$*" >> "{log}"
while IFS= read -r line; do
  printf 'RPC:%s\n' "$line" >> "{log}"
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1,"agentInfo":{{"name":"scripted","version":"0"}},"agentCapabilities":{{"loadSession":true}}}}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"sess-mode","configOptions":[{{"id":"model","currentValue":"scripted-model"}}]}}}}\n' "$id"
      printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"sess-mode","update":{{"sessionUpdate":"available_commands_update","availableCommands":[{{"name":"auto-approval"}}]}}}}}}\n'
      ;;
    *'"method":"session/resume"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
      printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"sess-mode","update":{{"sessionUpdate":"available_commands_update","availableCommands":[{{"name":"auto-approval"}}]}}}}}}\n'
      ;;
  esac
done"#,
                log = log.display()
            ),
        );
        let extension = root
            .join("omp-auto-approval-home/.omp/plugins/node_modules/omp-auto-approval/index.ts");
        std::fs::create_dir_all(extension.parent().unwrap()).unwrap();
        std::fs::write(&extension, "export default function () {}\n").unwrap();
        let cwd = root.join("cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        let manager = AcpManager::with_binary(script).with_support_dir(root.clone());
        let collector = Arc::new(TestEmitter::default());
        let emitter: Arc<dyn AcpEmitter> = collector.clone();

        let first = manager
            .ensure_session_with_mode(
                "thread-mode",
                &cwd,
                &root,
                emitter.clone(),
                None,
                None,
                "ask",
            )
            .await
            .unwrap();
        manager
            .set_permission_mode("thread-mode", "auto", &cwd, &root)
            .await
            .unwrap();
        let automatic = manager
            .ensure_session_with_mode(
                "thread-mode",
                &cwd,
                &root,
                emitter.clone(),
                None,
                None,
                "auto",
            )
            .await
            .unwrap();
        assert_eq!(automatic.session_id, first.session_id);
        assert_eq!(automatic.permission_mode, "auto");

        manager
            .set_permission_mode("thread-mode", "full", &cwd, &root)
            .await
            .unwrap();
        let full = manager
            .ensure_session_with_mode(
                "thread-mode",
                &cwd,
                &root,
                emitter.clone(),
                None,
                None,
                "full",
            )
            .await
            .unwrap();
        assert_eq!(full.session_id, first.session_id);
        assert_eq!(full.model, "scripted-model");
        assert_eq!(full.permission_mode, "full");
        manager.stop("thread-mode", emitter).unwrap();

        let protocol = std::fs::read_to_string(&log).unwrap();
        assert!(protocol.contains("ARGS:acp --approval-mode always-ask"));
        assert!(protocol.contains("ARGS:acp --approval-mode yolo --config"));
        assert!(protocol.contains("session/resume"));
        let config: Value =
            serde_json::from_slice(&std::fs::read(root.join("auto-approval/config.json")).unwrap())
                .unwrap();
        assert_eq!(config["mode"], "auto");
        assert!(config["classifierModel"].is_null());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn failed_resume_clears_state_and_next_attempt_uses_new_session() {
        let root = temp_dir("resume-fallback");
        let script = root.join("omp");
        write_script(
            &script,
            r#"LOG="$(dirname "$0")/protocol.log"
while IFS= read -r line; do
  printf 'RPC:%s\n' "$line" >> "$LOG"
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentInfo":{"name":"scripted","version":"0"},"agentCapabilities":{"loadSession":true}}}\n' "$id"
      ;;
    *'"method":"session/resume"'*)
      printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32000,"message":"resume unavailable"}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"sess-new","configOptions":[{"id":"model","currentValue":"scripted-model"}]}}\n' "$id"
      ;;
  esac
done"#,
        );
        let cwd = root.join("cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        let manager = AcpManager::with_binary(script);
        let collector = Arc::new(TestEmitter::default());
        let emitter: Arc<dyn AcpEmitter> = collector.clone();
        manager.resumable_sessions.lock().insert(
            "thread-resume-fallback".into(),
            ResumableSession {
                session_id: "sess-old".into(),
                model: "old-model".into(),
                cwd: cwd.clone(),
            },
        );

        let first = manager
            .ensure_session_with_mode(
                "thread-resume-fallback",
                &cwd,
                &root,
                emitter.clone(),
                None,
                None,
                "full",
            )
            .await;
        assert!(first.is_err());
        assert!(!manager
            .resumable_sessions
            .lock()
            .contains_key("thread-resume-fallback"));

        let second = manager
            .ensure_session_with_mode(
                "thread-resume-fallback",
                &cwd,
                &root,
                emitter.clone(),
                None,
                None,
                "full",
            )
            .await
            .unwrap();
        assert_eq!(second.session_id, "sess-new");
        assert_eq!(second.model, "scripted-model");
        manager.stop("thread-resume-fallback", emitter).unwrap();
        let protocol = std::fs::read_to_string(root.join("protocol.log")).unwrap();
        assert_eq!(protocol.matches("session/resume").count(), 1);
        assert_eq!(protocol.matches("session/new").count(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn auto_mode_fails_closed_when_extension_is_not_reported() {
        let root = temp_dir("auto-unloaded");
        let script = scripted_session_binary(&root, &root.join("stdin.log"));
        let extension = root
            .join("omp-auto-approval-home/.omp/plugins/node_modules/omp-auto-approval/index.ts");
        std::fs::create_dir_all(extension.parent().unwrap()).unwrap();
        std::fs::write(&extension, "export default function () {}\n").unwrap();
        let cwd = root.join("cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        let manager = AcpManager::with_binary(script).with_support_dir(root.clone());
        let collector = Arc::new(TestEmitter::default());
        let emitter: Arc<dyn AcpEmitter> = collector.clone();

        let error = manager
            .ensure_session_with_mode(
                "thread-auto-unloaded",
                &cwd,
                &root,
                emitter,
                None,
                None,
                "auto",
            )
            .await
            .err()
            .expect("auto mode must fail closed");
        assert!(error.contains("未生效"), "{error}");
        assert!(manager.sessions.lock().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn permission_request_emits_event_and_responds_through_stdin() {
        let root = temp_dir("permission");
        let log = root.join("stdin.log");
        let script = root.join("omp");
        let body = format!(
            r#"LOG="{log}"
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$LOG"
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      case "$line" in
        *'"params":{{"clientCapabilities":{{'*'"protocolVersion":1}}}}'*)
          ;;
        *)
          printf '\173"jsonrpc":"2.0","id":%s,"error":\173"code":-32602,"message":"initialize params missing top-level clientCapabilities"\175\175\n' "$id"
          continue
          ;;
      esac
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1,"agentInfo":{{"name":"scripted","version":"0"}},"authMethods":[],"agentCapabilities":{{}}}}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"sess-test","configOptions":[{{"id":"model","currentValue":"scripted-model"}}]}}}}\n' "$id"
      printf '{{"jsonrpc":"2.0","id":77,"method":"session/request_permission","params":{{"sessionId":"sess-test","toolCall":{{"toolCallId":"t1","title":"Run tests","kind":"execute"}},"options":[{{"optionId":"allow","name":"Allow","kind":"allow_once"}},{{"optionId":"reject","name":"Reject","kind":"reject_once"}}]}}}}\n'
      printf '{{"jsonrpc":"2.0","id":78,"method":"session/request_permission","params":{{"sessionId":"sess-test","toolCall":{{"toolCallId":"t2","title":"Edit file","kind":"edit"}},"options":[{{"optionId":"yes","name":"Yes","kind":"allow_once"}}]}}}}\n'
      ;;
  esac
done"#,
            log = log.display()
        );
        write_script(&script, &body);
        let cwd = root.join("cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        let manager = AcpManager::with_binary(script);
        let collector = Arc::new(TestEmitter::default());
        let emitter: Arc<dyn AcpEmitter> = collector.clone();
        let client = manager
            .ensure_session("thread-perm", &cwd, &root, emitter.clone(), None, None)
            .await
            .unwrap();
        assert_eq!(client.model, "scripted-model");

        let events =
            wait_for_event(&collector, "acp://permission", 2, Duration::from_secs(5)).await;
        let first = events
            .iter()
            .find(|payload| payload["requestId"] == 77)
            .expect("first permission event");
        assert_eq!(first["threadId"], "thread-perm");
        assert_eq!(first["title"], "Run tests");
        assert_eq!(first["options"][0]["optionId"], "allow");
        let second = events
            .iter()
            .find(|payload| payload["requestId"] == 78)
            .expect("second permission event");
        assert_eq!(second["title"], "Edit file");

        manager
            .respond_permission("thread-perm", 77, Some("allow".into()))
            .unwrap();
        manager.respond_permission("thread-perm", 78, None).unwrap();

        let mut selected = false;
        let mut cancelled = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline {
            if let Ok(text) = std::fs::read_to_string(&log) {
                for line in text.lines() {
                    let Ok(value) = serde_json::from_str::<Value>(line) else {
                        continue;
                    };
                    match value.get("id").and_then(Value::as_i64) {
                        Some(77)
                            if value
                                .pointer("/result/outcome/outcome")
                                .and_then(Value::as_str)
                                == Some("selected")
                                && value
                                    .pointer("/result/outcome/optionId")
                                    .and_then(Value::as_str)
                                    == Some("allow") =>
                        {
                            selected = true;
                        }
                        Some(78)
                            if value
                                .pointer("/result/outcome/outcome")
                                .and_then(Value::as_str)
                                == Some("cancelled") =>
                        {
                            cancelled = true;
                        }
                        _ => {}
                    }
                }
            }
            if selected && cancelled {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        manager.stop("thread-perm", emitter.clone()).unwrap();
        assert!(selected, "selected permission response not observed");
        assert!(cancelled, "cancelled permission response not observed");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn image_content_block_sniffs_content_and_rejects_unknown_bytes() {
        let root = temp_dir("image-block");
        let png = root.join("shot.png");
        std::fs::write(&png, b"\x89PNG\r\n\x1a\nfake-png").unwrap();
        let block = image_content_block(&png).unwrap();
        assert_eq!(block["type"], "image");
        assert_eq!(block["mimeType"], "image/png");
        assert_eq!(
            block["data"],
            base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\nfake-png")
        );
        // MIME 由魔数判定：扩展名写错也按内容推断。
        let mislabeled = root.join("photo.xyz");
        std::fs::write(&mislabeled, b"\x89PNG\r\n\x1a\nfake-png").unwrap();
        assert_eq!(
            image_content_block(&mislabeled).unwrap()["mimeType"],
            "image/png"
        );
        let webp = root.join("clip.webp");
        std::fs::write(&webp, b"RIFF\x00\x00\x00\x00WEBPVP8 ").unwrap();
        assert_eq!(
            image_content_block(&webp).unwrap()["mimeType"],
            "image/webp"
        );
        let txt = root.join("notes.txt");
        std::fs::write(&txt, b"hi").unwrap();
        assert!(image_content_block(&txt).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn send_prompt_assembles_image_blocks_and_skips_bad_attachments() {
        let root = temp_dir("prompt-images");
        let script = root.join("omp");
        write_script(
            &script,
            r#"while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      case "$line" in
        *'"params":{"clientCapabilities":{'*'"protocolVersion":1}}'*)
          ;;
        *)
          printf '\173"jsonrpc":"2.0","id":%s,"error":\173"code":-32602,"message":"initialize params missing top-level clientCapabilities"\175\175\n' "$id"
          continue
          ;;
      esac
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentInfo":{"name":"scripted","version":"0"},"authMethods":[],"agentCapabilities":{}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"sess-img","configOptions":[{"id":"model","currentValue":"scripted-model"}]}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      printf '%s\n' "$line" >> prompt.jsonl
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"sess-img","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"ok"}}}}\n'
      printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn","usage":{"inputTokens":1,"outputTokens":1}}}\n' "$id"
      ;;
  esac
done"#,
        );
        let png = root.join("shot.png");
        std::fs::write(&png, b"\x89PNG\r\n\x1a\nreal").unwrap();
        let bad = root.join("notes.txt");
        std::fs::write(&bad, b"not an image").unwrap();
        let manager = Arc::new(AcpManager::with_binary(script));
        let collector = Arc::new(TestEmitter::default());
        let emitter: Arc<dyn AcpEmitter> = collector.clone();
        let receipt = manager
            .clone()
            .send_prompt(
                PromptRequest {
                    thread_id: "thread-img".into(),
                    workspace_id: Some("ws".into()),
                    persona_id: None,
                    title: None,
                    model: None,
                    text: String::new(),
                    images: vec![png.display().to_string(), bad.display().to_string()],
                    files: Vec::new(),
                    cwd: root.clone(),
                    home: root.clone(),
                },
                emitter.clone(),
            )
            .await
            .unwrap();
        // 纯图片回合：用户消息带附件路径，气泡缩略图与历史重载不丢图。
        let starts = collector.named("chat://start");
        assert_eq!(starts.len(), 1);
        assert_eq!(
            starts[0]["user"]["userImagePaths"],
            json!([png.display().to_string(), bad.display().to_string()])
        );
        wait_for_event(&collector, "chat://done", 1, Duration::from_secs(5))
            .await
            .remove(0);
        // 坏附件跳过但不中断回合；prompt 里只有 PNG 的 image 块。
        let logged = collector.logs.lock().clone();
        assert!(logged.iter().any(|line| line.contains("不支持的附件格式")));
        let prompt_line = std::fs::read_to_string(root.join("prompt.jsonl")).unwrap();
        assert!(prompt_line.contains("\"type\":\"image\""));
        assert!(prompt_line.contains("\"mimeType\":\"image/png\""));
        assert!(!prompt_line.contains("notes.txt"));
        assert_eq!(receipt.user.content, "");
        manager.stop("thread-img", emitter).unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn send_prompt_maps_updates_and_persists_tool_turns() {
        let root = temp_dir("prompt");
        let script = root.join("omp");
        write_script(
            &script,
            r#"while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      case "$line" in
        *'"params":{"clientCapabilities":{'*'"protocolVersion":1}}'*)
          ;;
        *)
          printf '\173"jsonrpc":"2.0","id":%s,"error":\173"code":-32602,"message":"initialize params missing top-level clientCapabilities"\175\175\n' "$id"
          continue
          ;;
      esac
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentInfo":{"name":"scripted","version":"0"},"authMethods":[],"agentCapabilities":{}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"sess-prompt","configOptions":[{"id":"model","currentValue":"scripted-model"}]}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"sess-prompt","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Hel"}}}}\n'
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"sess-prompt","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"lo"}}}}\n'
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"sess-prompt","update":{"sessionUpdate":"tool_call","toolCallId":"call-1","title":"Run","kind":"execute","status":"in_progress"}}}\n'
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"sess-prompt","update":{"sessionUpdate":"tool_call_update","toolCallId":"call-1","status":"completed","content":[{"type":"content","content":{"type":"text","text":"ok"}}]}}}\n'
      printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn","usage":{"inputTokens":3,"outputTokens":5}}}\n' "$id"
      ;;
  esac
done"#,
        );
        let cwd = root.join("cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        let manager = Arc::new(AcpManager::with_binary(script));
        let collector = Arc::new(TestEmitter::default());
        let emitter: Arc<dyn AcpEmitter> = collector.clone();
        let receipt = manager
            .clone()
            .send_prompt(
                PromptRequest {
                    thread_id: "thread-prompt".into(),
                    workspace_id: Some("ws".into()),
                    persona_id: None,
                    title: Some("Prompt".into()),
                    model: None,
                    text: "hello omp".into(),
                    images: Vec::new(),
                    files: Vec::new(),
                    cwd,
                    home: root.clone(),
                },
                emitter.clone(),
            )
            .await
            .unwrap();
        assert_eq!(receipt.thread_id, "thread-prompt");
        assert_eq!(receipt.user.content, "hello omp");
        // 受理时会话未就绪：receipt 里的模型是占位值，真实模型由 done 消息携带。
        assert_eq!(receipt.assistant.model.as_deref(), Some("omp"));
        let done = wait_for_event(&collector, "chat://done", 1, Duration::from_secs(5))
            .await
            .remove(0);
        assert_eq!(done["turnId"], receipt.turn_id);
        assert_eq!(done["interrupted"], false);
        let message = &done["message"];
        assert_eq!(message["id"], receipt.turn_id);
        assert_eq!(message["content"], "Hello");
        assert_eq!(message["model"], "scripted-model");
        assert_eq!(message["finishReason"], "end_turn");
        assert_eq!(message["promptTokens"], 3);
        assert_eq!(message["completionTokens"], 5);
        assert_eq!(message["streaming"], false);
        assert_eq!(message["toolCalls"][0]["id"], "call-1");
        assert_eq!(message["toolCalls"][0]["name"], "Run");
        assert_eq!(message["toolResults"][0]["callId"], "call-1");
        assert_eq!(message["toolResults"][0]["content"], "ok");
        let starts = collector.named("chat://start");
        assert_eq!(starts.len(), 1);
        assert_eq!(starts[0]["engine"], "omp");
        // 受理即上屏：start 携带占位模型，真实模型在 run_bootstrap 回填后随 done 下发。
        assert_eq!(starts[0]["model"], "omp");
        let deltas = collector.named("chat://delta");
        let streamed: String = deltas
            .iter()
            .filter_map(|payload| payload["content"].as_str())
            .collect();
        assert_eq!(streamed, "Hello");
        let tools = collector.named("chat://tool");
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0]["status"], "running");
        assert_eq!(tools[0]["call"]["name"], "Run");
        assert_eq!(tools[1]["status"], "done");
        assert_eq!(tools[1]["call"]["id"], "call-1");
        assert_eq!(tools[1]["result"], "ok");
        let persisted = collector.persisted.lock();
        // 流式期间先落一次检查点（streaming 仍为 true，重启后标 interrupted），
        // 回合结束再落终态消息。
        assert!(persisted.len() >= 2);
        assert_eq!(persisted[0].id, receipt.turn_id);
        assert!(persisted[0].streaming);
        assert_eq!(persisted[0].content, "Hel");
        let last = persisted.last().unwrap();
        assert!(!last.streaming);
        assert_eq!(last.content, "Hello");
        // 工具状态变更不受节流：工具执行期间模型可能长时间没有 delta，
        // 已完成的调用与结果必须在盘上。
        let tool_checkpoint = persisted
            .iter()
            .rev()
            .skip(1)
            .find(|message| !message.tool_calls.is_empty() && !message.tool_results.is_empty())
            .expect("tool checkpoint");
        assert!(tool_checkpoint.streaming);
        assert_eq!(tool_checkpoint.tool_calls[0].id, "call-1");
        assert_eq!(tool_checkpoint.tool_results[0].content, "ok");
        drop(persisted);
        manager.stop("thread-prompt", emitter).unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn send_prompt_closes_turn_when_session_bootstrap_fails() {
        let root = temp_dir("bootstrap-fail");
        let script = root.join("omp");
        // 子进程立即退出：reader 检测到输出关闭即终结握手，验证已受理回合按
        // 错误收尾、忙碌位复位后同线程还能再受理。
        write_script(&script, "exit 0");
        let cwd = root.join("cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        let manager = Arc::new(AcpManager::with_binary(script));
        let collector = Arc::new(TestEmitter::default());
        let emitter: Arc<dyn AcpEmitter> = collector.clone();
        let receipt = manager
            .clone()
            .send_prompt(
                PromptRequest {
                    thread_id: "thread-fail".into(),
                    workspace_id: Some("ws".into()),
                    persona_id: None,
                    title: None,
                    model: None,
                    text: "hello".into(),
                    images: Vec::new(),
                    files: Vec::new(),
                    cwd: cwd.clone(),
                    home: root.clone(),
                },
                emitter.clone(),
            )
            .await
            .expect("accept must not wait for the session");
        assert_eq!(receipt.user.content, "hello");
        let error = wait_for_event(&collector, "chat://error", 1, Duration::from_secs(5))
            .await
            .remove(0);
        assert_eq!(error["turnId"], receipt.turn_id);
        manager
            .clone()
            .send_prompt(
                PromptRequest {
                    thread_id: "thread-fail".into(),
                    workspace_id: Some("ws".into()),
                    persona_id: None,
                    title: None,
                    model: None,
                    text: "again".into(),
                    images: Vec::new(),
                    files: Vec::new(),
                    cwd,
                    home: root.clone(),
                },
                emitter.clone(),
            )
            .await
            .expect("busy flag released after bootstrap failure");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn send_prompt_rejects_second_turn_while_bootstrapping() {
        let root = temp_dir("bootstrap-busy");
        let script = root.join("omp");
        // initialize 响应延迟 1 秒，制造确定的引导窗口让第二次发送必被拒绝。
        write_script(
            &script,
            r#"while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      case "$line" in
        *'"params":{"clientCapabilities":{'*'"protocolVersion":1}}'*)
          ;;
        *)
          printf '\173"jsonrpc":"2.0","id":%s,"error":\173"code":-32602,"message":"initialize params missing top-level clientCapabilities"\175\175\n' "$id"
          continue
          ;;
      esac
      sleep 1
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentInfo":{"name":"scripted","version":"0"},"authMethods":[],"agentCapabilities":{}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"sess-busy","configOptions":[{"id":"model","currentValue":"scripted-model"}]}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id"
      ;;
  esac
done"#,
        );
        let cwd = root.join("cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        let manager = Arc::new(AcpManager::with_binary(script));
        let collector = Arc::new(TestEmitter::default());
        let emitter: Arc<dyn AcpEmitter> = collector.clone();
        let request = |text: &str| PromptRequest {
            thread_id: "thread-busy".into(),
            workspace_id: Some("ws".into()),
            persona_id: None,
            title: None,
            model: None,
            text: text.into(),
            images: Vec::new(),
            files: Vec::new(),
            cwd: cwd.clone(),
            home: root.clone(),
        };
        let first = manager
            .clone()
            .send_prompt(request("first"), emitter.clone())
            .await
            .unwrap();
        let second = manager
            .clone()
            .send_prompt(request("second"), emitter.clone())
            .await;
        assert!(
            second.is_err(),
            "second send must be rejected while the first turn bootstraps"
        );
        let done = wait_for_event(&collector, "chat://done", 1, Duration::from_secs(5))
            .await
            .remove(0);
        assert_eq!(done["turnId"], first.turn_id);
        assert_eq!(done["interrupted"], false);
        manager.stop("thread-busy", emitter).unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn send_prompt_cancelled_during_bootstrap_is_interrupted() {
        let root = temp_dir("bootstrap-cancel");
        let marker = root.join("prompt-sent.log");
        let script = root.join("omp");
        // session/new 延迟 2.5 秒：取消必须在握手结束前就收尾回合（done 在
        // 1 秒内到达），且不会放行 prompt、不留会话。
        write_script(
            &script,
            &format!(
                r#"while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      case "$line" in
        *'"params":{{"clientCapabilities":{{'*'"protocolVersion":1}}}}'*)
          ;;
        *)
          printf '\173"jsonrpc":"2.0","id":%s,"error":\173"code":-32602,"message":"initialize params missing top-level clientCapabilities"\175\175\n' "$id"
          continue
          ;;
      esac
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1,"agentInfo":{{"name":"scripted","version":"0"}},"authMethods":[],"agentCapabilities":{{}}}}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      sleep 2.5
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"sess-cancel","configOptions":[{{"id":"model","currentValue":"scripted-model"}}]}}}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      printf 'prompt\n' >> "{}"
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id"
      ;;
  esac
done"#,
                marker.display()
            ),
        );
        let cwd = root.join("cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        let manager = Arc::new(AcpManager::with_binary(script));
        let collector = Arc::new(TestEmitter::default());
        let emitter: Arc<dyn AcpEmitter> = collector.clone();
        let receipt = manager
            .clone()
            .send_prompt(
                PromptRequest {
                    thread_id: "thread-cancel".into(),
                    workspace_id: Some("ws".into()),
                    persona_id: None,
                    title: None,
                    model: None,
                    text: "hello".into(),
                    images: Vec::new(),
                    files: Vec::new(),
                    cwd,
                    home: root.clone(),
                },
                emitter.clone(),
            )
            .await
            .unwrap();
        // 引导期间按下停止：握手与令牌竞速，回合立即按 interrupted 收尾，
        // 不等 session/new 的 2.5 秒延迟（等待上限 1 秒即断言）。
        manager.cancel("thread-cancel").unwrap();
        let done = wait_for_event(&collector, "chat://done", 1, Duration::from_secs(1))
            .await
            .remove(0);
        assert_eq!(done["turnId"], receipt.turn_id);
        assert_eq!(done["interrupted"], true);
        // 等过握手延迟：prompt 未派发、没有会话残留。
        tokio::time::sleep(Duration::from_millis(2700)).await;
        assert!(
            !marker.exists(),
            "prompt must not be dispatched after cancel during bootstrap"
        );
        assert!(
            manager.sessions.lock().is_empty(),
            "cancelled bootstrap must not leave a session behind"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 引导窗口内的脚本：session/new 延迟指定秒数并记录 prompt 是否被派发。
    fn delayed_bootstrap_script(root: &Path, marker: &Path, delay: &str) -> PathBuf {
        let script = root.join("omp");
        write_script(
            &script,
            &format!(
                r#"while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      case "$line" in
        *'"params":{{"clientCapabilities":{{'*'"protocolVersion":1}}}}'*)
          ;;
        *)
          printf '\173"jsonrpc":"2.0","id":%s,"error":\173"code":-32602,"message":"initialize params missing top-level clientCapabilities"\175\175\n' "$id"
          continue
          ;;
      esac
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1,"agentInfo":{{"name":"scripted","version":"0"}},"authMethods":[],"agentCapabilities":{{}}}}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      sleep {delay}
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"sess-delayed","configOptions":[{{"id":"model","currentValue":"scripted-model"}}]}}}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      printf 'prompt\n' >> "{marker}"
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id"
      ;;
  esac
done"#,
                marker = marker.display(),
                delay = delay
            ),
        );
        script
    }

    #[tokio::test]
    async fn stop_during_bootstrap_closes_turn_without_orphan_session() {
        let root = temp_dir("bootstrap-stop");
        let marker = root.join("prompt-sent.log");
        let script = delayed_bootstrap_script(&root, &marker, "3");
        let cwd = root.join("cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        let manager = Arc::new(AcpManager::with_binary(script));
        let collector = Arc::new(TestEmitter::default());
        let emitter: Arc<dyn AcpEmitter> = collector.clone();
        let receipt = manager
            .clone()
            .send_prompt(
                PromptRequest {
                    thread_id: "thread-stop".into(),
                    workspace_id: Some("ws".into()),
                    persona_id: None,
                    title: None,
                    model: None,
                    text: "hello".into(),
                    images: Vec::new(),
                    files: Vec::new(),
                    cwd,
                    home: root.clone(),
                },
                emitter.clone(),
            )
            .await
            .unwrap();
        // 引导期间按停止：终态由 stop 发射（已上屏的流式回合不能悬空），
        // 引导任务看到记录被接管后静默中止。
        manager.stop("thread-stop", emitter.clone()).unwrap();
        let error = wait_for_event(&collector, "chat://error", 1, Duration::from_secs(2))
            .await
            .remove(0);
        assert_eq!(error["turnId"], receipt.turn_id);
        assert_eq!(error["message"], "已停止 omp 会话");
        // 等过握手延迟：prompt 未派发、无孤儿子进程会话、无重复终态。
        tokio::time::sleep(Duration::from_millis(3300)).await;
        assert!(
            !marker.exists(),
            "prompt must not be dispatched after stop during bootstrap"
        );
        assert!(
            manager.sessions.lock().is_empty(),
            "stopped bootstrap must not leave an orphan session"
        );
        assert!(
            collector.named("chat://done").is_empty(),
            "bootstrap task must stay silent after stop took the record"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn stop_silent_during_bootstrap_aborts_without_events() {
        let root = temp_dir("bootstrap-delete");
        let marker = root.join("prompt-sent.log");
        let script = delayed_bootstrap_script(&root, &marker, "3");
        let cwd = root.join("cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        let manager = Arc::new(AcpManager::with_binary(script));
        let collector = Arc::new(TestEmitter::default());
        let emitter: Arc<dyn AcpEmitter> = collector.clone();
        manager
            .clone()
            .send_prompt(
                PromptRequest {
                    thread_id: "thread-delete-bootstrap".into(),
                    workspace_id: Some("ws".into()),
                    persona_id: None,
                    title: None,
                    model: None,
                    text: "hello".into(),
                    images: Vec::new(),
                    files: Vec::new(),
                    cwd,
                    home: root.clone(),
                },
                emitter.clone(),
            )
            .await
            .unwrap();
        // 删除对话（delete_chat 路径）：静默接管引导记录，不留任何终态事件
        // 给已不存在的线程，也不留下孤儿子进程。
        manager.stop_silent("thread-delete-bootstrap");
        tokio::time::sleep(Duration::from_millis(3300)).await;
        assert!(
            !marker.exists(),
            "prompt must not be dispatched after silent stop during bootstrap"
        );
        assert!(
            manager.sessions.lock().is_empty(),
            "silent stop must not leave an orphan session"
        );
        assert!(collector.named("chat://error").is_empty());
        assert!(collector.named("chat://done").is_empty());
        assert_eq!(collector.named("chat://start").len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn workspace_switch_teardown_keeps_accept_busy_held() {
        let root = temp_dir("bootstrap-cwd");
        let marker = root.join("prompt-sent.log");
        let script = delayed_bootstrap_script(&root, &marker, "2");
        let cwd_a = root.join("ws-a");
        let cwd_b = root.join("ws-b");
        std::fs::create_dir_all(&cwd_a).unwrap();
        std::fs::create_dir_all(&cwd_b).unwrap();
        let manager = Arc::new(AcpManager::with_binary(script));
        let collector = Arc::new(TestEmitter::default());
        let emitter: Arc<dyn AcpEmitter> = collector.clone();
        let request = |cwd: PathBuf, text: &str| PromptRequest {
            thread_id: "thread-cwd".into(),
            workspace_id: Some("ws".into()),
            persona_id: None,
            title: None,
            model: None,
            text: text.into(),
            images: Vec::new(),
            files: Vec::new(),
            cwd,
            home: root.clone(),
        };
        // 先建立旧工作区的会话，模拟「已有会话后切工作区再发消息」。
        manager
            .ensure_session("thread-cwd", &cwd_a, &root, emitter.clone(), None, None)
            .await
            .unwrap();
        assert_eq!(
            manager.session_cwd("thread-cwd").as_deref(),
            Some(cwd_a.as_path())
        );
        let first = manager
            .clone()
            .send_prompt(request(cwd_b.clone(), "first"), emitter.clone())
            .await
            .unwrap();
        // 引导会 teardown 旧会话，但受理位住在 TurnRecord（每回合独立 Arc）：
        // 握手延迟窗口内第二次发送必须仍被拒绝。
        let second = manager
            .clone()
            .send_prompt(request(cwd_b.clone(), "second"), emitter.clone())
            .await;
        assert!(
            second.is_err(),
            "second send must be rejected while teardown/spawn is in flight"
        );
        let done = wait_for_event(&collector, "chat://done", 1, Duration::from_secs(6))
            .await
            .remove(0);
        assert_eq!(done["turnId"], first.turn_id);
        // 回合终了后忙碌位复位：第三次发送可以受理（复用新工作区的会话）。
        let third = manager
            .clone()
            .send_prompt(request(cwd_b, "third"), emitter.clone())
            .await;
        assert!(
            third.is_ok(),
            "send must be accepted after the turn finished"
        );
        manager.stop("thread-cwd", emitter).unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn switching_workspace_restarts_omp_session_in_new_cwd() {
        let root = temp_dir("switch-cwd");
        let log = root.join("cwd.log");
        let script = scripted_session_binary(&root, &log);
        let cwd_a = root.join("workspace-a");
        let cwd_b = root.join("workspace-b");
        std::fs::create_dir_all(&cwd_a).unwrap();
        std::fs::create_dir_all(&cwd_b).unwrap();
        let manager = AcpManager::with_binary(script);
        let collector = Arc::new(TestEmitter::default());
        let emitter: Arc<dyn AcpEmitter> = collector.clone();

        manager
            .ensure_session("thread-switch", &cwd_a, &root, emitter.clone(), None, None)
            .await
            .unwrap();
        let first_pid = manager
            .sessions
            .lock()
            .get("thread-switch")
            .and_then(|handle| handle.pid)
            .expect("first scripted omp pid");
        assert_eq!(
            manager.session_cwd("thread-switch").as_deref(),
            Some(cwd_a.as_path())
        );

        manager
            .ensure_session("thread-switch", &cwd_b, &root, emitter, None, None)
            .await
            .unwrap();
        wait_pid_dead(first_pid, Duration::from_secs(5)).await;
        assert_eq!(
            manager.session_cwd("thread-switch").as_deref(),
            Some(cwd_b.as_path())
        );
        let second_pid = manager
            .sessions
            .lock()
            .get("thread-switch")
            .and_then(|handle| handle.pid)
            .expect("second scripted omp pid");
        assert_ne!(first_pid, second_pid);
        // 每个子进程只在 session/new 时记录一次自己的 cwd。
        let cwds: Vec<String> = std::fs::read_to_string(&log)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
        assert_eq!(
            cwds,
            vec![
                cwd_a.canonicalize().unwrap().display().to_string(),
                cwd_b.canonicalize().unwrap().display().to_string()
            ]
        );
        manager.stop_silent("thread-switch");
        wait_pid_dead(second_pid, Duration::from_secs(5)).await;
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn deleting_thread_stops_its_omp_session_silently() {
        let root = temp_dir("delete-stop");
        let log = root.join("cwd.log");
        let script = scripted_session_binary(&root, &log);
        let cwd = root.join("workspace");
        std::fs::create_dir_all(&cwd).unwrap();
        let manager = AcpManager::with_binary(script);
        let collector = Arc::new(TestEmitter::default());
        let emitter: Arc<dyn AcpEmitter> = collector.clone();
        manager
            .ensure_session("thread-delete", &cwd, &root, emitter, None, None)
            .await
            .unwrap();
        let pid = manager
            .sessions
            .lock()
            .get("thread-delete")
            .and_then(|handle| handle.pid)
            .expect("scripted omp pid");

        // delete_chat 调用的单元：线程删除时静默停止会话。
        manager.stop_silent("thread-delete");

        assert!(manager.sessions.lock().get("thread-delete").is_none());
        assert_eq!(manager.session_cwd("thread-delete"), None);
        wait_pid_dead(pid, Duration::from_secs(5)).await;
        assert!(collector.named("chat://error").is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn send_prompt_inlines_text_attachments_and_persists_user_files() {
        let root = temp_dir("files");
        let note = root.join("paste-1.rs");
        std::fs::write(&note, "fn hi() {}").unwrap();
        let script = root.join("omp");
        write_script(
            &script,
            &format!(
                r#"while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      case "$line" in
        *'"params":{{"clientCapabilities":{{'*'"protocolVersion":1}}}}'*)
          ;;
        *)
          printf '\173"jsonrpc":"2.0","id":%s,"error":\173"code":-32602,"message":"initialize params missing top-level clientCapabilities"\175\175\n' "$id"
          continue
          ;;
      esac
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1,"agentInfo":{{"name":"scripted","version":"0"}},"authMethods":[],"agentCapabilities":{{}}}}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"sess-files","configOptions":[{{"id":"model","currentValue":"scripted-model"}}]}}}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      printf '%s\n' "$line" > "{}/prompt.jsonl"
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id"
      ;;
  esac
done"#,
                root.display()
            ),
        );
        let manager = Arc::new(AcpManager::with_binary(script));
        let collector = Arc::new(TestEmitter::default());
        let emitter: Arc<dyn AcpEmitter> = collector.clone();
        let attachment = UserAttachment {
            path: note.display().to_string(),
            name: "hello.rs".into(),
        };
        let receipt = manager
            .clone()
            .send_prompt(
                PromptRequest {
                    thread_id: "thread-files".into(),
                    workspace_id: None,
                    persona_id: None,
                    title: None,
                    model: None,
                    text: String::new(),
                    images: Vec::new(),
                    files: vec![attachment.clone()],
                    cwd: root.clone(),
                    home: root.clone(),
                },
                emitter.clone(),
            )
            .await
            .unwrap();
        assert_eq!(receipt.user.user_files, vec![attachment]);
        wait_for_event(&collector, "chat://done", 1, Duration::from_secs(5))
            .await
            .remove(0);
        let prompt_line = std::fs::read_to_string(root.join("prompt.jsonl")).unwrap();
        assert!(prompt_line.contains("hello.rs"));
        assert!(prompt_line.contains("fn hi() {}"));
        manager.stop("thread-files", emitter).unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn models_probe_reads_omp_config_options() {
        let root = temp_dir("models-probe");
        let script = root.join("omp");
        write_script(
            &script,
            r#"while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      case "$line" in
        *'"params":{"clientCapabilities":{'*'"protocolVersion":1}}'*)
          ;;
        *)
          printf '\173"jsonrpc":"2.0","id":%s,"error":\173"code":-32602,"message":"initialize params missing top-level clientCapabilities"\175\175\n' "$id"
          continue
          ;;
      esac
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentCapabilities":{}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"sess-models","configOptions":[{"id":"model","currentValue":"magpie/default","options":[{"value":"magpie/default","name":"Default Model","description":"magpie/default"},{"value":"magpie/other","name":"Other Model"}]}]}}\n' "$id"
      ;;
  esac
done"#,
        );
        let manager = AcpManager::with_binary(script);
        let catalog = manager.models(&root).await.unwrap();
        assert_eq!(catalog.current.as_deref(), Some("magpie/default"));
        assert_eq!(catalog.options.len(), 2);
        assert_eq!(catalog.options[1].value, "magpie/other");
        assert_eq!(catalog.options[1].name, "Other Model");
        assert_eq!(catalog.options[1].description, None);
        // 目录命中缓存后不再拉起第二个探针进程。
        assert_eq!(manager.models(&root).await.unwrap(), catalog);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn provider_policy_filters_opencode_and_preserves_enabled_mimi_routes() {
        use crate::providers::{ProviderModel, ProviderView};

        let providers = vec![
            ProviderView {
                id: "magpie-id".into(),
                name: "Magpie".into(),
                template: "custom".into(),
                enabled: false,
                models: vec![
                    ProviderModel {
                        id: "opencode-go/deepseek-v4.1-flash".into(),
                        capabilities: vec!["chat".into()],
                        ..Default::default()
                    },
                    ProviderModel {
                        id: "mimi/chat-model".into(),
                        capabilities: vec!["chat".into()],
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            ProviderView {
                id: "mimi-id".into(),
                name: "本机 MIMI".into(),
                template: "mimi-local".into(),
                enabled: true,
                models: vec![
                    ProviderModel {
                        id: "chat-model".into(),
                        capabilities: vec!["chat".into()],
                        ..Default::default()
                    },
                    ProviderModel {
                        id: "unsloth/other-model".into(),
                        capabilities: vec!["chat".into()],
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
        ];
        let option = |value: &str| AcpModelOption {
            value: value.into(),
            name: value.into(),
            description: None,
        };
        let catalog = AcpModelCatalog {
            current: Some("magpie/opencode-go/deepseek-v4.1-flash".into()),
            options: vec![
                option("magpie/opencode-go/deepseek-v4.1-flash"),
                option("magpie/mimi/chat-model"),
                option("magpie/mimi/unsloth/other-model"),
                option("mtplx/chat-model"),
            ],
        };
        let policy = AcpModelPolicy::from_providers(&providers);
        let filtered = filter_acp_model_catalog(&catalog, &policy);
        let values: Vec<&str> = filtered
            .options
            .iter()
            .map(|option| option.value.as_str())
            .collect();
        assert_eq!(
            values,
            vec!["magpie/mimi/chat-model", "magpie/mimi/unsloth/other-model"]
        );
        assert_eq!(filtered.current.as_deref(), Some("magpie/mimi/chat-model"));

        let standalone = AcpModelPolicy::default();
        assert_eq!(filter_acp_model_catalog(&catalog, &standalone), catalog);

        let disabled_only = AcpModelPolicy::from_providers(&providers[..1]);
        let filtered = filter_acp_model_catalog(&catalog, &disabled_only);
        assert!(filtered.options.is_empty());
        assert_eq!(filtered.current, None);
    }

    #[test]
    fn model_overlay_escapes_replaces_and_cleans_up() {
        let root = temp_dir("model-overlay");
        let path = root.join("overlay.yml");
        let mut overlay = AcpModelOverlay {
            path: path.clone(),
            models: Vec::new(),
        };
        let weird = String::from("a\"b\\c\nd");
        let catalog = AcpModelCatalog {
            current: Some(weird.clone()),
            options: vec![AcpModelOption {
                value: weird.clone(),
                name: weird.clone(),
                description: None,
            }],
        };
        overlay.write(&catalog).unwrap();
        let expected = format!(
            "enabledModels:\n  - {}\n",
            serde_json::to_string(&weird).unwrap()
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);

        let replacement = AcpModelCatalog {
            current: Some(POLICY_ALLOWED_MODEL.into()),
            options: vec![AcpModelOption {
                value: POLICY_ALLOWED_MODEL.into(),
                name: POLICY_ALLOWED_MODEL.into(),
                description: None,
            }],
        };
        overlay.write(&replacement).unwrap();
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains(POLICY_ALLOWED_MODEL));
        assert!(!content.contains("a\"b"));
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
        drop(overlay);
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn provider_toggle_switches_live_session_without_losing_context() {
        let root = temp_dir("provider-toggle-live");
        let script = policy_fake_omp(&root);
        let manager = AcpManager::with_binary(script);
        let collector = Arc::new(TestEmitter::default());
        let emitter: Arc<dyn AcpEmitter> = collector.clone();
        let cwd = root.join("cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        manager.set_model_policy(policy_for_test(true, &["chat-model", "other-model"]));
        let first = manager
            .ensure_session(
                "thread-provider-toggle",
                &cwd,
                &root,
                emitter.clone(),
                None,
                Some(POLICY_DISABLED_MODEL),
            )
            .await
            .unwrap();
        assert_eq!(first.model, POLICY_DISABLED_MODEL);

        manager.set_model_policy(policy_for_test(false, &["chat-model", "other-model"]));
        let second = manager
            .ensure_session(
                "thread-provider-toggle",
                &cwd,
                &root,
                emitter.clone(),
                None,
                Some(POLICY_DISABLED_MODEL),
            )
            .await
            .unwrap();
        assert_eq!(second.session_id, first.session_id);
        assert_eq!(second.pid, first.pid);
        assert_eq!(second.handle_id, first.handle_id);
        assert_eq!(second.model, POLICY_ALLOWED_MODEL);
        assert_eq!(
            manager
                .session_client("thread-provider-toggle")
                .unwrap()
                .model,
            POLICY_ALLOWED_MODEL
        );

        // A failed switch must also leave the existing process and session intact.
        std::fs::write(root.join("readback-disabled"), "").unwrap();
        manager.set_model_policy(policy_for_test(false, &["other-model"]));
        let error = manager
            .ensure_session(
                "thread-provider-toggle",
                &cwd,
                &root,
                emitter,
                None,
                Some(POLICY_ALLOWED_MODEL),
            )
            .await
            .err()
            .expect("disabled model switch must fail");
        assert!(error.contains("会话已保留"));
        assert_eq!(
            manager
                .session_client("thread-provider-toggle")
                .unwrap()
                .session_id,
            second.session_id
        );
        assert_eq!(
            manager
                .session_client("thread-provider-toggle")
                .unwrap()
                .pid,
            second.pid
        );
        let lines = std::fs::read_to_string(root.join("stdin.log")).unwrap();
        assert_eq!(
            lines
                .lines()
                .filter(|line| line.contains("session/new"))
                .count(),
            2
        );
        assert_eq!(
            std::fs::read_to_string(root.join("args.log"))
                .unwrap()
                .lines()
                .count(),
            2
        );
        manager.stop_silent("thread-provider-toggle");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn session_new_fallback_writes_overlay_and_switches_model() {
        let root = temp_dir("session-new-fallback");
        let script = policy_fake_omp(&root);
        let manager = AcpManager::with_binary(script);
        let collector = Arc::new(TestEmitter::default());
        let emitter: Arc<dyn AcpEmitter> = collector.clone();
        let cwd = root.join("cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        manager.set_model_policy(policy_for_test(false, &["chat-model"]));
        let client = manager
            .ensure_session("thread-session-fallback", &cwd, &root, emitter, None, None)
            .await
            .unwrap();
        assert_eq!(client.model, POLICY_ALLOWED_MODEL);

        let args = std::fs::read_to_string(root.join("args.log")).unwrap();
        let config = args
            .lines()
            .find(|line| line.starts_with("--config "))
            .expect("session process must receive the overlay");
        let config_path = config.split_whitespace().nth(1).unwrap();
        let observed = std::fs::read_to_string(root.join("observed.yml")).unwrap();
        assert!(observed.contains(POLICY_ALLOWED_MODEL));
        assert!(!observed.contains(POLICY_DISABLED_MODEL));
        assert_eq!(std::fs::read_to_string(config_path).unwrap(), observed);
        let lines = std::fs::read_to_string(root.join("stdin.log")).unwrap();
        assert_eq!(
            lines
                .lines()
                .filter(|line| line.contains("session/new"))
                .count(),
            2
        );
        assert_eq!(
            lines
                .lines()
                .filter(|line| line.contains("session/set_config_option"))
                .count(),
            1
        );
        manager.stop_silent("thread-session-fallback");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn overlay_filtered_session_new_does_not_pollute_raw_catalog() {
        let root = temp_dir("overlay-filtered-catalog");
        let script = overlay_filtering_fake_omp(&root);
        let manager = AcpManager::with_binary(script);
        let collector = Arc::new(TestEmitter::default());
        let emitter: Arc<dyn AcpEmitter> = collector.clone();
        let cwd = root.join("cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        manager.set_model_policy(policy_for_test(true, &[]));
        let client = manager
            .ensure_session("thread-overlay-catalog", &cwd, &root, emitter, None, None)
            .await
            .unwrap();
        assert_eq!(client.model, POLICY_DISABLED_MODEL);
        let observed = std::fs::read_to_string(root.join("observed.yml")).unwrap();
        assert!(observed.contains(POLICY_DISABLED_MODEL));
        assert!(!observed.contains(POLICY_ALLOWED_MODEL));
        let cached = manager
            .model_catalog
            .lock()
            .clone()
            .expect("raw catalog must exist after the unfiltered probe");
        assert_eq!(cached.options.len(), 3);

        manager.set_model_policy(policy_for_test(false, &["chat-model"]));
        let catalog = manager
            .models(&root)
            .await
            .expect("raw catalog must survive an overlay-filtered session/new");
        let values: Vec<&str> = catalog
            .options
            .iter()
            .map(|option| option.value.as_str())
            .collect();
        assert_eq!(values, vec![POLICY_ALLOWED_MODEL]);
        assert_eq!(catalog.current.as_deref(), Some(POLICY_ALLOWED_MODEL));
        manager.stop_silent("thread-overlay-catalog");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn set_model_rejects_disabled_and_invalid_readback() {
        let root = temp_dir("set-model-policy");
        let script = policy_fake_omp(&root);
        let manager = AcpManager::with_binary(script);
        let collector = Arc::new(TestEmitter::default());
        let emitter: Arc<dyn AcpEmitter> = collector.clone();
        let cwd = root.join("cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        manager.set_model_policy(policy_for_test(true, &["chat-model", "other-model"]));
        let client = manager
            .ensure_session(
                "thread-set-model-policy",
                &cwd,
                &root,
                emitter,
                None,
                Some(POLICY_ALLOWED_MODEL),
            )
            .await
            .unwrap();
        assert_eq!(client.model, POLICY_ALLOWED_MODEL);
        std::fs::write(root.join("readback-disabled"), "").unwrap();
        manager.set_model_policy(policy_for_test(false, &["chat-model", "other-model"]));

        let error = manager
            .set_model("thread-set-model-policy", POLICY_DISABLED_MODEL, &root)
            .await
            .unwrap_err();
        assert!(error.contains(POLICY_DISABLED_MODEL));
        let error = manager
            .set_model("thread-set-model-policy", "outside-model", &root)
            .await
            .unwrap_err();
        assert!(error.contains("outside-model"));
        let error = manager
            .set_model("thread-set-model-policy", POLICY_OTHER_MODEL, &root)
            .await
            .unwrap_err();
        assert!(error.contains("未接受可用模型"));
        assert_eq!(
            manager
                .session_client("thread-set-model-policy")
                .unwrap()
                .model,
            POLICY_ALLOWED_MODEL
        );
        let lines = std::fs::read_to_string(root.join("stdin.log")).unwrap();
        let switches: Vec<&str> = lines
            .lines()
            .filter(|line| line.contains("session/set_config_option"))
            .collect();
        assert_eq!(switches.len(), 2);
        assert!(!switches
            .iter()
            .any(|line| line.contains(POLICY_DISABLED_MODEL)));
        manager.stop_silent("thread-set-model-policy");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn preferred_model_and_live_switch_use_config_option() {
        let root = temp_dir("model-switch");
        let log = root.join("stdin.log");
        let script = root.join("omp");
        let body = format!(
            r#"LOG="{log}"
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$LOG"
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  value=$(printf '%s' "$line" | sed -n 's/.*"value":"\([^"]*\)".*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      case "$line" in
        *'"params":{{"clientCapabilities":{{'*'"protocolVersion":1}}}}'*)
          ;;
        *)
          printf '\173"jsonrpc":"2.0","id":%s,"error":\173"code":-32602,"message":"initialize params missing top-level clientCapabilities"\175\175\n' "$id"
          continue
          ;;
      esac
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1,"agentCapabilities":{{}}}}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"sess-switch","configOptions":[{{"id":"model","currentValue":"default-model","options":[{{"value":"default-model","name":"Default"}},{{"value":"preferred-model","name":"Preferred"}}]}}]}}}}\n' "$id"
      ;;
    *'"method":"session/set_config_option"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"configOptions":[{{"id":"model","currentValue":"%s","options":[{{"value":"default-model","name":"Default"}},{{"value":"preferred-model","name":"Preferred"}}]}}]}}}}\n' "$id" "$value"
      ;;
  esac
done"#,
            log = log.display()
        );
        write_script(&script, &body);
        let manager = AcpManager::with_binary(script);
        let collector = Arc::new(TestEmitter::default());
        let emitter: Arc<dyn AcpEmitter> = collector.clone();
        let cwd = root.join("cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        let client = manager
            .ensure_session(
                "thread-model",
                &cwd,
                &root,
                emitter,
                None,
                Some("preferred-model"),
            )
            .await
            .unwrap();
        assert_eq!(client.model, "preferred-model");
        let applied = manager
            .set_model("thread-model", "default-model", &root)
            .await
            .unwrap();
        assert_eq!(applied, "default-model");
        assert_eq!(
            manager.session_client("thread-model").unwrap().model,
            "default-model"
        );
        let lines = std::fs::read_to_string(&log).unwrap();
        let switches: Vec<&str> = lines
            .lines()
            .filter(|line| line.contains("session/set_config_option"))
            .collect();
        assert_eq!(switches.len(), 2);
        assert!(switches[0].contains("preferred-model"));
        assert!(switches[1].contains("default-model"));
        manager.stop_silent("thread-model");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn model_switch_without_readback_keeps_requested_model() {
        let root = temp_dir("model-switch-no-readback");
        let script = root.join("omp");
        write_script(
            &script,
            r#"while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      case "$line" in
        *'"params":{"clientCapabilities":{'*'"protocolVersion":1}}'*)
          ;;
        *)
          printf '\173"jsonrpc":"2.0","id":%s,"error":\173"code":-32602,"message":"initialize params missing top-level clientCapabilities"\175\175\n' "$id"
          continue
          ;;
      esac
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentCapabilities":{}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"sess-no-readback","configOptions":[{"id":"model","currentValue":"default-model","options":[{"value":"default-model","name":"Default"},{"value":"preferred-model","name":"Preferred"}]}]}}\n' "$id"
      ;;
    *'"method":"session/set_config_option"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
      ;;
  esac
done"#,
        );
        let manager = AcpManager::with_binary(script);
        let collector = Arc::new(TestEmitter::default());
        let emitter: Arc<dyn AcpEmitter> = collector.clone();
        let cwd = root.join("cwd");
        std::fs::create_dir_all(&cwd).unwrap();
        let client = manager
            .ensure_session(
                "thread-no-readback",
                &cwd,
                &root,
                emitter,
                None,
                Some("preferred-model"),
            )
            .await
            .unwrap();
        assert_eq!(client.model, "preferred-model");
        let applied = manager
            .set_model("thread-no-readback", "default-model", &root)
            .await
            .unwrap();
        assert_eq!(applied, "default-model");
        assert_eq!(
            manager.session_client("thread-no-readback").unwrap().model,
            "default-model"
        );
        manager.stop_silent("thread-no-readback");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn acp_smoke_real_omp() {
        if std::env::var("MINA_ACP_SMOKE").as_deref() != Ok("1") {
            return;
        }
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"));
        let status = crate::omp::detect(&home).await;
        if !status.installed {
            eprintln!("skipping acp smoke: omp not detected");
            return;
        }
        let manager = Arc::new(AcpManager::new());
        let collector = Arc::new(TestEmitter::default());
        let emitter: Arc<dyn AcpEmitter> = collector.clone();
        let thread_id = format!("smoke-{}", uuid::Uuid::new_v4());
        let request = PromptRequest {
            thread_id: thread_id.clone(),
            workspace_id: None,
            persona_id: None,
            title: Some("smoke".into()),
            model: None,
            text: "Reply with exactly: OK".into(),
            images: Vec::new(),
            files: Vec::new(),
            cwd: std::env::temp_dir(),
            home,
        };
        manager
            .clone()
            .send_prompt(request, emitter.clone())
            .await
            .expect("start omp smoke prompt");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
        loop {
            let done = collector.named("chat://done");
            if let Some(payload) = done.first() {
                let content = payload
                    .pointer("/message/content")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                assert!(
                    content.contains("OK"),
                    "unexpected smoke reply: {content:?}"
                );
                break;
            }
            let errors = collector.named("chat://error");
            if let Some(payload) = errors.first() {
                panic!("omp smoke failed: {payload}");
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "等待 omp smoke 回合超时"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let _ = manager.stop(&thread_id, emitter);
    }
}
