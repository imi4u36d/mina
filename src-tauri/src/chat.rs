// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use chrono::{DateTime, Datelike, Local, Weekday};
use futures_util::StreamExt;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::logs::now_seconds;
use crate::paths::Paths;

/// 相邻 token 合并成 ~60fps 批次再跨 IPC 发射，避免高速本地模型逐字刷 WebView。
const DELTA_FLUSH_INTERVAL: Duration = Duration::from_millis(16);

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct ToolResult {
    pub call_id: String,
    pub content: String,
}

/// 文件附件：落盘路径 + 显示名。拖入文件的落盘名不透明（paste-<uuid>.ext），
/// 胶囊与模型侧的名字不能从 basename 取，单独带一份。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UserAttachment {
    pub path: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct ChatMessage {
    pub id: String,
    pub role: String,
    pub content: String,
    pub model: Option<String>,
    pub persona_id: Option<String>,
    pub created_at: Option<f64>,
    pub prompt_tokens: Option<u64>,
    pub completion_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub cached_tokens: Option<u64>,
    pub finish_reason: Option<String>,
    pub seconds: Option<f64>,
    pub tokens_per_second: Option<f64>,
    pub first_token_seconds: Option<f64>,
    pub thinking_seconds: Option<f64>,
    pub reasoning: Option<String>,
    pub streaming: bool,
    pub interrupted: bool,
    pub error: Option<String>,
    pub tool_calls: Vec<ToolCall>,
    pub tool_results: Vec<ToolResult>,
    pub tool_protocol: Option<String>,
    pub attachment_names: Vec<String>,
    pub user_image_paths: Vec<String>,
    /// 文本/代码附件；正文在构造请求时读取，历史里只存路径与显示名。
    #[serde(default)]
    pub user_files: Vec<UserAttachment>,
    pub image_paths: Vec<String>,
    pub image_path: Option<String>,
    pub image_note: Option<String>,
    pub image_seed: Option<u64>,
    pub image_model: Option<String>,
    pub video_path: Option<String>,
    pub video_note: Option<String>,
    /// WAVs spoken by `generate_speech` during this turn. The first one is the
    /// primary bubble; all of them stay replayable in the transcript.
    pub speech_paths: Vec<String>,
    pub speech_path: Option<String>,
    pub speech_note: Option<String>,
}

impl ChatMessage {
    pub fn user(
        content: String,
        model: Option<String>,
        images: Vec<String>,
        files: Vec<UserAttachment>,
    ) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            role: "user".into(),
            content,
            model,
            created_at: Some(now_seconds()),
            user_image_paths: images,
            user_files: files,
            ..Self::default()
        }
    }

    pub fn assistant(model: String) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            role: "assistant".into(),
            model: Some(model),
            created_at: Some(now_seconds()),
            streaming: true,
            ..Self::default()
        }
    }

    pub fn is_empty_assistant(&self) -> bool {
        self.role == "assistant"
            && self.content.is_empty()
            && self.reasoning.as_deref().unwrap_or("").is_empty()
            && self.tool_calls.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ChatThread {
    pub id: String,
    pub title: String,
    pub updated_at: f64,
    pub pinned_at: Option<f64>,
    pub workspace_id: Option<String>,
    pub persona_id: Option<String>,
    /// Per-conversation voice replies. The composer switch writes this, and
    /// every assistant turn in the thread speaks its final answer.
    pub voice_replies: bool,
    /// Conversation engine: "mina" uses model providers; "omp" drives the omp
    /// coding agent over ACP.
    #[serde(default = "default_agent")]
    pub agent: String,
    /// omp 权限模式："ask" 逐条人工确认；"auto" 由当前模型自动审批；
    /// "full" 自动放行该会话的全部权限请求。
    #[serde(default = "default_permission_mode")]
    pub permission_mode: String,
    /// 用户为这个 omp 会话挑选的模型（ACP config option `model`）；
    /// 缺省沿用 omp 自身配置的默认模型。写在这里而不是 omp 配置文件，
    /// 避免 MINA 改写用户的 opencode/omp 配置。
    #[serde(default)]
    pub omp_model: Option<String>,
    pub messages: Vec<ChatMessage>,
}

fn default_agent() -> String {
    "mina".into()
}

/// 引擎归属归一化：只有显式 omp 归 omp，其余（含缺省）归 mina。
fn normalized_agent(agent: Option<&str>) -> String {
    if agent == Some("omp") {
        "omp".into()
    } else {
        default_agent()
    }
}

fn default_permission_mode() -> String {
    "ask".into()
}

/// 对旧历史中的未知值按最保守策略回退到人工审批。
pub(crate) fn normalize_permission_mode(mode: &str) -> &str {
    match mode {
        "auto" | "full" => mode,
        _ => "ask",
    }
}

/// omp 的原生审批模式。auto 需要扩展审查，因此与 full 一样显式开启 yolo。
pub(crate) fn omp_approval_mode(mode: &str) -> &'static str {
    match normalize_permission_mode(mode) {
        "ask" => "always-ask",
        _ => "yolo",
    }
}

impl Default for ChatThread {
    fn default() -> Self {
        Self {
            id: String::new(),
            title: String::new(),
            updated_at: 0.0,
            pinned_at: None,
            workspace_id: None,
            persona_id: None,
            voice_replies: false,
            agent: default_agent(),
            permission_mode: default_permission_mode(),
            omp_model: None,
            messages: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSnapshot {
    pub threads: Vec<ChatThread>,
    pub active_thread_id: Option<String>,
    pub conversation: Vec<ChatMessage>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendReceipt {
    pub thread_id: String,
    pub turn_id: String,
    pub workspace_id: Option<String>,
    pub persona_id: Option<String>,
    pub user: ChatMessage,
    pub assistant: ChatMessage,
}

struct ChatState {
    threads: Vec<ChatThread>,
    conversation: Vec<ChatMessage>,
    active_thread: Option<String>,
    cancellations: HashMap<String, CancellationToken>,
}

/// Folders whose files a message points at by absolute path.
const MEDIA_DIRS: [&str; 6] = [
    "images",
    "videos",
    "audio",
    "pasted-images",
    "pasted-files",
    "identity-images",
];

/// Generated media is stored absolute. When the support directory is renamed
/// (flashCat → MINA) or the home directory moves, history keeps the old root,
/// so thumbnails, viewers and 「显示文件」 point at files that are no longer
/// there. Rebase only when the same relative file exists under the current
/// support dir, so attachments living outside it stay untouched.
fn rebase_media_path(path: &mut String, support: &Path) {
    if path.is_empty() || Path::new(path.as_str()).is_file() {
        return;
    }
    let cuts: Vec<usize> = path.match_indices('/').map(|(index, _)| index).collect();
    for index in cuts {
        let tail = &path[index + 1..];
        let Some(directory) = tail.split('/').next() else {
            continue;
        };
        if !MEDIA_DIRS.contains(&directory) {
            continue;
        }
        let candidate = support.join(tail);
        if candidate.is_file() {
            *path = candidate.display().to_string();
            return;
        }
    }
}

fn rebase_message_media(message: &mut ChatMessage, support: &Path) {
    for path in &mut message.user_image_paths {
        rebase_media_path(path, support);
    }
    for attachment in &mut message.user_files {
        rebase_media_path(&mut attachment.path, support);
    }
    for path in &mut message.image_paths {
        rebase_media_path(path, support);
    }
    for path in &mut message.speech_paths {
        rebase_media_path(path, support);
    }
    for path in [
        &mut message.image_path,
        &mut message.video_path,
        &mut message.speech_path,
    ]
    .into_iter()
    .flatten()
    {
        rebase_media_path(path, support);
    }
}

pub struct ChatStore {
    state: Mutex<ChatState>,
    history_path: PathBuf,
    conversation_path: PathBuf,
    active_path: PathBuf,
}

impl ChatStore {
    pub fn load(paths: &Paths) -> Self {
        let history_path = paths.history_file();
        let conversation_path = paths.conversation_file();
        let active_path = paths.support.join("chat-active.json");
        let mut threads: Vec<ChatThread> = std::fs::read_to_string(&history_path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        // Older builds wrote a thread per 「新建对话」 click, so history can
        // still hold rows that never received a message. They are the draft,
        // not a conversation: drop them instead of listing them forever.
        threads.retain(|thread| !thread.messages.is_empty());
        for thread in &mut threads {
            let permission_mode = normalize_permission_mode(&thread.permission_mode).to_string();
            thread.permission_mode = permission_mode;
            if thread.id.is_empty() {
                thread.id = uuid::Uuid::new_v4().to_string();
            }
            if thread.title.trim().is_empty() {
                let first = thread
                    .messages
                    .iter()
                    .find(|message| message.role == "user")
                    .map(|message| message.content.as_str())
                    .unwrap_or("");
                thread.title = fallback_title(first);
            }
            for message in &mut thread.messages {
                if message.id.is_empty() {
                    message.id = uuid::Uuid::new_v4().to_string();
                }
                if message.streaming {
                    message.streaming = false;
                    message.interrupted = true;
                }
                rebase_message_media(message, &paths.support);
            }
        }
        threads.sort_by(|left, right| {
            right
                .updated_at
                .partial_cmp(&left.updated_at)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        threads.truncate(200);

        let mut active: Option<String> = std::fs::read_to_string(&active_path)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|value| {
                value
                    .get("threadId")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            });
        if active
            .as_ref()
            .map(|id| !threads.iter().any(|thread| &thread.id == id))
            .unwrap_or(false)
        {
            active = None;
        }
        let mut conversation = active
            .as_ref()
            .and_then(|id| threads.iter().find(|thread| &thread.id == id))
            .map(|thread| thread.messages.clone())
            .or_else(|| {
                std::fs::read_to_string(&conversation_path)
                    .ok()
                    .and_then(|text| serde_json::from_str::<Vec<ChatMessage>>(&text).ok())
            })
            .unwrap_or_default();
        for message in &mut conversation {
            rebase_message_media(message, &paths.support);
        }
        Self {
            state: Mutex::new(ChatState {
                threads,
                conversation,
                active_thread: active,
                cancellations: HashMap::new(),
            }),
            history_path,
            conversation_path,
            active_path,
        }
    }

    pub fn snapshot(&self) -> ChatSnapshot {
        let state = self.state.lock();
        let mut threads = state.threads.clone();
        threads.sort_by(|left, right| {
            right
                .pinned_at
                .unwrap_or(0.0)
                .partial_cmp(&left.pinned_at.unwrap_or(0.0))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| {
                    right
                        .updated_at
                        .partial_cmp(&left.updated_at)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
        });
        ChatSnapshot {
            threads,
            active_thread_id: state.active_thread.clone(),
            conversation: state.conversation.clone(),
        }
    }

    pub fn new_thread(&self, workspace_id: Option<String>, agent: Option<&str>) -> ChatThread {
        // A blank conversation is a draft, not a row. Clicking 「新建对话」 again
        // (or a stuck repeat) must reuse it instead of stacking empty sessions
        // that later land in history the moment any thread gets its first
        // message. This matches the native app, which only lists a thread once
        // its first turn starts.
        let mut state = self.state.lock();
        let reused = {
            let mut reused = None;
            if let Some(id) = state.active_thread.clone() {
                if let Some(thread) = state
                    .threads
                    .iter_mut()
                    .find(|thread| thread.id == id && thread.messages.is_empty())
                {
                    thread.workspace_id = workspace_id.clone();
                    // 复用空白草稿时引擎归属也要改写：code 建的草稿切回
                    // Mina 新建不能带着 omp 归属回来。
                    thread.agent = normalized_agent(agent);
                    reused = Some(thread.clone());
                }
            }
            reused
        };
        if let Some(thread) = reused {
            state.conversation.clear();
            drop(state);
            self.persist_active();
            self.persist_conversation(&[]);
            return thread;
        }
        let thread = ChatThread {
            id: uuid::Uuid::new_v4().to_string(),
            title: String::new(),
            updated_at: now_seconds(),
            workspace_id,
            agent: normalized_agent(agent),
            ..ChatThread::default()
        };
        state.conversation.clear();
        state.active_thread = Some(thread.id.clone());
        state.threads.push(thread.clone());
        drop(state);
        self.persist_active();
        self.persist_conversation(&[]);
        thread
    }

    pub fn open_thread(&self, id: &str) -> Option<ChatThread> {
        let mut state = self.state.lock();
        let thread = state.threads.iter().find(|thread| thread.id == id)?.clone();
        state.conversation = thread.messages.clone();
        state.active_thread = Some(thread.id.clone());
        drop(state);
        self.persist_active();
        self.persist_conversation(&thread.messages);
        Some(thread)
    }

    pub fn ensure_thread(&self, workspace_id: Option<String>) -> ChatThread {
        let existing = {
            let state = self.state.lock();
            state
                .active_thread
                .as_ref()
                .and_then(|id| state.threads.iter().find(|thread| &thread.id == id))
                .cloned()
        };
        if let Some(thread) = existing {
            return thread;
        }
        self.new_thread(workspace_id, None)
    }

    pub fn resolve_thread(
        &self,
        thread_id: Option<&str>,
        workspace_id: Option<String>,
    ) -> Result<ChatThread, String> {
        if let Some(id) = thread_id.map(str::trim).filter(|id| !id.is_empty()) {
            let state = self.state.lock();
            return state
                .threads
                .iter()
                .find(|thread| thread.id == id)
                .cloned()
                .ok_or_else(|| "会话不存在".to_string());
        }
        Ok(self.ensure_thread(workspace_id))
    }

    pub fn append(&self, thread_id: &str, message: ChatMessage) {
        let mut state = self.state.lock();
        if let Some(thread) = state
            .threads
            .iter_mut()
            .find(|thread| thread.id == thread_id)
        {
            thread.messages.push(message.clone());
            thread.updated_at = now_seconds();
        }
        // Only mirror into the open conversation view; background turns (e.g.
        // auto-dispatched queued messages) must not pollute another thread.
        let viewing = state.active_thread.as_deref() == Some(thread_id);
        let conversation = if viewing {
            state.conversation.push(message);
            Some(state.conversation.clone())
        } else {
            None
        };
        let threads = state.threads.clone();
        drop(state);
        self.persist_threads(&threads);
        if let Some(conversation) = conversation {
            self.persist_conversation(&conversation);
        }
    }

    pub fn replace(&self, thread_id: &str, message: ChatMessage) {
        let mut state = self.state.lock();
        if let Some(thread) = state
            .threads
            .iter_mut()
            .find(|thread| thread.id == thread_id)
        {
            if let Some(index) = thread
                .messages
                .iter()
                .position(|candidate| candidate.id == message.id)
            {
                thread.messages[index] = message.clone();
            } else {
                thread.messages.push(message.clone());
            }
            thread.updated_at = now_seconds();
        }
        // The conversation view mirrors the thread the user has open. A turn
        // that finishes in the background after the user switched threads must
        // update its own thread only: pushing here would show thread A's reply
        // inside thread B and then persist it into conversation.json.
        let in_view = state
            .conversation
            .iter()
            .position(|candidate| candidate.id == message.id);
        let viewing = state.active_thread.as_deref() == Some(thread_id);
        if let Some(index) = in_view {
            state.conversation[index] = message.clone();
        } else if viewing {
            state.conversation.push(message.clone());
        }
        let conversation = if in_view.is_some() || viewing {
            Some(state.conversation.clone())
        } else {
            None
        };
        let threads = state.threads.clone();
        drop(state);
        self.persist_threads(&threads);
        if let Some(conversation) = conversation {
            self.persist_conversation(&conversation);
        }
    }

    /// Checkpoint an in-flight assistant message while its turn still runs.
    /// A turn replaces its message only once at the end, so an app kill (or a
    /// crash) mid-turn would otherwise leave the persisted stub empty and lose
    /// every reasoning, tool call and partial answer streamed so far. Keeps
    /// `streaming` set so `load` still marks the message interrupted on
    /// restart; the turn's final `replace` overwrites all of this.
    pub fn update_streaming(
        &self,
        thread_id: &str,
        message_id: &str,
        content: String,
        reasoning: String,
        tool_calls: Vec<ToolCall>,
        tool_results: Vec<ToolResult>,
    ) {
        let mut state = self.state.lock();
        let mut changed = false;
        if let Some(thread) = state
            .threads
            .iter_mut()
            .find(|thread| thread.id == thread_id)
        {
            if let Some(index) = thread
                .messages
                .iter()
                .position(|candidate| candidate.id == message_id)
            {
                let message = &mut thread.messages[index];
                message.content = content.clone();
                message.reasoning = if reasoning.is_empty() {
                    None
                } else {
                    Some(reasoning.clone())
                };
                message.tool_calls = tool_calls.clone();
                message.tool_results = tool_results.clone();
                changed = true;
            }
        }
        // Same mirror rule as `replace`: sync only when the message really
        // sits in the open conversation, never into another thread's view.
        if let Some(index) = state
            .conversation
            .iter()
            .position(|candidate| candidate.id == message_id)
        {
            let message = &mut state.conversation[index];
            message.content = content;
            message.reasoning = if reasoning.is_empty() {
                None
            } else {
                Some(reasoning)
            };
            message.tool_calls = tool_calls;
            message.tool_results = tool_results;
            changed = true;
        }
        if !changed {
            return;
        }
        let threads = state.threads.clone();
        let conversation = state.conversation.clone();
        drop(state);
        self.persist_threads(&threads);
        self.persist_conversation(&conversation);
    }

    pub fn delete_thread(&self, id: &str) {
        let mut state = self.state.lock();
        state.threads.retain(|thread| thread.id != id);
        if state.active_thread.as_deref() == Some(id) {
            state.active_thread = None;
            state.conversation.clear();
        }
        let threads = state.threads.clone();
        let conversation = state.conversation.clone();
        drop(state);
        self.persist_threads(&threads);
        self.persist_conversation(&conversation);
        self.persist_active();
    }

    /// Drop every reference to one generated media file from all threads and
    /// from the open conversation, so the resource directory and the
    /// transcript agree after a delete. `resolved` is the canonical path of
    /// the file, so a reference stored under a different spelling (symlink,
    /// dot segment) still matches. Returns false when nothing pointed at it.
    pub fn strip_media_path(&self, path: &str, resolved: &Path) -> bool {
        let matches = |candidate: &str| {
            candidate == path
                || Path::new(candidate).canonicalize().ok().as_deref() == Some(resolved)
        };
        let mut state = self.state.lock();
        let mut changed = false;
        let mut strip = |message: &mut ChatMessage| {
            let before = message.image_paths.len();
            message.image_paths.retain(|candidate| !matches(candidate));
            changed |= message.image_paths.len() != before;
            if message.image_path.as_deref().is_some_and(matches) {
                message.image_path = None;
                changed = true;
            }
            if message.video_path.as_deref().is_some_and(matches) {
                message.video_path = None;
                changed = true;
            }
        };
        for thread in &mut state.threads {
            for message in &mut thread.messages {
                strip(message);
            }
        }
        for message in &mut state.conversation {
            strip(message);
        }
        let threads = state.threads.clone();
        let conversation = state.conversation.clone();
        drop(state);
        if changed {
            self.persist_threads(&threads);
            self.persist_conversation(&conversation);
        }
        changed
    }

    /// Store a title produced after the first turn. Only fills a blank title:
    /// a rename made while generation was in flight must never be overwritten.
    pub fn set_generated_title(&self, id: &str, title: &str) -> Option<String> {
        let title = title.trim();
        if title.is_empty() {
            return None;
        }
        let mut state = self.state.lock();
        let stored = {
            let thread = state.threads.iter_mut().find(|thread| thread.id == id)?;
            if !thread.title.trim().is_empty() {
                return None;
            }
            thread.title = title.chars().take(60).collect();
            thread.title.clone()
        };
        let threads = state.threads.clone();
        drop(state);
        self.persist_threads(&threads);
        Some(stored)
    }

    pub fn rename_thread(&self, id: &str, title: &str) {
        let mut state = self.state.lock();
        if let Some(thread) = state.threads.iter_mut().find(|thread| thread.id == id) {
            thread.title = title.trim().chars().take(60).collect();
        }
        let threads = state.threads.clone();
        drop(state);
        self.persist_threads(&threads);
    }

    pub fn pin_thread(&self, id: &str, pinned: bool) {
        let mut state = self.state.lock();
        if let Some(thread) = state.threads.iter_mut().find(|thread| thread.id == id) {
            thread.pinned_at = if pinned { Some(now_seconds()) } else { None };
        }
        let threads = state.threads.clone();
        drop(state);
        self.persist_threads(&threads);
    }

    pub fn set_workspace(&self, thread_id: &str, workspace_id: Option<String>) {
        let mut state = self.state.lock();
        if let Some(thread) = state
            .threads
            .iter_mut()
            .find(|thread| thread.id == thread_id)
        {
            thread.workspace_id = workspace_id;
        }
        let threads = state.threads.clone();
        drop(state);
        self.persist_threads(&threads);
    }

    pub fn set_persona(&self, thread_id: &str, persona_id: Option<String>) {
        let mut state = self.state.lock();
        if let Some(thread) = state
            .threads
            .iter_mut()
            .find(|thread| thread.id == thread_id)
        {
            thread.persona_id = persona_id;
        }
        let threads = state.threads.clone();
        drop(state);
        self.persist_threads(&threads);
    }

    /// Unbind every thread that was using `persona_id`; returns whether
    /// anything changed so callers can decide to emit a chat snapshot.
    pub fn clear_persona(&self, persona_id: &str) -> bool {
        let mut state = self.state.lock();
        let mut changed = false;
        for thread in state.threads.iter_mut() {
            if thread.persona_id.as_deref() == Some(persona_id) {
                thread.persona_id = None;
                changed = true;
            }
        }
        let threads = state.threads.clone();
        drop(state);
        if changed {
            self.persist_threads(&threads);
        }
        changed
    }

    pub fn set_voice_replies(&self, thread_id: &str, enabled: bool) {
        let mut state = self.state.lock();
        if let Some(thread) = state
            .threads
            .iter_mut()
            .find(|thread| thread.id == thread_id)
        {
            thread.voice_replies = enabled;
        }
        let threads = state.threads.clone();
        drop(state);
        self.persist_threads(&threads);
    }

    /// Persist which engine owns the next turns of this conversation; unknown
    /// values fall back to the model-provider engine.
    pub fn set_agent(&self, thread_id: &str, agent: &str) {
        let normalized = if agent == "omp" { "omp" } else { "mina" };
        let mut state = self.state.lock();
        if let Some(thread) = state
            .threads
            .iter_mut()
            .find(|thread| thread.id == thread_id)
        {
            thread.agent = normalized.to_string();
        }
        let threads = state.threads.clone();
        drop(state);
        self.persist_threads(&threads);
    }

    pub fn has_thread(&self, thread_id: &str) -> bool {
        self.state
            .lock()
            .threads
            .iter()
            .any(|thread| thread.id == thread_id)
    }

    /// Persist the omp model override for this conversation. Empty values
    /// clear it back to omp's configured default. Returns false when the
    /// thread does not exist.
    pub fn set_omp_model(&self, thread_id: &str, model: Option<&str>) -> bool {
        let normalized = model.map(str::trim).filter(|value| !value.is_empty());
        let mut state = self.state.lock();
        let Some(thread) = state
            .threads
            .iter_mut()
            .find(|thread| thread.id == thread_id)
        else {
            return false;
        };
        if thread.omp_model.as_deref() == normalized {
            return true;
        }
        thread.omp_model = normalized.map(str::to_string);
        let threads = state.threads.clone();
        drop(state);
        self.persist_threads(&threads);
        true
    }

    /// Persist the omp permission mode of this conversation; unknown values
    /// fall back to asking for every request.
    pub fn set_permission_mode(&self, thread_id: &str, mode: &str) {
        let normalized = normalize_permission_mode(mode);
        let mut state = self.state.lock();
        if let Some(thread) = state
            .threads
            .iter_mut()
            .find(|thread| thread.id == thread_id)
        {
            thread.permission_mode = normalized.to_string();
        }
        let threads = state.threads.clone();
        drop(state);
        self.persist_threads(&threads);
    }

    /// Delete every thread bound to one workspace and return the removed IDs,
    /// so the caller can stop the omp sessions that lose their owner. Mirrors
    /// [`Self::delete_thread`]: history, the open conversation and the active
    /// pointer all stay consistent on disk.
    pub fn delete_workspace_threads(&self, workspace_id: &str) -> Vec<String> {
        let mut state = self.state.lock();
        let removed: Vec<String> = state
            .threads
            .iter()
            .filter(|thread| thread.workspace_id.as_deref() == Some(workspace_id))
            .map(|thread| thread.id.clone())
            .collect();
        if removed.is_empty() {
            return removed;
        }
        state
            .threads
            .retain(|thread| thread.workspace_id.as_deref() != Some(workspace_id));
        if removed
            .iter()
            .any(|id| state.active_thread.as_deref() == Some(id.as_str()))
        {
            state.active_thread = None;
            state.conversation.clear();
        }
        let threads = state.threads.clone();
        let conversation = state.conversation.clone();
        drop(state);
        self.persist_threads(&threads);
        self.persist_conversation(&conversation);
        self.persist_active();
        removed
    }

    pub fn clear_conversation(&self) {
        let mut state = self.state.lock();
        state.conversation.clear();
        state.active_thread = None;
        drop(state);
        self.persist_active();
        self.persist_conversation(&[]);
    }

    pub fn register_cancel(&self, turn_id: &str) -> CancellationToken {
        let token = CancellationToken::new();
        self.state
            .lock()
            .cancellations
            .insert(turn_id.to_string(), token.clone());
        token
    }

    pub fn cancel(&self, turn_id: &str) -> bool {
        if let Some(token) = self.state.lock().cancellations.remove(turn_id) {
            token.cancel();
            true
        } else {
            false
        }
    }

    pub fn forget_cancel(&self, turn_id: &str) {
        self.state.lock().cancellations.remove(turn_id);
    }

    pub fn thread_persona(&self, thread_id: &str) -> Option<String> {
        self.state
            .lock()
            .threads
            .iter()
            .find(|thread| thread.id == thread_id)
            .and_then(|thread| thread.persona_id.clone())
    }

    pub fn thread_title(&self, thread_id: &str) -> Option<String> {
        self.state
            .lock()
            .threads
            .iter()
            .find(|thread| thread.id == thread_id)
            .map(|thread| thread.title.clone())
    }

    pub fn thread_messages(&self, thread_id: &str) -> Vec<ChatMessage> {
        self.state
            .lock()
            .threads
            .iter()
            .find(|thread| thread.id == thread_id)
            .map(|thread| thread.messages.clone())
            .unwrap_or_default()
    }

    /// One message as stored, including mid-turn checkpoints, so a turn that
    /// ends in an error can keep what had already streamed.
    pub fn message(&self, thread_id: &str, message_id: &str) -> Option<ChatMessage> {
        self.state
            .lock()
            .threads
            .iter()
            .find(|thread| thread.id == thread_id)
            .and_then(|thread| {
                thread
                    .messages
                    .iter()
                    .find(|message| message.id == message_id)
                    .cloned()
            })
    }

    fn persist_threads(&self, threads: &[ChatThread]) {
        // Blank conversations live only in memory: the draft must not occupy a
        // history slot, or every visit to 「新建对话」 would add one more.
        let mut rows: Vec<ChatThread> = threads
            .iter()
            .filter(|thread| !thread.messages.is_empty())
            .cloned()
            .collect();
        rows.truncate(200);
        let _ = write_json(&self.history_path, &rows);
    }

    fn persist_conversation(&self, conversation: &[ChatMessage]) {
        let _ = write_json(&self.conversation_path, &conversation);
    }

    fn persist_active(&self) {
        let active = self.state.lock().active_thread.clone();
        let value = json!({ "threadId": active });
        let _ = write_json(&self.active_path, &value);
    }
}

/// Last-resort title when the model cannot summarize (offline engine, image
/// turn without text). Still collapses the message to one short line so a
/// blank thread never shows raw multi-line input.
pub(crate) fn fallback_title(content: &str) -> String {
    let first = content
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    let trimmed = first.trim().trim_matches(|c: char| {
        matches!(
            c,
            '"' | '\'' | '“' | '”' | '‘' | '’' | '「' | '」' | '《' | '》'
        )
    });
    let mut title: String = trimmed.chars().take(18).collect();
    if trimmed.chars().count() > 18 {
        title.push('…');
    }
    if title.is_empty() {
        "新对话".into()
    } else {
        title
    }
}

/// Normalize a model-generated title: one line, no wrapper quotes or trailing
/// punctuation, bounded to a pill-friendly length.
pub(crate) fn clean_title(raw: &str) -> String {
    let line = raw
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let mut text = line
        .trim_matches(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    '"' | '\''
                        | '“'
                        | '”'
                        | '‘'
                        | '’'
                        | '「'
                        | '」'
                        | '《'
                        | '》'
                        | '*'
                        | '#'
                        | '`'
                )
        })
        .to_string();
    for prefix in ["标题：", "标题:", "Title:", "Title："] {
        if let Some(rest) = text.strip_prefix(prefix) {
            text = rest.trim().to_string();
        }
    }
    let text = text.trim_end_matches(|c: char| {
        matches!(
            c,
            '。' | '.'
                | '！'
                | '!'
                | '？'
                | '?'
                | '，'
                | ','
                | '；'
                | ';'
                | '：'
                | ':'
                | '、'
                | ' '
        )
    });
    let trimmed = text
        .trim_matches(|c: char| {
            matches!(
                c,
                '"' | '\'' | '“' | '”' | '‘' | '’' | '「' | '」' | '《' | '》' | '*' | '#' | '`'
            )
        })
        .trim();
    let mut title: String = trimmed.chars().take(24).collect();
    if trimmed.chars().count() > 24 {
        title.push('…');
    }
    title
}

/// Ask the active chat model for a short topic title after the first turn.
/// Runs after the reply finishes so it never competes with streaming tokens.
pub(crate) async fn generate_thread_title(
    state: &Arc<crate::state::AppState>,
    engine: &str,
    model: &str,
    user_text: &str,
    reply_text: &str,
) -> Option<String> {
    let user = user_text.trim();
    let reply = reply_text.trim();
    if user.is_empty() && reply.is_empty() {
        return None;
    }
    let clip = |text: &str| -> String { text.chars().take(600).collect() };
    let mut content = String::new();
    if !user.is_empty() {
        content.push_str(&format!("用户消息：\n{}\n", clip(user)));
    }
    if !reply.is_empty() {
        content.push_str(&format!("\n助手回复：\n{}\n", clip(reply)));
    }
    let system = "请为这段对话生成一个简短、具体的标题。使用与用户消息相同的语言，不超过 14 个汉字或 6 个英文单词。只输出标题本身，不要引号、标点、前缀或任何解释。";
    if engine.starts_with("provider:") {
        let resolved = state.providers.resolve_chat(engine, model).ok()?;
        let cancel = CancellationToken::new();
        let raw =
            crate::providers::complete_title(&state.http, &resolved, system, &content, &cancel)
                .await
                .ok()?;
        let title = clean_title(&raw);
        return (!title.is_empty()).then_some(title);
    }
    let view = state
        .runtime
        .prepare_model(state, engine, model)
        .await
        .ok()?;
    let port = view.port?;
    let body = json!({
        "model": model,
        "messages": [
            {
                "role": "system",
                "content": system
            },
            {"role": "user", "content": content}
        ],
        "stream": false,
        "temperature": 0.2,
        "max_tokens": 64,
        "reasoning_effort": "none",
    });
    let url = format!("http://127.0.0.1:{port}/v1/chat/completions");
    let response = state
        .http
        .post(&url)
        .header("Content-Type", "application/json")
        .json(&body)
        .timeout(Duration::from_secs(45))
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let text = response.text().await.ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let raw = value
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|rows| rows.first())
        .and_then(|choice| {
            choice
                .get("message")
                .and_then(|message| message.get("content"))
                .and_then(Value::as_str)
                .or_else(|| choice.get("text").and_then(Value::as_str))
        })
        .unwrap_or("");
    let title = clean_title(raw);
    if title.is_empty() {
        None
    } else {
        Some(title)
    }
}

fn write_json<T: Serialize>(path: &PathBuf, value: &T) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let text = serde_json::to_string(value).map_err(|error| error.to_string())?;
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, text).map_err(|error| error.to_string())?;
    std::fs::rename(&temp, path).map_err(|error| error.to_string())
}

pub struct StreamOutcome {
    pub seconds: f64,
    pub content: String,
    pub reasoning: String,
    pub tool_calls: Vec<ToolCall>,
    pub tool_results: Vec<ToolResult>,
    /// Images drawn by `generate_images` during this turn. They are attached
    /// to the assistant message (and therefore the gallery) by the caller.
    pub image_paths: Vec<String>,
    /// Canvas/count caption for those images (e.g. `1024x1024 · 3 张`).
    pub image_note: Option<String>,
    pub image_seed: Option<u64>,
    pub image_model: Option<String>,
    /// WAVs spoken by `generate_speech` during this turn, plus the caption and
    /// the last spoken text (used as the transcript when the model wrote none).
    pub speech_paths: Vec<String>,
    pub speech_note: Option<String>,
    pub speech_text: Option<String>,
    /// True when the reply already played through the native player while it
    /// was streamed; the caller must not autoplay the first WAV again.
    pub speech_played: bool,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub cached_tokens: u64,
    pub reasoning_tokens: Option<u64>,
    pub first_token_seconds: Option<f64>,
    pub finish_reason: Option<String>,
    pub interrupted: bool,
}

pub struct StreamRequest<'a> {
    pub state: &'a Arc<crate::state::AppState>,
    pub engine: &'a str,
    pub model: &'a str,
    pub thread_id: &'a str,
    pub turn_id: &'a str,
    pub cancel: CancellationToken,
    /// The per-conversation voice switch. It changes the prompt so actions can
    /// be kept in annotations the TTS filter skips.
    pub voice_replies: bool,
}

/// The text reqwest shows for a failed send stops at
/// "error sending request for url (…)". The reason why — connection refused,
/// reset before the response head, a timeout — lives in its source chain, and
/// chat failures are both logged and shown to the user, so walk that chain.
fn error_chain(error: &dyn std::error::Error) -> String {
    let mut message = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let text = cause.to_string();
        if !text.is_empty() && !message.contains(&text) {
            message.push('：');
            message.push_str(&text);
        }
        source = cause.source();
    }
    message
}

/// Send one chat request to the local engine.
///
/// The engine runs beside the app and the app restarts it, so a send can meet
/// a socket that is not listening yet or is being torn down between restarts.
/// Such a miss reaches the engine with nothing, which makes a retry harmless;
/// a request whose response has started arriving is never retried. Every
/// failure is logged with its full cause chain, because the message the user
/// sees only carries reqwest's summary.
async fn send_chat_request(
    state: &Arc<crate::state::AppState>,
    client: &reqwest::Client,
    port: u16,
    body: &Value,
) -> Result<reqwest::Response, String> {
    let url = format!("http://127.0.0.1:{port}/v1/chat/completions");
    let mut attempt = 0u32;
    loop {
        attempt += 1;
        let started = std::time::Instant::now();
        let result = client
            .post(&url)
            .header("Accept", "text/event-stream")
            .header("Content-Type", "application/json")
            .json(body)
            .timeout(Duration::from_secs(600))
            .send()
            .await;
        let error = match result {
            Ok(response) => return Ok(response),
            Err(error) => error,
        };
        let detail = error_chain(&error);
        state.log_line(
            "app",
            "warn",
            &format!("聊天请求发送失败 · 第 {attempt} 次 · 端口 {port} · {detail}"),
        );
        // A connect failure means nothing reached the engine. A request error
        // that came back almost at once means the connection was reset before
        // the response head — for a local engine, also a miss worth retrying.
        let quick = started.elapsed() < Duration::from_secs(2);
        let retryable = error.is_connect() || (error.is_request() && !error.is_timeout() && quick);
        if !retryable || attempt >= 3 {
            return Err(format!("请求引擎失败：{detail}"));
        }
        tokio::time::sleep(Duration::from_millis(300 * u64::from(attempt))).await;
    }
}

struct RoundMeterGuard {
    meter: Arc<crate::metrics::Meter>,
    id: String,
    finished: bool,
}

impl RoundMeterGuard {
    fn new(meter: Arc<crate::metrics::Meter>, engine: &str, model: &str, thread_id: &str) -> Self {
        let id = meter.start(engine, model, "chat", "MINA", Some(thread_id));
        Self {
            meter,
            id,
            finished: false,
        }
    }

    fn finish(
        mut self,
        prompt_tokens: u64,
        completion_tokens: u64,
        cached_tokens: u64,
        finish_reason: Option<String>,
        error: Option<String>,
    ) {
        if !self.finished {
            self.finished = true;
            let _ = self.meter.finish(
                &self.id,
                prompt_tokens,
                completion_tokens,
                cached_tokens,
                finish_reason,
                error,
            );
        }
    }
}

impl Drop for RoundMeterGuard {
    fn drop(&mut self) {
        if !self.finished {
            self.finished = true;
            let _ = self
                .meter
                .finish(&self.id, 0, 0, 0, None, Some("interrupted".into()));
        }
    }
}

/// Pull text-protocol calls out of one round's answer and replace the answer
/// with the text that may be shown. Returns the raw answer for replay when
/// calls were found. Wire-format leftovers are dropped whether or not a call
/// was found: an echoed `<tool_response>` or a faked uTools reference is not
/// part of the answer.
fn apply_text_protocol(
    round_content: &mut String,
    round_calls: &mut Vec<ToolCall>,
) -> Option<String> {
    let parsed = crate::text_tools::parse(round_content);
    if parsed.calls.is_empty() {
        *round_content = parsed.visible;
        return None;
    }
    let raw = std::mem::take(round_content);
    *round_calls = parsed.calls;
    *round_content = parsed.visible;
    Some(raw)
}

/// Streaming checkpoint interval: every write rewrites the whole history, so
/// mid-round checkpoints are throttled; settled points (tool results, round
/// boundaries) always write.
pub(crate) const CHECKPOINT_INTERVAL: Duration = Duration::from_secs(1);

/// Writes the in-flight assistant message to storage while a turn runs. The
/// turn only `replace`s the message once at the end; without checkpoints an
/// app kill mid-turn loses everything streamed since the stub: restart would
/// show a bare 「已停止」 bubble instead of the thinking and tool calls.
struct TurnCheckpoint<'a> {
    chat: &'a ChatStore,
    thread_id: &'a str,
    turn_id: &'a str,
    last: Option<tokio::time::Instant>,
}

impl<'a> TurnCheckpoint<'a> {
    fn new(chat: &'a ChatStore, thread_id: &'a str, turn_id: &'a str) -> Self {
        Self {
            chat,
            thread_id,
            turn_id,
            last: None,
        }
    }

    fn due(&self) -> bool {
        self.last
            .map(|at| at.elapsed() >= CHECKPOINT_INTERVAL)
            .unwrap_or(true)
    }

    /// Mid-stream checkpoint: throttled, carries this round's unfinished
    /// output (a tool call's arguments may be cut off mid-stream, which is
    /// exactly what was on screen). The round text is not merged into the
    /// accumulators yet, so it joins here — exactly once.
    #[allow(clippy::too_many_arguments)]
    fn stream(
        &mut self,
        content: &str,
        round_content: &str,
        reasoning: &str,
        round_reasoning: &str,
        calls: &[ToolCall],
        round_calls: &[ToolCall],
        results: &[ToolResult],
    ) {
        if !self.due() {
            return;
        }
        self.write(
            join_round(content, round_content),
            join_round(reasoning, round_reasoning),
            calls,
            round_calls,
            results,
            &[],
        );
    }

    /// Checkpoint at a settled point (a tool result landed, a round ended):
    /// never throttled, so the last completed work always survives a kill.
    /// The round text is already merged into `content`/`reasoning` by the turn
    /// accumulator, so this shape takes no round text — passing it here would
    /// join the round twice and duplicate it on screen after a restart.
    fn sync(
        &mut self,
        content: &str,
        reasoning: &str,
        calls: &[ToolCall],
        round_calls: &[ToolCall],
        results: &[ToolResult],
        round_results: &[ToolResult],
    ) {
        self.write(
            content.to_string(),
            reasoning.to_string(),
            calls,
            round_calls,
            results,
            round_results,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn write(
        &mut self,
        content: String,
        reasoning: String,
        calls: &[ToolCall],
        round_calls: &[ToolCall],
        results: &[ToolResult],
        round_results: &[ToolResult],
    ) {
        self.last = Some(tokio::time::Instant::now());
        self.chat.update_streaming(
            self.thread_id,
            self.turn_id,
            content,
            reasoning,
            calls.iter().chain(round_calls.iter()).cloned().collect(),
            results
                .iter()
                .chain(round_results.iter())
                .cloned()
                .collect(),
        );
    }
}

/// Joins accumulated rounds the same way the turn accumulator does: a blank
/// line between the previous answer and this round's text.
fn join_round(base: &str, round: &str) -> String {
    if round.is_empty() {
        return base.to_string();
    }
    if base.is_empty() {
        return round.to_string();
    }
    format!("{base}\n\n{round}")
}

pub async fn run_turn(request: StreamRequest<'_>) -> Result<StreamOutcome, String> {
    let state = request.state;
    let messages = state.chat.thread_messages(request.thread_id);
    let provider_target = if request.engine.starts_with("provider:") {
        Some(
            state
                .providers
                .resolve_chat(request.engine, request.model)?,
        )
    } else {
        None
    };
    let tool_capable = match &provider_target {
        Some(resolved) => resolved.model.has_capability("tool-use"),
        None => state
            .packs
            .read()
            .latest(request.engine)
            .map(|pack| pack.descriptor())
            .unwrap_or_else(|| crate::engine::descriptor::descriptor(request.engine))
            .capabilities
            .iter()
            .any(|capability| capability == "tool-use"),
    };
    // `tool-use` only picks the wire format: engines that never declared it
    // still get the catalog and answer with a ```tool block.
    // Drawing is an app-level capability backed by its own MLX-Serve helper
    // runtime, so every chat model gets `generate_images` whenever an image
    // model is installed. It does not hot-swap this engine.
    let image_models = crate::images::image_models(state);
    let default_image = crate::images::default_image_model(state, &image_models);
    let image_tool = crate::images::tool_definition(
        &image_models,
        default_image.as_ref().map(|row| row.id.as_str()),
    );
    // Speech is the same app-level pattern: a separate MLX-Serve helper keeps
    // the chat weights resident, and every chat model can ask to speak. While
    // the conversation's voice switch is on the final answer is synthesized
    // automatically, so `generate_speech` is not advertised: the reply itself
    // is the script and the model must not split it into a caption + audio.
    let (speech_models, speech_tool, voice_speech_model) = if request.voice_replies {
        // The voice reply is synthesized from the answer itself, sentence by
        // sentence while the model writes. Keep the model here even though
        // the tool is not advertised.
        let models = crate::tts::speech_models(state);
        let default = crate::tts::default_speech_model(state, &models);
        (Vec::new(), None, default)
    } else {
        let models = crate::tts::speech_models(state);
        let default = crate::tts::default_speech_model(state, &models);
        let tool =
            crate::tts::tool_definition(&models, default.as_ref().map(|row| row.id.as_str()));
        (models, tool, None)
    };
    // Images attached to the user's message double as references when the
    // model asks for a repaint instead of a fresh prompt.
    let turn_images = messages
        .iter()
        .rev()
        .find(|message| message.role == "user")
        .map(|message| message.user_image_paths.clone())
        .unwrap_or_default();

    state.emit(
        "chat://phase",
        json!({"threadId": request.thread_id, "turnId": request.turn_id, "phase": "准备模型"}),
    );
    let port = if provider_target.is_some() {
        None
    } else {
        let view = state
            .runtime
            .prepare_model(state, request.engine, request.model)
            .await?;
        Some(view.port.ok_or_else(|| "引擎没有可用端口".to_string())?)
    };
    // 模型已经可用：准备阶段到此结束，后续只留「工作中」一行（与原生一致）。
    state.emit(
        "chat://phase",
        json!({"threadId": request.thread_id, "turnId": request.turn_id, "phase": ""}),
    );
    // Voice replies are spoken as they are written: complete sentences go to
    // the speech helper while the chat model is still streaming, so the first
    // WAV starts one sentence into the answer instead of after the last one.
    // VoiceDesign cannot keep one timbre across separate requests, so it gets
    // a warmed helper and one request for the whole answer instead.
    // The helper is warmed on the first delta, after prompt processing.
    let mut speech_pipeline = voice_speech_model.as_ref().map(|model| {
        crate::tts::SpeechPipeliner::start(
            state.clone(),
            model.clone(),
            request.thread_id.to_string(),
            request.turn_id.to_string(),
            request.cancel.clone(),
            crate::tts::supports_sentence_streaming(state, model),
        )
    });
    let client = &state.http;
    let started = now_seconds();
    let mut first_token_at: Option<f64> = None;
    let mut content = String::new();
    let mut reasoning = String::new();
    let mut all_calls: Vec<ToolCall> = Vec::new();
    let mut all_results: Vec<ToolResult> = Vec::new();
    let mut extra: Vec<Value> = Vec::new();
    let mut usage = Usage::default();
    let mut finish_reason = None;
    let mut interrupted = false;
    let mut rounds = 0;
    let mut checkpoint = TurnCheckpoint::new(&state.chat, request.thread_id, request.turn_id);
    let mut generated_images: Vec<String> = Vec::new();
    let mut generated_note: Option<String> = None;
    let mut generated_image_seed: Option<u64> = None;
    let mut generated_image_model: Option<String> = None;
    let mut generated_speech: Vec<String> = Vec::new();
    let mut speech_note: Option<String> = None;
    let mut speech_text: Option<String> = None;
    // Same budget as the native app: a turn can draw eight images even when
    // the model keeps asking for one more.
    let mut image_allowance = 8usize;
    // Four spoken lines is already a long voice reply; more is a tool loop.
    let mut speech_allowance = crate::tts::MAX_SPEECH_PER_CALL;

    // Native parity: eight tool rounds.
    while rounds < 8 {
        rounds += 1;
        let mut settings = state.settings.read().value.clone();
        // Re-read on every round: a tool call in round 1 can create, update,
        // or switch the active persona for subsequent rounds in the same turn.
        let active_persona = crate::personas::active_persona(state, request.thread_id);
        if let Some(persona) = &active_persona {
            persona.apply_to_settings(&mut settings);
        }
        let active_identity = active_persona
            .as_ref()
            .map(|persona| persona.identity.clone())
            .unwrap_or_default();
        let mut tool_definitions: Vec<Value> = Vec::new();
        if let Some(tool) = &image_tool {
            tool_definitions.push(tool.clone());
        }
        if let Some(tool) = &speech_tool {
            tool_definitions.push(tool.clone());
        }
        tool_definitions.extend(crate::personas::tool_definitions());
        tool_definitions.extend(crate::voices::tool_definitions());
        tool_definitions.extend(crate::personas::identity_tool_definitions());
        let tools_enabled = !tool_definitions.is_empty();
        let mut blocks = vec![current_time_context()];
        if let Some(identity_block) = active_identity.prompt_block(
            active_persona.as_ref().map(|persona| persona.name.as_str()),
            image_tool.is_some(),
        ) {
            blocks.push(identity_block);
        }
        if image_tool.is_some() {
            blocks.push(crate::images::guidance(&image_models, tool_capable));
        }
        if speech_tool.is_some() {
            blocks.push(crate::tts::guidance(&speech_models, tool_capable));
        }
        if request.voice_replies {
            blocks.push(crate::tts::voice_reply_guidance());
        }
        blocks.push(crate::personas::guidance(tool_capable));
        blocks.push(crate::voices::guidance(tool_capable));
        blocks.push(crate::personas::identity_guidance(tool_capable));
        if !blocks.is_empty() {
            settings.system_prompt = merge_prompt(&settings.system_prompt, &blocks);
        }
        // Native-format engines take the JSON schema; everyone else sees only
        // the catalog in the system prompt and replies in text.
        let wire_tools: &[Value] = if tool_capable { &tool_definitions } else { &[] };
        let body = build_request(&settings, request.model, &messages, &extra, wire_tools)?;
        let round_meter = RoundMeterGuard::new(
            state.meter.clone(),
            request.engine,
            request.model,
            request.thread_id,
        );
        // Give the meter an estimated prompt denominator before the engine
        // reports its own usage, skipping request plumbing and base64 images.
        let prompt_estimate = crate::metrics::estimate_request_prompt_tokens(&body);
        state
            .meter
            .set_prompt_tokens(&round_meter.id, prompt_estimate, false);
        let mut round_content = String::new();
        let mut round_reasoning = String::new();
        let mut round_calls: Vec<ToolCall> = Vec::new();
        let mut round_usage = Usage::default();
        let mut round_first_token = false;
        let mut round_finish_reason: Option<String> = None;
        if let Some(resolved) = provider_target.as_ref() {
            let adapted = crate::providers::adapt_chat_body(resolved, &settings, &body)?;
            let meter_id = round_meter.id.clone();
            let completion = crate::providers::stream_chat(
                client,
                resolved,
                &adapted,
                &request.cancel,
                |delta| {
                    let has_output = !delta.content.is_empty()
                        || !delta.reasoning.is_empty()
                        || !delta.tool_calls.is_empty();
                    if has_output {
                        if first_token_at.is_none() {
                            first_token_at = Some(now_seconds());
                        }
                        if !round_first_token {
                            round_first_token = true;
                            state.meter.first_token(&meter_id);
                        }
                    }
                    if !delta.content.is_empty() {
                        round_content.push_str(&delta.content);
                        state.meter.add_text(&meter_id, &delta.content);
                        if let Some(pipeline) = speech_pipeline.as_mut() {
                            pipeline.push(&delta.content);
                        }
                    }
                    if !delta.reasoning.is_empty() {
                        round_reasoning.push_str(&delta.reasoning);
                        state.meter.add_text(&meter_id, &delta.reasoning);
                    }
                    if !delta.tool_calls.is_empty() {
                        for call in &delta.tool_calls {
                            if let Some(name) = call.name.as_deref() {
                                state.meter.add_text(&meter_id, name);
                            }
                            if !call.arguments.is_empty() {
                                state.meter.add_text(&meter_id, &call.arguments);
                            }
                        }
                        merge_provider_tool_deltas(&mut round_calls, &delta.tool_calls);
                    }
                    if let Some(reason) = delta.finish_reason.as_deref() {
                        round_finish_reason = Some(reason.to_string());
                        finish_reason = Some(reason.to_string());
                    }
                    if let Some(usage) = delta.usage.as_ref() {
                        round_usage = Usage {
                            prompt_tokens: usage.prompt_tokens,
                            completion_tokens: usage.completion_tokens,
                            cached_tokens: usage.cached_tokens,
                            reasoning_tokens: usage.reasoning_tokens,
                        };
                        if round_usage.prompt_tokens > 0 {
                            state.meter.set_prompt_tokens(
                                &meter_id,
                                round_usage.prompt_tokens,
                                true,
                            );
                        }
                    }
                    if has_output {
                        state.emit(
                            "chat://delta",
                            json!({
                                "threadId": request.thread_id,
                                "turnId": request.turn_id,
                                "content": delta.content,
                                "reasoning": delta.reasoning,
                                "toolCalls": if delta.tool_calls.is_empty() {
                                    Vec::new()
                                } else {
                                    round_calls.clone()
                                },
                            }),
                        );
                        checkpoint.stream(
                            &content,
                            &round_content,
                            &reasoning,
                            &round_reasoning,
                            &all_calls,
                            &round_calls,
                            &all_results,
                        );
                    }
                },
            )
            .await?;
            if completion.interrupted || request.cancel.is_cancelled() {
                interrupted = true;
            }
            if !completion.content.is_empty() {
                round_content = completion.content;
            }
            if !completion.reasoning.is_empty() {
                round_reasoning = completion.reasoning;
            }
            if !completion.tool_calls.is_empty() {
                round_calls = completion.tool_calls;
            }
            if completion.usage.prompt_tokens > 0
                || completion.usage.completion_tokens > 0
                || completion.usage.cached_tokens > 0
                || completion.usage.reasoning_tokens.is_some()
            {
                round_usage = Usage {
                    prompt_tokens: completion.usage.prompt_tokens,
                    completion_tokens: completion.usage.completion_tokens,
                    cached_tokens: completion.usage.cached_tokens,
                    reasoning_tokens: completion.usage.reasoning_tokens,
                };
            }
            if let Some(reason) = completion.finish_reason {
                round_finish_reason = Some(reason.clone());
                finish_reason = Some(reason);
            }
        } else {
            let port = port.ok_or_else(|| "引擎没有可用端口".to_string())?;
            let response = match send_chat_request(state, client, port, &body).await {
                Ok(response) => response,
                Err(error) => {
                    round_meter.finish(0, 0, 0, None, Some(error.clone()));
                    return Err(error);
                }
            };
            if !response.status().is_success() {
                let status = response.status();
                let text = response.text().await.unwrap_or_default();
                let err = format!(
                    "引擎返回 {}：{}",
                    status.as_u16(),
                    text.chars().take(400).collect::<String>()
                );
                round_meter.finish(0, 0, 0, None, Some(err.clone()));
                return Err(err);
            }

            // SSE lines arrive on arbitrary TCP boundaries, so bytes are buffered
            // and decoded only once a full line is in hand; decoding each chunk on
            // its own would turn a split CJK/emoji character into U+FFFD and drop
            // the line as invalid JSON.
            let mut buffer: Vec<u8> = Vec::new();
            let mut stream = response.bytes_stream();
            let mut pending_content = String::new();
            let mut pending_reasoning = String::new();
            let mut pending_tools = false;
            let mut last_emit: Option<tokio::time::Instant> = None;

            macro_rules! flush_delta {
            () => {
                if !pending_content.is_empty() || !pending_reasoning.is_empty() || pending_tools {
                    let content_out = std::mem::take(&mut pending_content);
                    let reasoning_out = std::mem::take(&mut pending_reasoning);
                    let tools_out: &[ToolCall] = if pending_tools { &round_calls } else { &[] };
                    state.emit(
                        "chat://delta",
                        json!({
                            "threadId": request.thread_id,
                            "turnId": request.turn_id,
                            "content": content_out,
                            "reasoning": reasoning_out,
                            "toolCalls": tools_out,
                        }),
                    );
                    pending_tools = false;
                    last_emit = Some(tokio::time::Instant::now());
                    checkpoint.stream(
                        &content,
                        &round_content,
                        &reasoning,
                        &round_reasoning,
                        &all_calls,
                        &round_calls,
                        &all_results,
                    );
                }
            };
        }

            loop {
                let has_pending =
                    !pending_content.is_empty() || !pending_reasoning.is_empty() || pending_tools;
                let flush_at = last_emit
                    .map(|at| at + DELTA_FLUSH_INTERVAL)
                    .unwrap_or_else(tokio::time::Instant::now);

                tokio::select! {
                    _ = request.cancel.cancelled() => {
                        interrupted = true;
                        break;
                    }
                    _ = tokio::time::sleep_until(flush_at), if has_pending => {
                        flush_delta!();
                    }
                    chunk = stream.next() => {
                        let Some(chunk) = chunk else { break };
                        let chunk = chunk.map_err(|error| format!("读取流失败：{error}"))?;
                        buffer.extend_from_slice(&chunk);
                        while let Some(index) = buffer.iter().position(|byte| *byte == b'\n') {
                            let line = String::from_utf8_lossy(&buffer[..index])
                                .trim_end_matches('\r')
                                .to_string();
                            buffer.drain(..=index);
                            let Some(payload) = line.strip_prefix("data:") else { continue };
                            let payload = payload.trim();
                            if payload.is_empty() || payload == "[DONE]" {
                                continue;
                            }
                            let Ok(value) = serde_json::from_str::<Value>(payload) else { continue };
                            let delta = value
                                .get("choices")
                                .and_then(Value::as_array)
                                .and_then(|rows| rows.first())
                                .cloned()
                                .unwrap_or(Value::Null);
                            let piece = delta
                                .get("delta")
                                .and_then(|delta| delta.get("content"))
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            let reason = reasoning_text(delta.get("delta").unwrap_or(&Value::Null));
                            let delta_calls = delta
                                .get("delta")
                                .and_then(|delta| delta.get("tool_calls"))
                                .and_then(Value::as_array);
                            let has_calls = delta_calls.map(|rows| !rows.is_empty()).unwrap_or(false);
                            if !piece.is_empty() || !reason.is_empty() || has_calls {
                                if first_token_at.is_none() {
                                    first_token_at = Some(now_seconds());
                                }
                                if !round_first_token {
                                    round_first_token = true;
                                    state.meter.first_token(&round_meter.id);
                                }
                            }
                            if !piece.is_empty() {
                                round_content.push_str(piece);
                                pending_content.push_str(piece);
                                state.meter.add_text(&round_meter.id, piece);
                                if let Some(pipeline) = speech_pipeline.as_mut() {
                                    pipeline.push(piece);
                                }
                            }
                            if !reason.is_empty() {
                                round_reasoning.push_str(&reason);
                                pending_reasoning.push_str(&reason);
                                state.meter.add_text(&round_meter.id, &reason);
                            }
                            if let Some(delta_calls) = delta_calls {
                                if !delta_calls.is_empty() {
                                    for call in delta_calls {
                                        if let Some(function) = call.get("function") {
                                            if let Some(name) =
                                                function.get("name").and_then(Value::as_str)
                                            {
                                                state.meter.add_text(&round_meter.id, name);
                                            }
                                            if let Some(args) =
                                                function.get("arguments").and_then(Value::as_str)
                                            {
                                                state.meter.add_text(&round_meter.id, args);
                                            }
                                        }
                                    }
                                    merge_tool_calls(&mut round_calls, delta_calls);
                                    pending_tools = true;
                                }
                            }
                            if let Some(reason) = delta.get("finish_reason").and_then(Value::as_str) {
                                round_finish_reason = Some(reason.to_string());
                                finish_reason = Some(reason.to_string());
                            }
                            if let Some(raw_usage) = value.get("usage").filter(|usage| !usage.is_null()) {
                                round_usage = Usage::parse(raw_usage);
                                if round_usage.prompt_tokens > 0 {
                                    state.meter.set_prompt_tokens(
                                        &round_meter.id,
                                        round_usage.prompt_tokens,
                                        true,
                                    );
                                }
                            }
                        }
                        let ready_to_flush = last_emit
                            .map(|at| at.elapsed() >= DELTA_FLUSH_INTERVAL)
                            .unwrap_or(true);
                        if ready_to_flush {
                            flush_delta!();
                        }
                    }
                }
            }
            let tail = String::from_utf8_lossy(&buffer);
            if !interrupted && tail.trim().starts_with("data:") {
                if let Some(payload) = tail.trim().strip_prefix("data:") {
                    let payload = payload.trim();
                    if payload != "[DONE]" {
                        if let Ok(value) = serde_json::from_str::<Value>(payload) {
                            if let Some(choices) = value.get("choices").and_then(Value::as_array) {
                                if let Some(delta) =
                                    choices.first().and_then(|row| row.get("delta"))
                                {
                                    let piece =
                                        delta.get("content").and_then(Value::as_str).unwrap_or("");
                                    let reason = reasoning_text(delta);
                                    if (!piece.is_empty() || !reason.is_empty())
                                        && !round_first_token
                                    {
                                        if first_token_at.is_none() {
                                            first_token_at = Some(now_seconds());
                                        }
                                        state.meter.first_token(&round_meter.id);
                                    }
                                    if !piece.is_empty() {
                                        round_content.push_str(piece);
                                        pending_content.push_str(piece);
                                        state.meter.add_text(&round_meter.id, piece);
                                        if let Some(pipeline) = speech_pipeline.as_mut() {
                                            pipeline.push(piece);
                                        }
                                    }
                                    if !reason.is_empty() {
                                        round_reasoning.push_str(&reason);
                                        pending_reasoning.push_str(&reason);
                                        state.meter.add_text(&round_meter.id, &reason);
                                    }
                                }
                            }
                            if let Some(raw_usage) =
                                value.get("usage").filter(|usage| !usage.is_null())
                            {
                                round_usage = Usage::parse(raw_usage);
                                if round_usage.prompt_tokens > 0 {
                                    // The engine's count beats the meter's estimate
                                    // for the prefill bar's denominator.
                                    state.meter.set_prompt_tokens(
                                        &round_meter.id,
                                        round_usage.prompt_tokens,
                                        true,
                                    );
                                }
                            }
                        }
                    }
                }
            }
            if !interrupted
                && (!pending_content.is_empty() || !pending_reasoning.is_empty() || pending_tools)
            {
                let content_out = std::mem::take(&mut pending_content);
                let reasoning_out = std::mem::take(&mut pending_reasoning);
                let tools_out: &[ToolCall] = if pending_tools { &round_calls } else { &[] };
                state.emit(
                    "chat://delta",
                    json!({
                        "threadId": request.thread_id,
                        "turnId": request.turn_id,
                        "content": content_out,
                        "reasoning": reasoning_out,
                        "toolCalls": tools_out,
                    }),
                );
            }
        }

        let round_completion = if round_usage.completion_tokens > 0 {
            round_usage.completion_tokens
        } else {
            estimate_tokens(&round_content)
                + estimate_tokens(&round_reasoning)
                + round_calls
                    .iter()
                    .map(|call| estimate_tokens(&call.name) + estimate_tokens(&call.arguments))
                    .sum::<u64>()
        };
        round_meter.finish(
            round_usage.prompt_tokens,
            round_completion,
            round_usage.cached_tokens,
            round_finish_reason,
            if interrupted {
                Some("interrupted".into())
            } else {
                None
            },
        );

        // Text-protocol engines answer with a ```tool block mixed into the
        // prose. Pull the calls out before the visible text is accumulated, so
        // the transcript never shows the wire format the model was taught.
        let mut raw_text_calls = false;
        let mut raw_content = String::new();
        if !interrupted && tools_enabled && round_calls.is_empty() {
            if let Some(raw) = apply_text_protocol(&mut round_content, &mut round_calls) {
                raw_content = raw;
                raw_text_calls = true;
            }
        }
        if !round_content.is_empty() {
            if !content.is_empty() {
                content.push_str("\n\n");
            }
            content.push_str(&round_content);
        }
        if !round_reasoning.is_empty() {
            if !reasoning.is_empty() {
                reasoning.push_str("\n\n");
            }
            reasoning.push_str(&round_reasoning);
        }
        usage.merge_round(round_usage);

        if interrupted || !tools_enabled || round_calls.is_empty() {
            if interrupted {
                // Cancelled mid-stream: these calls were never executed (their
                // arguments may even be cut off), so they have no tool response
                // to replay and would poison the next request.
                round_calls.clear();
            }
            all_calls.extend(round_calls);
            checkpoint.sync(&content, &reasoning, &all_calls, &[], &all_results, &[]);
            break;
        }

        let mut round_results: Vec<ToolResult> = Vec::new();
        for call in &round_calls {
            state.emit(
                "chat://tool",
                json!({
                    "threadId": request.thread_id,
                    "turnId": request.turn_id,
                    "call": call,
                    "status": "running",
                }),
            );
            let outcome = execute_call(
                state,
                request.thread_id,
                request.turn_id,
                request.engine,
                request.model,
                &turn_images,
                image_allowance,
                speech_allowance,
                request.voice_replies,
                call,
                &request.cancel,
            )
            .await;
            if !outcome.images.is_empty() {
                image_allowance = image_allowance.saturating_sub(outcome.images.len());
                generated_images.extend(outcome.images.iter().cloned());
                if let Some(note) = outcome.note.clone() {
                    generated_note = Some(note);
                }
                if outcome.image_seed.is_some() {
                    generated_image_seed = outcome.image_seed;
                }
                if outcome.image_model.is_some() {
                    generated_image_model = outcome.image_model;
                }
            }
            if !outcome.speech.is_empty() {
                speech_allowance = speech_allowance.saturating_sub(outcome.speech.len());
                generated_speech.extend(outcome.speech.iter().cloned());
                if let Some(note) = outcome.speech_note.clone() {
                    speech_note = Some(note);
                }
                if let Some(text) = outcome.speech_text.clone() {
                    speech_text = Some(text);
                }
            }
            // Helper calls ran on their own runtime; the foreground engine was
            // never swapped, so only the phase line needs clearing.
            if call.name == crate::images::TOOL_NAME
                || call.name == crate::tts::TOOL_NAME
                || call.name == crate::voices::TOOL_PREVIEW
            {
                state.emit(
                    "chat://phase",
                    json!({"threadId": request.thread_id, "turnId": request.turn_id, "phase": ""}),
                );
            }
            let result = outcome.content;
            state.emit(
                "chat://tool",
                json!({
                    "threadId": request.thread_id,
                    "turnId": request.turn_id,
                    "call": call,
                    "status": "done",
                    "result": result.chars().take(4000).collect::<String>(),
                }),
            );
            round_results.push(ToolResult {
                call_id: call.id.clone(),
                content: result,
            });
            checkpoint.sync(
                &content,
                &reasoning,
                &all_calls,
                &round_calls,
                &all_results,
                &round_results,
            );
            if request.cancel.is_cancelled() {
                interrupted = true;
                break;
            }
        }
        if interrupted {
            // Cancelled while a call was still running: results are pushed in
            // call order, so keeping that prefix leaves every assistant
            // tool_call paired with its tool response. Strict engines reject
            // the whole conversation when one is missing.
            round_calls.truncate(round_results.len());
        }
        if raw_text_calls {
            // The text protocol has no wire-level call/result pairing: replay
            // the model's own block, then hand each result back as a user turn,
            // the same shape the native app sends.
            extra.push(json!({"role": "assistant", "content": raw_content}));
            for (index, result) in round_results.iter().enumerate() {
                let name = round_calls
                    .get(index)
                    .map(|call| call.name.as_str())
                    .unwrap_or("tool");
                extra.push(json!({
                    "role": "user",
                    "content": format!("工具 {name} 的结果（{}）：\n{}", result.call_id, result.content),
                }));
            }
        } else {
            let mut assistant_row = json!({
                "role": "assistant",
                "tool_calls": round_calls.iter().map(|call| json!({
                    "id": call.id,
                    "type": "function",
                    "function": {"name": call.name, "arguments": call.arguments}
                })).collect::<Vec<_>>()
            });
            if !round_content.is_empty() {
                assistant_row["content"] = Value::String(round_content);
            }
            extra.push(assistant_row);
            for result in &round_results {
                extra.push(json!({
                    "role": "tool",
                    "tool_call_id": result.call_id,
                    "content": result.content,
                }));
            }
        }
        all_results.extend(round_results);
        all_calls.extend(round_calls);
        checkpoint.sync(&content, &reasoning, &all_calls, &[], &all_results, &[]);
        if interrupted {
            break;
        }
    }

    let elapsed = (now_seconds() - started).max(0.0);
    let first_token_seconds = first_token_at.map(|at| (at - started).max(0.0));
    // The text is complete; let the last sentence finish synthesizing and
    // collect the WAVs in speaking order. Speech has its own meter, so the chat
    // timing above already excludes this wait.
    let mut speech_played = false;
    if let Some(pipeline) = speech_pipeline.take() {
        let streamed = pipeline.finish().await;
        speech_played = streamed.played;
        if generated_speech.is_empty() {
            generated_speech = streamed.paths;
            if speech_note.is_none() {
                speech_note = streamed.note;
            }
        }
    }
    Ok(StreamOutcome {
        seconds: elapsed,
        content,
        reasoning,
        tool_calls: all_calls,
        tool_results: all_results,
        image_paths: generated_images,
        image_note: generated_note,
        image_seed: generated_image_seed,
        image_model: generated_image_model,
        speech_paths: generated_speech,
        speech_note,
        speech_text,
        speech_played,
        prompt_tokens: usage.prompt_tokens,
        completion_tokens: usage.completion_tokens,
        cached_tokens: usage.cached_tokens,
        reasoning_tokens: usage.reasoning_tokens,
        first_token_seconds,
        finish_reason,
        interrupted,
    })
}

struct CallOutcome {
    content: String,
    /// Images this call produced, already saved under the support directory.
    images: Vec<String>,
    /// Caption for those images (canvas and count).
    note: Option<String>,
    image_seed: Option<u64>,
    image_model: Option<String>,
    /// WAVs this call produced, plus the caption and spoken text.
    speech: Vec<String>,
    speech_note: Option<String>,
    speech_text: Option<String>,
}

impl CallOutcome {
    fn text(content: String) -> Self {
        Self {
            content,
            images: Vec::new(),
            note: None,
            image_seed: None,
            image_model: None,
            speech: Vec::new(),
            speech_note: None,
            speech_text: None,
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn execute_call(
    state: &Arc<crate::state::AppState>,
    thread_id: &str,
    turn_id: &str,
    chat_engine: &str,
    chat_model: &str,
    turn_images: &[String],
    image_allowance: usize,
    speech_allowance: usize,
    voice_replies: bool,
    call: &ToolCall,
    cancel: &CancellationToken,
) -> CallOutcome {
    if call.name == crate::images::TOOL_NAME {
        // Not a filesystem tool: it works without a workspace because the
        // engine and the image models are global.
        let args: Value = serde_json::from_str(&call.arguments).unwrap_or(Value::Null);
        return match crate::images::run_tool(
            state,
            &args,
            turn_images,
            image_allowance,
            thread_id,
            turn_id,
            chat_engine,
            chat_model,
            cancel,
        )
        .await
        {
            Ok(generated) => {
                let extra_identity = if generated.auto_saved_identity {
                    "已同时把第一张成图与该 seed/模型锁定为你的官方形象照证据。"
                } else {
                    ""
                };
                CallOutcome {
                    content: format!(
                        "已生成 {} 张图片（{}；seed: {}；模型: {}）：{}。{extra_identity}图片已自动附在你的回复里，不要重复调用。",
                        generated.paths.len(),
                        generated.note,
                        generated.seed,
                        generated.model,
                        generated.paths.join("、")
                    ),
                    images: generated.paths,
                    note: Some(generated.note),
                    image_seed: Some(generated.seed),
                    image_model: Some(generated.model),
                    speech: Vec::new(),
                    speech_note: None,
                    speech_text: None,
                }
            }
            Err(error) => CallOutcome::text(format!("画图失败：{error}")),
        };
    }
    if call.name == crate::tts::TOOL_NAME {
        // A cached prompt from an older turn may still teach the model the
        // text protocol. Voice mode synthesizes the final answer itself, so
        // refuse the tool instead of splitting the answer into caption + WAV.
        if voice_replies {
            return CallOutcome::text(
                "本对话已开启语音回复，最终正文会自动合成为语音，不需要调用 generate_speech。直接写最终回答。"
                    .into(),
            );
        }
        // Speech is global like drawing: no workspace required, and the
        // dedicated helper keeps the foreground model loaded.
        let args: Value = serde_json::from_str(&call.arguments).unwrap_or(Value::Null);
        return match crate::tts::run_tool(
            state,
            &args,
            speech_allowance,
            thread_id,
            turn_id,
            cancel,
        )
        .await
        {
            Ok(generated) => CallOutcome {
                content: format!(
                    "语音已生成（{}），已作为可播放的语音消息附在你的回复里。不要重复朗读同一段文字。",
                    generated.note
                ),
                images: Vec::new(),
                note: None,
                image_seed: None,
                image_model: None,
                speech: generated.paths,
                speech_note: Some(generated.note),
                speech_text: Some(generated.text),
            },
            Err(error) => CallOutcome::text(format!("语音生成失败：{error}")),
        };
    }
    if crate::personas::is_persona_tool(&call.name) {
        return CallOutcome::text(crate::personas::execute_tool(state, thread_id, call));
    }
    if crate::voices::is_voice_tool(&call.name) {
        let outcome = crate::voices::execute_tool(
            state,
            thread_id,
            turn_id,
            speech_allowance,
            voice_replies,
            call,
            cancel,
        )
        .await;
        return CallOutcome {
            content: outcome.content,
            images: Vec::new(),
            note: None,
            image_seed: None,
            image_model: None,
            speech: outcome.speech,
            speech_note: outcome.speech_note,
            speech_text: outcome.speech_text,
        };
    }
    if crate::personas::is_identity_tool(&call.name) {
        return CallOutcome::text(crate::personas::execute_identity_tool(
            state,
            thread_id,
            turn_images,
            call,
        ));
    }
    // 工具箱配方是之前唯一的兜底分支；它随插件能力一起移除了。没有工具认领的
    // 调用要说清楚，不能让模型以为调用成功了。
    CallOutcome::text(format!("没有名为 {} 的工具。", call.name))
}

pub(crate) fn merge_prompt(base: &str, blocks: &[String]) -> String {
    let mut prompt = base.trim().to_string();
    for block in blocks
        .iter()
        .map(|block| block.trim())
        .filter(|block| !block.is_empty())
    {
        if !prompt.is_empty() {
            prompt.push_str("\n\n");
        }
        prompt.push_str(block);
    }
    prompt
}

fn weekday_zh(day: Weekday) -> &'static str {
    match day {
        Weekday::Mon => "周一",
        Weekday::Tue => "周二",
        Weekday::Wed => "周三",
        Weekday::Thu => "周四",
        Weekday::Fri => "周五",
        Weekday::Sat => "周六",
        Weekday::Sun => "周日",
    }
}

pub(crate) fn current_time_context() -> String {
    let now = Local::now();
    format!(
        "【当前时间基准】今天是 {}（{}），本机时区 UTC{}。每条用户消息开头带有发送时间标签（如 [2026-12-04 周五 17:05]），这就是用户说话时的真实本地时间；请自然感知当前早晚、饭点、周末与多轮间隔，不必在回复里刻意重复时间戳。",
        now.format("%Y-%m-%d"),
        weekday_zh(now.weekday()),
        now.format("%:z"),
    )
}

fn format_user_timestamp(created_at: Option<f64>) -> Option<String> {
    let ts = created_at.filter(|value| value.is_finite() && *value > 0.0)?;
    let dt = DateTime::from_timestamp(ts as i64, 0)?.with_timezone(&Local);
    Some(format!(
        "[{} {} {}]",
        dt.format("%Y-%m-%d"),
        weekday_zh(dt.weekday()),
        dt.format("%H:%M")
    ))
}

pub(crate) fn build_request(
    settings: &crate::settings::Settings,
    model: &str,
    messages: &[ChatMessage],
    extra: &[Value],
    tools: &[Value],
) -> Result<Value, String> {
    let mut rows: Vec<Value> = Vec::new();
    if !settings.system_prompt.trim().is_empty() {
        rows.push(json!({"role": "system", "content": settings.system_prompt.trim()}));
    }
    for message in messages {
        if message.role == "assistant" && message.is_empty_assistant() {
            continue;
        }
        if message.role == "tool" {
            let Some(call_id) = message
                .tool_results
                .first()
                .map(|result| result.call_id.clone())
            else {
                continue;
            };
            rows.push(json!({"role": "tool", "tool_call_id": call_id, "content": message.content}));
            continue;
        }
        if !message.tool_calls.is_empty() {
            // Older builds persisted cancelled tool rounds with every call but
            // only the results that ran. Replaying an assistant tool_calls row
            // without its tool response makes strict engines reject the whole
            // conversation, so only complete pairs go out.
            let paired: Vec<&ToolCall> = message
                .tool_calls
                .iter()
                .filter(|call| {
                    message
                        .tool_results
                        .iter()
                        .any(|result| result.call_id == call.id)
                })
                .collect();
            if !paired.is_empty() {
                let calls: Vec<Value> = paired
                    .iter()
                    .map(|call| {
                        json!({
                            "id": call.id,
                            "type": "function",
                            "function": {"name": call.name, "arguments": call.arguments}
                        })
                    })
                    .collect();
                let mut row = json!({"role": "assistant", "tool_calls": calls});
                if !message.content.is_empty() {
                    row["content"] = Value::String(message.content.clone());
                }
                rows.push(row);
                for result in &message.tool_results {
                    if paired.iter().any(|call| call.id == result.call_id) {
                        rows.push(json!({
                            "role": "tool",
                            "tool_call_id": result.call_id,
                            "content": result.content,
                        }));
                    }
                }
                continue;
            }
        }
        let content = message.content.clone();
        if content.is_empty()
            && message.user_image_paths.is_empty()
            && message.user_files.is_empty()
        {
            continue;
        }
        let stamp = if message.role == "user" {
            format_user_timestamp(message.created_at)
        } else {
            None
        };
        if message.user_image_paths.is_empty() && message.user_files.is_empty() {
            let final_content = match stamp {
                Some(tag) => format!("{tag}\n{content}"),
                None => content,
            };
            rows.push(json!({"role": message.role, "content": final_content}));
        } else {
            let mut parts: Vec<Value> = Vec::new();
            let text_part = match (stamp, content.is_empty()) {
                (Some(tag), false) => Some(format!("{tag}\n{content}")),
                (Some(tag), true) => Some(tag),
                (None, false) => Some(content),
                (None, true) => None,
            };
            if let Some(text) = text_part {
                parts.push(json!({"type": "text", "text": text}));
            }
            for attachment in message.user_files.iter().take(4) {
                parts.push(json!({"type": "text", "text": attachment_block(attachment)}));
            }
            for path in message.user_image_paths.iter().take(4) {
                if let Some(url) = image_data_url(path) {
                    parts.push(json!({"type": "image_url", "image_url": {"url": url}}));
                }
            }
            rows.push(json!({"role": message.role, "content": parts}));
        }
    }

    rows.extend(extra.iter().cloned());
    let mut body = json!({
        "model": model,
        "messages": rows,
        "stream": true,
        "stream_options": {"include_usage": true},
        "temperature": settings.temperature,
        "top_p": settings.top_p,
        "top_k": settings.top_k,
        "min_p": settings.min_p,
        "presence_penalty": settings.presence_penalty,
        "repetition_penalty": settings.repetition_penalty,
    });
    if settings.max_tokens > 0 {
        body["max_tokens"] = json!(settings.max_tokens);
    }
    if let Some(effort) = settings.effective_reasoning_effort() {
        body["reasoning_effort"] = json!(effort);
    }
    if !tools.is_empty() {
        body["tools"] = json!(tools);
        body["tool_choice"] = json!("auto");
    }
    Ok(body)
}

/// 文本/代码附件的正文块；读失败时也让模型知道用户附了什么，而不是静默丢弃。
pub(crate) fn attachment_block(attachment: &UserAttachment) -> String {
    let name = if attachment.name.is_empty() {
        Path::new(&attachment.path)
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| attachment.path.clone())
    } else {
        attachment.name.clone()
    };
    match crate::attachments::read_text(Path::new(&attachment.path)) {
        Ok(text) => format!("附件 `{name}` 的正文：\n{text}"),
        Err(error) => format!("附件 `{name}` 读取失败：{error}"),
    }
}

fn image_data_url(path: &str) -> Option<String> {
    let data = std::fs::read(path).ok()?;
    if data.len() > 24 * 1024 * 1024 {
        return None;
    }
    let mime = match path.rsplit('.').next()?.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => "image/png",
    };
    let encoded = base64::engine::general_purpose::STANDARD.encode(data);
    Some(format!("data:{mime};base64,{encoded}"))
}

fn reasoning_text(delta: &Value) -> String {
    if let Some(text) = delta
        .get("reasoning_content")
        .or_else(|| delta.get("reasoning"))
        .or_else(|| delta.get("thinking"))
        .and_then(Value::as_str)
    {
        return text.to_string();
    }
    if let Some(rows) = delta.get("reasoning_details").and_then(Value::as_array) {
        for row in rows {
            if let Some(text) = row
                .get("text")
                .or_else(|| row.get("content"))
                .or_else(|| row.get("reasoning"))
                .and_then(Value::as_str)
            {
                return text.to_string();
            }
        }
    }
    String::new()
}

fn merge_tool_calls(calls: &mut Vec<ToolCall>, deltas: &[Value]) {
    for delta in deltas {
        let index = delta
            .get("index")
            .and_then(Value::as_u64)
            .map(|value| value as usize)
            .unwrap_or(calls.len().saturating_sub(1));
        while calls.len() <= index {
            calls.push(ToolCall::default());
        }
        let target = &mut calls[index];
        if let Some(id) = delta.get("id").and_then(Value::as_str) {
            if !id.is_empty() {
                target.id = id.to_string();
            }
        }
        if let Some(function) = delta.get("function") {
            if let Some(name) = function.get("name").and_then(Value::as_str) {
                if !name.is_empty() {
                    target.name = name.to_string();
                }
            }
            if let Some(arguments) = function.get("arguments").and_then(Value::as_str) {
                target.arguments.push_str(arguments);
            }
        }
    }
}

fn merge_provider_tool_deltas(
    calls: &mut Vec<ToolCall>,
    deltas: &[crate::providers::ToolCallDelta],
) {
    for delta in deltas {
        let index = delta.index.min(calls.len().saturating_add(1) + 64);
        while calls.len() <= index {
            calls.push(ToolCall::default());
        }
        let target = &mut calls[index];
        if let Some(id) = delta.id.as_deref().filter(|id| !id.is_empty()) {
            target.id = id.to_string();
        }
        if let Some(name) = delta.name.as_deref().filter(|name| !name.is_empty()) {
            target.name = name.to_string();
        }
        target.arguments.push_str(&delta.arguments);
    }
}

fn estimate_tokens(text: &str) -> u64 {
    // Conservative live estimate for the meter; the final usage block overrides
    // it whenever the engine reports one.
    let chars = text.chars().count() as u64;
    chars.div_ceil(3).max(1)
}

#[derive(Debug, Default)]
struct Usage {
    prompt_tokens: u64,
    completion_tokens: u64,
    cached_tokens: u64,
    reasoning_tokens: Option<u64>,
}

impl Usage {
    fn parse(value: &Value) -> Self {
        let prompt = value
            .get("prompt_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let completion = value
            .get("completion_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let cached = value
            .get("prompt_tokens_details")
            .and_then(|details| details.get("cached_tokens"))
            .and_then(Value::as_u64)
            .or_else(|| {
                value
                    .get("input_tokens_details")
                    .and_then(|details| details.get("cached_tokens"))
                    .and_then(Value::as_u64)
            })
            .unwrap_or(0);
        let reasoning = value
            .get("completion_tokens_details")
            .and_then(|details| details.get("reasoning_tokens"))
            .and_then(Value::as_u64);
        Self {
            prompt_tokens: prompt,
            completion_tokens: completion,
            cached_tokens: cached,
            reasoning_tokens: reasoning,
        }
    }

    /// Fold one upstream round into the turn totals. Prompt and cached are
    /// taken as a pair from the latest round that reported usage: prompt is the
    /// context size we show, and summing cached hits across rounds would count
    /// each round's re-sent context again, pushing the KV hit rate past 100%.
    /// Completion tokens are genuinely additive, so they are summed.
    fn merge_round(&mut self, round: Self) {
        if round.prompt_tokens > 0 {
            self.prompt_tokens = round.prompt_tokens;
            self.cached_tokens = round.cached_tokens;
        }
        self.completion_tokens = self
            .completion_tokens
            .saturating_add(round.completion_tokens);
        if round.reasoning_tokens.is_some() {
            self.reasoning_tokens =
                Some(self.reasoning_tokens.unwrap_or(0) + round.reasoning_tokens.unwrap_or(0));
        }
    }
}

impl Default for StreamOutcome {
    fn default() -> Self {
        Self {
            seconds: 0.0,
            content: String::new(),
            reasoning: String::new(),
            tool_calls: Vec::new(),
            tool_results: Vec::new(),
            image_paths: Vec::new(),
            image_note: None,
            image_seed: None,
            image_model: None,
            speech_paths: Vec::new(),
            speech_note: None,
            speech_text: None,
            speech_played: false,
            prompt_tokens: 0,
            completion_tokens: 0,
            cached_tokens: 0,
            reasoning_tokens: None,
            first_token_seconds: None,
            finish_reason: None,
            interrupted: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(role: &str, content: &str) -> ChatMessage {
        ChatMessage {
            role: role.into(),
            content: content.into(),
            ..ChatMessage::default()
        }
    }

    fn temp_paths() -> Paths {
        let root =
            std::env::temp_dir().join(format!("flashcat-chat-test-{}", uuid::Uuid::new_v4()));
        Paths {
            home: root.clone(),
            support: root.clone(),
            logs: root,
        }
    }

    #[test]
    fn tool_rounds_keep_the_cache_hit_rate_bounded() {
        let mut usage = Usage::default();
        // Round 1: a fresh 400-token prompt with no prefix cache.
        usage.merge_round(Usage {
            prompt_tokens: 400,
            completion_tokens: 10,
            cached_tokens: 0,
            reasoning_tokens: None,
        });
        // Round 2 re-sends that context plus the tool result. Summing cached
        // across rounds would report 380 cached / 700 prompt, and the turn's
        // final prompt (700) would still be smaller than the sum.
        usage.merge_round(Usage {
            prompt_tokens: 700,
            completion_tokens: 20,
            cached_tokens: 380,
            reasoning_tokens: Some(5),
        });
        assert_eq!(usage.prompt_tokens, 700);
        assert!(usage.cached_tokens <= usage.prompt_tokens);
        assert_eq!(usage.cached_tokens, 380);
        assert_eq!(usage.completion_tokens, 30);
        assert_eq!(usage.reasoning_tokens, Some(5));
    }

    #[test]
    fn a_round_without_usage_keeps_the_last_reported_pair() {
        let mut usage = Usage::default();
        usage.merge_round(Usage {
            prompt_tokens: 500,
            completion_tokens: 7,
            cached_tokens: 450,
            reasoning_tokens: None,
        });
        usage.merge_round(Usage::default());
        assert_eq!(usage.prompt_tokens, 500);
        assert_eq!(usage.cached_tokens, 450);
        assert_eq!(usage.completion_tokens, 7);
    }

    #[test]
    fn permission_modes_normalize_and_map_to_omp_flags() {
        assert_eq!(normalize_permission_mode("auto"), "auto");
        assert_eq!(normalize_permission_mode("full"), "full");
        assert_eq!(normalize_permission_mode("unknown"), "ask");
        assert_eq!(omp_approval_mode("ask"), "always-ask");
        assert_eq!(omp_approval_mode("auto"), "yolo");
        assert_eq!(omp_approval_mode("full"), "yolo");
    }

    #[test]
    fn new_thread_normalizes_agent_on_create_and_reuse() {
        let paths = temp_paths();
        let store = ChatStore::load(&paths);
        let omp = store.new_thread(None, Some("omp"));
        assert_eq!(omp.agent, "omp");
        // 复用空白草稿时显式 mina 把归属拉回，不带着 omp 回来。
        let mina = store.new_thread(None, Some("mina"));
        assert_eq!(mina.id, omp.id);
        assert_eq!(mina.agent, "mina");
        // 缺省 agent 也归一化到 mina。
        let plain = store.new_thread(None, None);
        assert_eq!(plain.id, omp.id);
        assert_eq!(plain.agent, "mina");
    }

    #[test]
    fn new_chat_reuses_the_blank_conversation() {
        let paths = temp_paths();
        let store = ChatStore::load(&paths);
        let first = store.new_thread(None, None);
        let second = store.new_thread(Some("/tmp/workspace".into()), None);
        assert_eq!(first.id, second.id);
        assert_eq!(second.workspace_id.as_deref(), Some("/tmp/workspace"));
        assert_eq!(store.snapshot().threads.len(), 1);
        let _ = std::fs::remove_dir_all(&paths.support);
    }

    #[test]
    fn turn_checkpoint_tool_round_keeps_round_text_once() {
        let paths = temp_paths();
        let store = ChatStore::load(&paths);
        let thread = store.new_thread(None, None);
        let assistant = ChatMessage::assistant("mlx-serve".into());
        let turn_id = assistant.id.clone();
        store.append(
            &thread.id,
            ChatMessage::user("q".into(), None, Vec::new(), Vec::new()),
        );
        store.append(&thread.id, assistant);
        // run_turn 工具循环的形状：正文/思考已合并进累加器，本轮只补调用与结果。
        let mut checkpoint = TurnCheckpoint::new(&store, &thread.id, &turn_id);
        checkpoint.sync(
            "第一轮\n\n本轮正文",
            "本轮思考",
            &[ToolCall {
                id: "c1".into(),
                name: "generate_images".into(),
                arguments: "{}".into(),
            }],
            &[ToolCall {
                id: "c2".into(),
                name: "read_file".into(),
                arguments: "{}".into(),
            }],
            &[],
            &[ToolResult {
                call_id: "c2".into(),
                content: "ok".into(),
            }],
        );
        let stored = store.message(&thread.id, &turn_id).unwrap();
        assert_eq!(stored.content, "第一轮\n\n本轮正文");
        assert_eq!(stored.reasoning.as_deref(), Some("本轮思考"));
        assert_eq!(stored.tool_calls.len(), 2);
        assert_eq!(stored.tool_results.len(), 1);
        // 流式中的检查点：本轮正文尚未合并，由 join_round 拼一次。
        checkpoint.stream("第一轮", "本轮正文", "", "本轮思考", &[], &[], &[]);
        let stored = store.message(&thread.id, &turn_id).unwrap();
        assert_eq!(stored.content, "第一轮\n\n本轮正文");
        assert_eq!(stored.reasoning.as_deref(), Some("本轮思考"));
        let _ = std::fs::remove_dir_all(&paths.support);
    }

    #[test]
    fn update_streaming_checkpoint_survives_a_restart() {
        let paths = temp_paths();
        let store = ChatStore::load(&paths);
        let thread = store.new_thread(None, None);
        let user = ChatMessage::user("核对一下表".into(), None, Vec::new(), Vec::new());
        let assistant = ChatMessage::assistant("mlx-serve".into());
        let turn_id = assistant.id.clone();
        store.append(&thread.id, user);
        store.append(&thread.id, assistant);
        // 回合进行中的检查点：思考、半截正文、已解析的工具调用。
        store.update_streaming(
            &thread.id,
            &turn_id,
            "部分回答".into(),
            "思考中".into(),
            vec![ToolCall {
                id: "call-1".into(),
                name: "generate_images".into(),
                arguments: "{\"prompt\":".into(),
            }],
            Vec::new(),
        );
        // App 重启：检查点内容仍在，streaming 被 load 标成 interrupted。
        let reopened = ChatStore::load(&paths);
        let stored = reopened
            .thread_messages(&thread.id)
            .into_iter()
            .find(|message| message.id == turn_id)
            .expect("checkpointed message");
        assert_eq!(stored.content, "部分回答");
        assert_eq!(stored.reasoning.as_deref(), Some("思考中"));
        assert_eq!(stored.tool_calls.len(), 1);
        assert_eq!(stored.tool_calls[0].arguments, "{\"prompt\":");
        assert!(stored.tool_results.is_empty());
        assert!(!stored.streaming);
        assert!(stored.interrupted);
        // 检查点不能把空壳之外的消息一起动掉。
        let messages = reopened.thread_messages(&thread.id);
        assert_eq!(messages[0].content, "核对一下表");
        let _ = std::fs::remove_dir_all(&paths.support);
    }

    #[test]
    fn strip_media_path_clears_every_reference_and_persists() {
        let paths = temp_paths();
        let store = ChatStore::load(&paths);
        let thread = store.new_thread(None, None);
        std::fs::create_dir_all(paths.support.join("images")).unwrap();
        std::fs::create_dir_all(paths.support.join("videos")).unwrap();
        let image = paths.support.join("images/a.png");
        let second = paths.support.join("images/b.png");
        let video = paths.support.join("videos/c.mp4");
        std::fs::write(&image, b"png").unwrap();
        std::fs::write(&video, b"mp4").unwrap();
        let image_str = image.display().to_string();
        let second_str = second.display().to_string();
        let video_str = video.display().to_string();
        let mut message = ChatMessage::assistant("mlx-serve".into());
        message.image_paths = vec![image_str.clone(), second_str.clone()];
        message.image_path = Some(image_str.clone());
        message.video_path = Some(video_str.clone());
        store.append(&thread.id, message);
        let resolved = image.canonicalize().unwrap();
        assert!(store.strip_media_path(&image_str, &resolved));
        let threads: Vec<ChatThread> =
            serde_json::from_str(&std::fs::read_to_string(paths.history_file()).unwrap()).unwrap();
        let stored = &threads[0].messages[0];
        assert_eq!(stored.image_paths, vec![second_str]);
        assert_eq!(stored.image_path, None);
        // 视频引用属于另一个文件，剥离图片路径不该动它。
        assert_eq!(stored.video_path.as_deref(), Some(video_str.as_str()));
        let conversation: Vec<ChatMessage> =
            serde_json::from_str(&std::fs::read_to_string(paths.conversation_file()).unwrap())
                .unwrap();
        assert_eq!(conversation[0].image_paths.len(), 1);
        assert!(!store.strip_media_path(&image_str, &resolved));
        // 同一消息里的 video_path 只有剥离视频路径时才清掉。
        let resolved_video = video.canonicalize().unwrap();
        assert!(store.strip_media_path(&video_str, &resolved_video));
        let threads: Vec<ChatThread> =
            serde_json::from_str(&std::fs::read_to_string(paths.history_file()).unwrap()).unwrap();
        assert_eq!(threads[0].messages[0].video_path, None);
        let _ = std::fs::remove_dir_all(&paths.support);
    }

    #[test]
    fn strip_media_path_matches_a_symlinked_spelling() {
        let paths = temp_paths();
        let store = ChatStore::load(&paths);
        let thread = store.new_thread(None, None);
        std::fs::create_dir_all(paths.support.join("images")).unwrap();
        let real = paths.support.join("images/real.png");
        let link = paths.support.join("images/link.png");
        std::fs::write(&real, b"png").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let mut message = ChatMessage::assistant("mlx-serve".into());
        // 历史里存的是真实路径，删除请求给的是符号链接写法。
        message.image_paths = vec![real.display().to_string()];
        store.append(&thread.id, message);
        let resolved = link.canonicalize().unwrap();
        assert!(store.strip_media_path(&link.display().to_string(), &resolved));
        let threads: Vec<ChatThread> =
            serde_json::from_str(&std::fs::read_to_string(paths.history_file()).unwrap()).unwrap();
        assert_eq!(threads[0].messages[0].image_paths.len(), 0);
        let _ = std::fs::remove_dir_all(&paths.support);
    }

    #[test]
    fn a_new_thread_starts_without_a_placeholder_title() {
        let paths = temp_paths();
        let store = ChatStore::load(&paths);
        let blank = store.new_thread(None, None);
        assert_eq!(blank.title, "");
        assert_eq!(store.thread_title(&blank.id).as_deref(), Some(""));
        let _ = std::fs::remove_dir_all(&paths.support);
    }

    #[test]
    fn a_generated_title_only_fills_a_blank_title() {
        let paths = temp_paths();
        let store = ChatStore::load(&paths);
        let thread = store.new_thread(None, None);
        store.append(
            &thread.id,
            ChatMessage::user("帮我看看这个报错".into(), None, Vec::new(), Vec::new()),
        );
        assert_eq!(store.thread_title(&thread.id).as_deref(), Some(""));
        assert_eq!(
            store
                .set_generated_title(&thread.id, "排查报错原因")
                .as_deref(),
            Some("排查报错原因")
        );
        assert_eq!(store.set_generated_title(&thread.id, "覆盖标题"), None);
        assert_eq!(
            store.thread_title(&thread.id).as_deref(),
            Some("排查报错原因")
        );
        let _ = std::fs::remove_dir_all(&paths.support);
    }

    #[test]
    fn generated_titles_drop_wrappers_and_trailing_punctuation() {
        assert_eq!(clean_title("「排查报错原因。」"), "排查报错原因");
        assert_eq!(clean_title("标题：**整理对话历史**\n说明"), "整理对话历史");
        assert_eq!(clean_title("Title: \"Fix build error\""), "Fix build error");
        assert_eq!(clean_title(""), "");
        let long = "长".repeat(30);
        assert_eq!(clean_title(&long), format!("{}…", "长".repeat(24)));
    }

    #[test]
    fn resolve_thread_targets_explicit_background_thread() {
        let paths = temp_paths();
        let store = ChatStore::load(&paths);
        let a = store.new_thread(None, None);
        store.append(
            &a.id,
            ChatMessage::user("first".into(), None, Vec::new(), Vec::new()),
        );
        let b = store.new_thread(None, None);
        store.append(
            &b.id,
            ChatMessage::user("second".into(), None, Vec::new(), Vec::new()),
        );
        let resolved = store.resolve_thread(Some(&a.id), None).unwrap();
        assert_eq!(resolved.id, a.id);
        let _ = std::fs::remove_dir_all(&paths.support);
    }

    #[test]
    fn resolve_thread_rejects_missing_thread() {
        let paths = temp_paths();
        let store = ChatStore::load(&paths);
        let result = store.resolve_thread(Some("missing"), None);
        assert!(result.is_err());
        let _ = std::fs::remove_dir_all(&paths.support);
    }

    #[test]
    fn append_on_background_thread_does_not_pollute_active_conversation() {
        let paths = temp_paths();
        let store = ChatStore::load(&paths);
        let a = store.new_thread(None, None);
        store.append(
            &a.id,
            ChatMessage::user("a-init".into(), None, Vec::new(), Vec::new()),
        );
        let b = store.new_thread(None, None);
        store.append(
            &b.id,
            ChatMessage::user("b-init".into(), None, Vec::new(), Vec::new()),
        );
        let bg_msg = ChatMessage::user("bg-queued".into(), None, Vec::new(), Vec::new());
        let bg_id = bg_msg.id.clone();
        store.append(&a.id, bg_msg);
        let snap = store.snapshot();
        let thread_a = snap.threads.iter().find(|t| t.id == a.id).unwrap();
        assert!(thread_a.messages.iter().any(|m| m.id == bg_id));
        assert!(!snap.conversation.iter().any(|m| m.id == bg_id));
        let _ = std::fs::remove_dir_all(&paths.support);
    }

    #[test]
    fn delete_workspace_threads_removes_bound_rows_and_clears_active() {
        let paths = temp_paths();
        let store = ChatStore::load(&paths);
        let bound = store.new_thread(Some("/tmp/project-a".to_string()), None);
        // 空白草稿会被下一次新建复用：先给绑定会话写入首条消息再建无线程。
        store.append(&bound.id, ChatMessage::assistant("mlx-serve".into()));
        let unbound = store.new_thread(None, None);
        store.append(&unbound.id, ChatMessage::assistant("mlx-serve".into()));
        store.open_thread(&bound.id);
        let removed = store.delete_workspace_threads("/tmp/project-a");
        assert_eq!(removed, vec![bound.id.clone()]);
        let threads: Vec<ChatThread> =
            serde_json::from_str(&std::fs::read_to_string(paths.history_file()).unwrap()).unwrap();
        assert_eq!(threads.len(), 1);
        assert_eq!(threads[0].id, unbound.id);
        let active: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(paths.support.join("chat-active.json")).unwrap(),
        )
        .unwrap();
        assert!(active["threadId"].is_null());
    }

    #[test]
    fn blank_conversations_never_reach_history() {
        let paths = temp_paths();
        let store = ChatStore::load(&paths);
        let saved = store.new_thread(None, None);
        store.append(
            &saved.id,
            ChatMessage::user("你好".into(), None, Vec::new(), Vec::new()),
        );
        let blank = store.new_thread(None, None);
        assert_ne!(blank.id, saved.id);
        // Any persist flushes the whole in-memory table; the draft must not ride along.
        store.rename_thread(&saved.id, "改过的标题");
        let rows: Vec<ChatThread> =
            serde_json::from_str(&std::fs::read_to_string(paths.history_file()).unwrap()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, saved.id);
        assert_eq!(rows[0].title, "改过的标题");
        let _ = std::fs::remove_dir_all(&paths.support);
    }

    #[test]
    fn load_moves_media_paths_under_the_current_support_dir() {
        let paths = temp_paths();
        let images = paths.support.join("images");
        std::fs::create_dir_all(&images).unwrap();
        std::fs::write(images.join("kept.png"), b"png").unwrap();
        let legacy = "/Users/someone/Library/Application Support/flashCat/images/kept.png";
        let mut message = ChatMessage::assistant("m".into());
        message.image_paths = vec![legacy.into(), "/tmp/outside.png".into()];
        message.image_path = Some(legacy.into());
        message.user_image_paths = vec![legacy.into()];
        let mut thread = ChatThread {
            id: "saved".into(),
            title: "旧图".into(),
            updated_at: now_seconds(),
            ..ChatThread::default()
        };
        thread.messages.push(message);
        write_json(&paths.history_file(), &[thread]).unwrap();
        let store = ChatStore::load(&paths);
        let snapshot = store.snapshot();
        let message = &snapshot.threads[0].messages[0];
        let expected = images.join("kept.png").display().to_string();
        assert_eq!(
            message.image_paths,
            vec![expected.clone(), "/tmp/outside.png".into()]
        );
        assert_eq!(message.image_path.as_deref(), Some(expected.as_str()));
        assert_eq!(message.user_image_paths, vec![expected]);
        let _ = std::fs::remove_dir_all(&paths.support);
    }

    #[test]
    fn load_drops_blank_threads_left_by_older_builds() {
        let paths = temp_paths();
        let mut full = ChatThread {
            id: "saved".into(),
            title: "有内容".into(),
            updated_at: now_seconds(),
            ..ChatThread::default()
        };
        full.messages.push(ChatMessage::user(
            "你好".into(),
            None,
            Vec::new(),
            Vec::new(),
        ));
        let blank = ChatThread {
            id: "blank".into(),
            title: "新对话".into(),
            updated_at: now_seconds(),
            ..ChatThread::default()
        };
        write_json(&paths.history_file(), &[full, blank]).unwrap();
        write_json(
            &paths.support.join("chat-active.json"),
            &json!({"threadId": "blank"}),
        )
        .unwrap();
        let store = ChatStore::load(&paths);
        let snapshot = store.snapshot();
        assert_eq!(snapshot.threads.len(), 1);
        assert_eq!(snapshot.threads[0].id, "saved");
        assert_eq!(snapshot.active_thread_id, None);
        let _ = std::fs::remove_dir_all(&paths.support);
    }

    #[test]
    fn sampling_settings_reach_the_engine_on_every_request() {
        let settings = crate::settings::Settings::default();
        let body = build_request(&settings, "m", &[message("user", "hi")], &[], &[]).unwrap();
        assert_eq!(body["temperature"], 1.0);
        assert_eq!(body["top_p"], 0.95);
        assert_eq!(body["top_k"], 20);
        assert_eq!(body["min_p"], 0.0);
        assert_eq!(body["presence_penalty"], 0.0);
        assert_eq!(body["repetition_penalty"], 1.0);
    }

    #[test]
    fn a_background_turn_never_writes_into_the_open_thread() {
        let paths = temp_paths();
        let store = ChatStore::load(&paths);
        let first = store.new_thread(None, None);
        store.append(
            &first.id,
            ChatMessage::user("你好".into(), None, Vec::new(), Vec::new()),
        );
        let second = store.new_thread(None, None);
        store.append(
            &second.id,
            ChatMessage::user("别的话题".into(), None, Vec::new(), Vec::new()),
        );
        // The first thread's turn finishes while the second one is open.
        let mut reply = ChatMessage::assistant("m".into());
        reply.content = "迟到的回答".into();
        store.replace(&first.id, reply.clone());
        let snapshot = store.snapshot();
        assert_eq!(
            snapshot.active_thread_id.as_deref(),
            Some(second.id.as_str())
        );
        assert!(snapshot
            .conversation
            .iter()
            .all(|message| message.id != reply.id));
        let stored = snapshot
            .threads
            .iter()
            .find(|thread| thread.id == first.id)
            .unwrap();
        assert!(stored.messages.iter().any(|message| message.id == reply.id));
        let persisted: Vec<ChatMessage> =
            serde_json::from_str(&std::fs::read_to_string(paths.conversation_file()).unwrap())
                .unwrap();
        assert!(persisted.iter().all(|message| message.id != reply.id));
        let _ = std::fs::remove_dir_all(&paths.support);
    }

    #[test]
    fn old_history_without_user_files_deserializes_cleanly() {
        let raw = r#"{"id":"m1","role":"user","content":"hi"}"#;
        let msg: ChatMessage = serde_json::from_str(raw).unwrap();
        assert!(msg.user_files.is_empty());
    }

    #[test]
    fn load_rebases_pasted_file_paths_under_support_dir() {
        let paths = temp_paths();
        let pasted = paths.pasted_files_dir();
        std::fs::create_dir_all(&pasted).unwrap();
        std::fs::write(pasted.join("paste-1.rs"), b"fn main() {}").unwrap();
        let legacy = "/Users/someone/Library/Application Support/flashCat/pasted-files/paste-1.rs";
        let mut msg = ChatMessage::user(
            "看这个".into(),
            None,
            Vec::new(),
            vec![UserAttachment {
                path: legacy.into(),
                name: "main.rs".into(),
            }],
        );
        msg.created_at = Some(1.0);
        let thread = ChatThread {
            id: "t-files".into(),
            title: "文件".into(),
            updated_at: now_seconds(),
            messages: vec![msg],
            ..ChatThread::default()
        };
        write_json(&paths.history_file(), &[thread]).unwrap();
        let store = ChatStore::load(&paths);
        let loaded = &store.snapshot().threads[0].messages[0];
        let expected = pasted.join("paste-1.rs").display().to_string();
        assert_eq!(loaded.user_files[0].path, expected);
        assert_eq!(loaded.user_files[0].name, "main.rs");
        let _ = std::fs::remove_dir_all(&paths.support);
    }

    #[test]
    fn build_request_inlines_user_files_with_original_name_and_fallback() {
        let paths = temp_paths();
        std::fs::create_dir_all(&paths.support).unwrap();
        let note = paths.support.join("paste-abc.txt");
        std::fs::write(&note, "hello from file").unwrap();
        let missing = paths.support.join("missing.log");
        let settings = crate::settings::Settings::default();
        let msg = ChatMessage::user(
            String::new(),
            None,
            Vec::new(),
            vec![
                UserAttachment {
                    path: note.display().to_string(),
                    name: "notes.txt".into(),
                },
                UserAttachment {
                    path: missing.display().to_string(),
                    name: "gone.log".into(),
                },
            ],
        );
        let body = build_request(&settings, "m", &[msg], &[], &[]).unwrap();
        let parts = body["messages"][0]["content"].as_array().unwrap();
        let texts: Vec<&str> = parts
            .iter()
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect();
        assert!(texts
            .iter()
            .any(|text| text.contains("notes.txt") && text.contains("hello from file")));
        assert!(texts
            .iter()
            .any(|text| text.contains("gone.log") && text.contains("读取失败")));
        let _ = std::fs::remove_dir_all(&paths.support);
    }

    #[test]
    fn a_cancelled_tool_round_replays_only_paired_calls() {
        let settings = crate::settings::Settings::default();
        let mut assistant = message("assistant", "看看目录");
        assistant.tool_calls = vec![
            ToolCall {
                id: "call_1".into(),
                name: "fs.list".into(),
                arguments: "{\"path\":\".\"}".into(),
            },
            ToolCall {
                id: "call_2".into(),
                name: "fs.read".into(),
                arguments: "{\"path\":\"./a".into(),
            },
        ];
        assistant.tool_results = vec![ToolResult {
            call_id: "call_1".into(),
            content: "a.txt".into(),
        }];
        let body = build_request(
            &settings,
            "m",
            &[message("user", "hi"), assistant],
            &[],
            &[],
        )
        .unwrap();
        let rows = body["messages"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1]["role"], "assistant");
        assert_eq!(rows[1]["tool_calls"].as_array().unwrap().len(), 1);
        assert_eq!(rows[1]["tool_calls"][0]["id"], "call_1");
        assert_eq!(rows[2]["role"], "tool");
        assert_eq!(rows[2]["tool_call_id"], "call_1");
    }

    #[test]
    fn historical_tool_calls_are_replayed_with_results() {
        let settings = crate::settings::Settings::default();
        let mut assistant = message("assistant", "");
        assistant.tool_calls = vec![ToolCall {
            id: "call_1".into(),
            name: "fs.list".into(),
            arguments: "{\"path\":\".\"}".into(),
        }];
        assistant.tool_results = vec![ToolResult {
            call_id: "call_1".into(),
            content: "a.txt".into(),
        }];
        let body = build_request(
            &settings,
            "m",
            &[message("user", "hi"), assistant],
            &[],
            &[],
        )
        .unwrap();
        let rows = body["messages"].as_array().unwrap();
        assert_eq!(rows[1]["role"], "assistant");
        assert_eq!(rows[1]["tool_calls"][0]["function"]["name"], "fs.list");
        assert_eq!(rows[2]["role"], "tool");
        assert_eq!(rows[2]["tool_call_id"], "call_1");
        assert_eq!(rows[2]["content"], "a.txt");
    }

    #[test]
    fn prompt_blocks_join_without_dropping_the_user_prompt() {
        let merged = merge_prompt(
            "  你是助手。 ",
            &["技能一".into(), "".into(), "技能二".into()],
        );
        assert_eq!(merged, "你是助手。\n\n技能一\n\n技能二");
    }

    #[test]
    fn extra_rounds_follow_the_persisted_history() {
        let settings = crate::settings::Settings::default();
        let extra = vec![json!({"role": "tool", "tool_call_id": "x", "content": "ok"})];
        let body = build_request(&settings, "m", &[message("user", "hi")], &extra, &[]).unwrap();
        let rows = body["messages"].as_array().unwrap();
        assert_eq!(rows.last().unwrap()["role"], "tool");
    }

    #[test]
    fn user_messages_with_created_at_carry_stable_time_prefix() {
        let settings = crate::settings::Settings::default();
        let mut timed = message("user", "我们等下去吃火锅吧");
        let ts = 1_764_839_100.0;
        timed.created_at = Some(ts);
        let untimed = message("user", "hi");
        let assistant = message("assistant", "好呀");

        let body = build_request(&settings, "m", &[timed, assistant, untimed], &[], &[]).unwrap();
        let rows = body["messages"].as_array().unwrap();
        let expected_stamp = format_user_timestamp(Some(ts)).unwrap();
        assert_eq!(
            rows[0]["content"].as_str().unwrap(),
            format!("{expected_stamp}\n我们等下去吃火锅吧")
        );
        assert_eq!(rows[1]["content"].as_str().unwrap(), "好呀");
        assert_eq!(rows[2]["content"].as_str().unwrap(), "hi");

        let ctx = current_time_context();
        assert!(ctx.contains("【当前时间基准】"));
        assert!(ctx.contains("UTC"));
    }

    #[test]
    fn text_round_leftovers_are_stripped_even_without_a_call() {
        let mut content =
            "西安事变和平解决是标准考点。\n[utools:tools_result_33c44704482e4476]".to_string();
        let mut calls = Vec::new();

        let raw = apply_text_protocol(&mut content, &mut calls);

        assert!(raw.is_none());
        assert!(calls.is_empty());
        assert_eq!(content, "西安事变和平解决是标准考点。");
    }

    #[test]
    fn text_round_echoed_tool_response_is_not_visible() {
        let mut content = "查完了。\n<tool_response>\n{\"ok\":true}\n</tool_response>".to_string();
        let mut calls = Vec::new();

        let raw = apply_text_protocol(&mut content, &mut calls);

        assert!(raw.is_none());
        assert!(calls.is_empty());
        assert_eq!(content, "查完了。");
    }

    #[test]
    fn text_round_calls_keep_the_raw_answer_for_replay() {
        let text = "先看看\n<tool_call>{\"name\":\"fs.list\",\"arguments\":{\"path\":\".\"}}</tool_call>\n再回答";
        let mut content = text.to_string();
        let mut calls = Vec::new();

        let raw = apply_text_protocol(&mut content, &mut calls);

        assert_eq!(raw.as_deref(), Some(text));
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "fs.list");
        assert_eq!(content, "先看看\n\n再回答");
    }
}
