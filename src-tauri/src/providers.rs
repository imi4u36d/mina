// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

//! Model provider registry and transport adapters for MINA.
//!
//! Provider credentials live only in `providers.json` (mode `0600`). UI-facing
//! views are always redacted and never contain the raw API key.

#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use base64::Engine as _;
use futures_util::StreamExt;
use parking_lot::Mutex;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use tokio_util::sync::CancellationToken;

use crate::chat::ToolCall;
use crate::logs::now_seconds;
use crate::paths::Paths;
use crate::settings::Settings;

const PROVIDER_DISK_VERSION: u32 = 1;
const PROVIDERS_FILE: &str = "providers.json";
const ANTHROPIC_VERSION: &str = "2023-06-01";
const DEFAULT_ANTHROPIC_MAX_TOKENS: u64 = 8192;
const MAX_ERROR_BODY_CHARS: usize = 600;
const MAX_MODELS: usize = 1000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct ProviderModel {
    pub id: String,
    pub name: String,
    pub capabilities: Vec<String>,
    pub context_window: Option<u64>,
    pub max_output_tokens: Option<u64>,
    /// Explicitly added by the user rather than discovered from the remote
    /// service. Manual models survive a refresh even when the service stops
    /// returning them; discovered models that disappear remotely are pruned.
    pub manual: bool,
}

impl Default for ProviderModel {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            capabilities: vec!["chat".into()],
            context_window: None,
            max_output_tokens: None,
            manual: false,
        }
    }
}

impl ProviderModel {
    pub fn has_capability(&self, capability: &str) -> bool {
        self.capabilities
            .iter()
            .any(|item| item.eq_ignore_ascii_case(capability))
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub template: String,
    pub protocol: String,
    pub base_url: String,
    pub api_key: Option<String>,
    pub extra_headers: BTreeMap<String, String>,
    pub send_extra_sampling: bool,
    pub enabled: bool,
    pub models: Vec<ProviderModel>,
    pub active: bool,
    pub last_model: Option<String>,
    pub created_at: f64,
    pub updated_at: f64,
}

impl Default for Provider {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            template: "custom".into(),
            protocol: "openai".into(),
            base_url: String::new(),
            api_key: None,
            extra_headers: BTreeMap::new(),
            send_extra_sampling: false,
            enabled: true,
            models: Vec::new(),
            active: false,
            last_model: None,
            created_at: 0.0,
            updated_at: 0.0,
        }
    }
}

impl std::fmt::Debug for Provider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Provider")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("template", &self.template)
            .field("protocol", &self.protocol)
            .field("base_url", &self.base_url)
            .field("has_api_key", &self.api_key.is_some())
            .field(
                "extra_headers",
                &self.extra_headers.keys().collect::<Vec<_>>(),
            )
            .field("send_extra_sampling", &self.send_extra_sampling)
            .field("enabled", &self.enabled)
            .field("models", &self.models)
            .field("active", &self.active)
            .field("last_model", &self.last_model)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct ProviderView {
    pub id: String,
    pub name: String,
    pub template: String,
    pub protocol: String,
    pub base_url: String,
    pub enabled: bool,
    pub has_api_key: bool,
    pub api_key_hint: Option<String>,
    pub extra_headers: BTreeMap<String, String>,
    pub send_extra_sampling: bool,
    pub models: Vec<ProviderModel>,
    pub active: bool,
    pub last_model: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct ProviderDraft {
    pub id: Option<String>,
    pub name: String,
    pub template: String,
    pub protocol: String,
    pub base_url: String,
    pub api_key: Option<String>,
    pub clear_api_key: Option<bool>,
    pub extra_headers: BTreeMap<String, String>,
    pub send_extra_sampling: bool,
    pub enabled: bool,
    pub models: Vec<ProviderModel>,
}

impl std::fmt::Debug for ProviderDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderDraft")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("template", &self.template)
            .field("protocol", &self.protocol)
            .field("base_url", &self.base_url)
            .field(
                "has_api_key",
                &self
                    .api_key
                    .as_deref()
                    .is_some_and(|key| !key.trim().is_empty()),
            )
            .field("clear_api_key", &self.clear_api_key)
            .field(
                "extra_headers",
                &self.extra_headers.keys().collect::<Vec<_>>(),
            )
            .field("send_extra_sampling", &self.send_extra_sampling)
            .field("enabled", &self.enabled)
            .field("models", &self.models)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct ProviderPreset {
    pub id: String,
    pub name: String,
    pub protocol: String,
    pub base_url: String,
    pub requires_api_key: bool,
    pub description: String,
}

impl Default for ProviderPreset {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            protocol: "openai".into(),
            base_url: String::new(),
            requires_api_key: true,
            description: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct ProviderTestResult {
    pub ok: bool,
    pub status: u16,
    pub latency_ms: u64,
    pub model_count: usize,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct ProviderTarget {
    pub provider_id: String,
    pub model_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct ProviderDefaults {
    pub chat: Option<ProviderTarget>,
    pub speech: Option<ProviderTarget>,
    pub image: Option<ProviderTarget>,
    pub video: Option<ProviderTarget>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaModel {
    pub provider_id: String,
    pub provider_name: String,
    pub model_id: String,
    pub model_name: String,
    pub capabilities: Vec<String>,
    pub context_window: Option<u64>,
    pub max_output_tokens: Option<u64>,
}

#[derive(Clone)]
pub struct ResolvedModel {
    pub provider_id: String,
    pub provider_name: String,
    pub template: String,
    pub protocol: String,
    pub base_url: String,
    pub api_key: Option<String>,
    pub extra_headers: BTreeMap<String, String>,
    pub send_extra_sampling: bool,
    pub last_model: Option<String>,
    pub model: ProviderModel,
}

impl std::fmt::Debug for ResolvedModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResolvedModel")
            .field("provider_id", &self.provider_id)
            .field("provider_name", &self.provider_name)
            .field("template", &self.template)
            .field("protocol", &self.protocol)
            .field("base_url", &self.base_url)
            .field("has_api_key", &self.api_key.is_some())
            .field(
                "extra_headers",
                &self.extra_headers.keys().collect::<Vec<_>>(),
            )
            .field("send_extra_sampling", &self.send_extra_sampling)
            .field("model", &self.model)
            .finish()
    }
}

pub type ResolvedChat = ResolvedModel;
pub type ResolvedMedia = ResolvedModel;

impl ResolvedModel {
    pub fn endpoint(&self, kind: EndpointKind) -> Result<String, String> {
        endpoint_for(&self.protocol, &self.base_url, kind)
    }

    pub fn chat_url(&self) -> Result<String, String> {
        self.endpoint(EndpointKind::Chat)
    }

    pub fn models_url(&self) -> Result<String, String> {
        self.endpoint(EndpointKind::Models)
    }

    pub fn images_url(&self) -> Result<String, String> {
        self.endpoint(EndpointKind::Images)
    }

    pub fn speech_url(&self) -> Result<String, String> {
        self.endpoint(EndpointKind::Speech)
    }

    pub fn video_url(&self) -> Result<String, String> {
        self.endpoint(EndpointKind::Video)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndpointKind {
    Models,
    Chat,
    Images,
    Speech,
    Video,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct ChatUsage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub cached_tokens: u64,
    pub reasoning_tokens: Option<u64>,
}

impl ChatUsage {
    pub fn merge(&mut self, incoming: &Self) {
        if incoming.prompt_tokens > 0 {
            self.prompt_tokens = incoming.prompt_tokens;
        }
        if incoming.completion_tokens > 0 {
            self.completion_tokens = incoming.completion_tokens;
        }
        if incoming.cached_tokens > 0 {
            self.cached_tokens = incoming.cached_tokens;
        }
        if incoming.reasoning_tokens.is_some() {
            self.reasoning_tokens = incoming.reasoning_tokens;
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct ToolCallDelta {
    pub index: usize,
    pub id: Option<String>,
    pub name: Option<String>,
    pub arguments: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct StreamDelta {
    pub content: String,
    pub reasoning: String,
    pub tool_calls: Vec<ToolCallDelta>,
    pub usage: Option<ChatUsage>,
    pub finish_reason: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ChatCompletion {
    pub content: String,
    pub reasoning: String,
    pub tool_calls: Vec<ToolCall>,
    pub usage: ChatUsage,
    pub finish_reason: Option<String>,
    pub interrupted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ProviderDisk {
    version: u32,
    providers: Vec<Provider>,
    defaults: ProviderDefaults,
}

impl Default for ProviderDisk {
    fn default() -> Self {
        Self {
            version: PROVIDER_DISK_VERSION,
            providers: Vec::new(),
            defaults: ProviderDefaults::default(),
        }
    }
}

#[derive(Clone)]
struct StoreState {
    providers: Vec<Provider>,
    defaults: ProviderDefaults,
}

pub struct ProviderStore {
    path: PathBuf,
    state: Mutex<StoreState>,
}

impl ProviderStore {
    pub fn load(paths: &Paths) -> Self {
        let path = providers_path(paths);
        let default_state = StoreState {
            providers: Vec::new(),
            defaults: ProviderDefaults::default(),
        };
        let (mut state, should_save, should_quarantine_only) = match std::fs::read_to_string(&path)
        {
            Ok(raw) => match serde_json::from_str::<ProviderDisk>(&raw) {
                Ok(disk) => {
                    let repaired = normalize_disk(disk);
                    let should_save = repaired.1;
                    (repaired.0, should_save, false)
                }
                Err(error) => {
                    quarantine_corrupt(&path, &error);
                    (default_state, false, true)
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                (default_state, true, false)
            }
            Err(error) => {
                eprintln!("读取模型提供商配置失败（{}）：{error}", path.display());
                (default_state, false, true)
            }
        };
        if state.providers.is_empty() {
            state.defaults = ProviderDefaults::default();
        }
        let store = Self {
            path,
            state: Mutex::new(state),
        };
        if should_save && !should_quarantine_only {
            let snapshot = store.state.lock().clone();
            if let Err(error) = store.persist(&snapshot) {
                eprintln!("写入模型提供商配置失败：{error}");
            }
        } else if !should_quarantine_only {
            tighten_file_permissions(&store.path);
        }
        store
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn list(&self) -> Vec<ProviderView> {
        let state = self.state.lock();
        state.providers.iter().map(provider_view).collect()
    }

    pub fn views(&self) -> Vec<ProviderView> {
        self.list()
    }

    pub fn view(&self, id: &str) -> Option<ProviderView> {
        let state = self.state.lock();
        state
            .providers
            .iter()
            .find(|provider| provider.id == normalized_provider_ref(id))
            .map(provider_view)
    }

    pub fn defaults(&self) -> ProviderDefaults {
        self.state.lock().defaults.clone()
    }

    pub fn save(&self, draft: ProviderDraft) -> Result<Vec<ProviderView>, String> {
        let now = now_seconds();
        let mut state = self.state.lock();
        let mut next = state.clone();
        let first_provider = next.providers.is_empty();
        let requested_id = draft
            .id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(ToString::to_string);
        let existing_index = requested_id
            .as_deref()
            .and_then(|id| next.providers.iter().position(|item| item.id == id));
        let id = if let Some(existing) = existing_index {
            next.providers[existing].id.clone()
        } else if let Some(id) = requested_id {
            validate_provider_id(&id)?;
            id
        } else {
            uuid::Uuid::new_v4().to_string()
        };
        let old = existing_index.map(|index| next.providers[index].clone());
        let created_at = old.as_ref().map(|item| item.created_at).unwrap_or(now);
        let api_key = if draft.clear_api_key == Some(true) {
            None
        } else {
            match draft.api_key.as_deref().map(str::trim) {
                Some(key) if !key.is_empty() => Some(key.to_string()),
                _ => old.as_ref().and_then(|item| item.api_key.clone()),
            }
        };
        let draft_id_for_save = id.clone();
        let next_provider = normalize_provider(
            Provider {
                id,
                name: draft.name,
                template: normalize_template(&draft.template),
                protocol: draft.protocol,
                base_url: draft.base_url,
                api_key,
                extra_headers: draft.extra_headers,
                send_extra_sampling: draft.send_extra_sampling,
                enabled: draft.enabled,
                models: draft.models,
                active: old.as_ref().map(|item| item.active).unwrap_or(false),
                last_model: old.as_ref().and_then(|item| item.last_model.clone()),
                created_at,
                updated_at: now,
            },
            true,
        )?;
        if let Some(index) = existing_index {
            let was_active = next.providers[index].active;
            next.providers[index] = next_provider;
            if was_active && !next.providers[index].enabled {
                if let Some(replacement) = next
                    .providers
                    .iter_mut()
                    .enumerate()
                    .find(|(candidate, provider)| *candidate != index && provider.enabled)
                    .map(|(_, provider)| provider)
                {
                    replacement.active = true;
                }
            }
        } else {
            validate_provider_id(&draft_id_for_save)?;
            next.providers.push(next_provider);
            if first_provider {
                if let Some(provider) = next.providers.last_mut() {
                    if provider.enabled {
                        provider.active = true;
                    }
                }
            }
        }
        normalize_state(&mut next);
        auto_select_missing_defaults(&next.providers, &draft_id_for_save, &mut next.defaults);
        persist_state(&self.path, &next)?;
        *state = next;
        Ok(state.providers.iter().map(provider_view).collect())
    }

    pub fn delete(&self, id: &str) -> Result<Vec<ProviderView>, String> {
        let id = normalized_provider_ref(id);
        if id.is_empty() {
            return Err("提供商 id 不能为空".into());
        }
        let mut state = self.state.lock();
        let mut next = state.clone();
        let before = next.providers.len();
        let was_active = next
            .providers
            .iter()
            .find(|provider| provider.id == id)
            .is_some_and(|provider| provider.active && provider.enabled);
        next.providers.retain(|provider| provider.id != id);
        if next.providers.len() == before {
            return Err("提供商不存在".into());
        }
        if was_active {
            if let Some(replacement) = next.providers.iter_mut().find(|provider| provider.enabled) {
                replacement.active = true;
            }
        }
        clear_provider_from_defaults(&id, &mut next.defaults);
        normalize_state(&mut next);
        persist_state(&self.path, &next)?;
        *state = next;
        Ok(state.providers.iter().map(provider_view).collect())
    }

    pub fn deactivate_all(&self) -> Result<(), String> {
        let mut state = self.state.lock();
        if !state.providers.iter().any(|provider| provider.active) {
            return Ok(());
        }
        let mut next = state.clone();
        for provider in &mut next.providers {
            provider.active = false;
        }
        persist_state(&self.path, &next)?;
        *state = next;
        Ok(())
    }

    pub fn set_active_model(
        &self,
        provider_ref: &str,
        model: Option<&str>,
    ) -> Result<ProviderTarget, String> {
        let (provider_id, inline_model) = parse_provider_model_ref(provider_ref);
        if provider_id.is_empty() {
            return Err("active model 需要 provider:<id>".into());
        }
        let mut state = self.state.lock();
        let mut next = state.clone();
        let index = next
            .providers
            .iter()
            .position(|provider| provider.id == provider_id)
            .ok_or_else(|| format!("提供商不存在：{provider_id}"))?;
        let enabled = next.providers[index].enabled;
        if !enabled {
            return Err("不能启用已禁用的提供商".into());
        }
        let requested_model = model
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToString::to_string)
            .or(inline_model)
            .or_else(|| next.providers[index].last_model.clone())
            .or_else(|| {
                next.providers[index]
                    .models
                    .iter()
                    .find(|row| row.has_capability("chat"))
                    .or_else(|| next.providers[index].models.first())
                    .map(|row| row.id.clone())
            })
            .ok_or_else(|| "该提供商还没有配置模型".to_string())?;
        let model_row = next.providers[index]
            .models
            .iter()
            .find(|row| row.id == requested_model)
            .cloned()
            .ok_or_else(|| format!("提供商 {provider_id} 没有模型：{requested_model}"))?;
        for provider in &mut next.providers {
            provider.active = provider.id == provider_id;
        }
        next.providers[index].last_model = Some(requested_model.clone());
        if model_row.has_capability("chat") {
            next.defaults.chat = Some(ProviderTarget {
                provider_id: provider_id.clone(),
                model_id: requested_model.clone(),
            });
        }
        persist_state(&self.path, &next)?;
        *state = next;
        Ok(ProviderTarget {
            provider_id,
            model_id: requested_model,
        })
    }

    pub fn set_default(
        &self,
        role: &str,
        provider_id: Option<&str>,
        model_id: Option<&str>,
    ) -> Result<ProviderDefaults, String> {
        let role = normalize_default_role(role)?;
        let provider_id = provider_id
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(normalized_provider_ref);
        let model_id = model_id
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToString::to_string);
        let mut state = self.state.lock();
        let mut next = state.clone();
        let target = match provider_id {
            None => None,
            Some(provider_id) => {
                let index = next
                    .providers
                    .iter()
                    .position(|provider| provider.id == provider_id)
                    .ok_or_else(|| format!("提供商不存在：{provider_id}"))?;
                if !next.providers[index].enabled {
                    return Err("不能把已禁用的提供商设为默认".into());
                }
                let selected = match model_id {
                    Some(model_id) => next.providers[index]
                        .models
                        .iter()
                        .find(|row| row.id == model_id)
                        .cloned()
                        .ok_or_else(|| format!("提供商 {provider_id} 没有模型：{model_id}"))?,
                    None => next.providers[index]
                        .models
                        .iter()
                        .find(|row| model_matches_role(row, role))
                        .cloned()
                        .ok_or_else(|| format!("提供商 {provider_id} 没有适用于 {role} 的模型"))?,
                };
                if !model_matches_role(&selected, role) {
                    return Err(format!("模型 {} 不具备 {role} 能力", selected.id));
                }
                if role == "chat" {
                    for provider in &mut next.providers {
                        provider.active = provider.id == provider_id;
                    }
                    next.providers[index].last_model = Some(selected.id.clone());
                }
                Some(ProviderTarget {
                    provider_id,
                    model_id: selected.id,
                })
            }
        };
        set_default_target(&mut next.defaults, role, target);
        persist_state(&self.path, &next)?;
        *state = next;
        Ok(state.defaults.clone())
    }

    pub async fn test_provider(&self, client: &reqwest::Client, id: &str) -> ProviderTestResult {
        let provider = {
            let state = self.state.lock();
            let id = normalized_provider_ref(id);
            state.providers.iter().find(|item| item.id == id).cloned()
        };
        let Some(provider) = provider else {
            return ProviderTestResult {
                ok: false,
                status: 0,
                latency_ms: 0,
                model_count: 0,
                message: "提供商不存在".into(),
            };
        };
        let started = Instant::now();
        match fetch_models(client, &provider).await {
            Ok(outcome) => ProviderTestResult {
                ok: outcome.status.is_success(),
                status: outcome.status.as_u16(),
                latency_ms: started.elapsed().as_millis() as u64,
                model_count: outcome.models.len(),
                message: outcome.message,
            },
            Err(error) => ProviderTestResult {
                ok: false,
                status: 0,
                latency_ms: started.elapsed().as_millis() as u64,
                model_count: 0,
                message: error,
            },
        }
    }

    pub async fn refresh_provider_models(
        &self,
        client: &reqwest::Client,
        id: &str,
    ) -> Result<Vec<ProviderView>, String> {
        let id = normalized_provider_ref(id);
        let provider = {
            let state = self.state.lock();
            state
                .providers
                .iter()
                .find(|item| item.id == id)
                .cloned()
                .ok_or_else(|| "提供商不存在".to_string())?
        };
        let outcome = fetch_models(client, &provider).await?;
        if !outcome.status.is_success() {
            return Err(outcome.message);
        }
        let mut state = self.state.lock();
        let mut next = state.clone();
        let target = next
            .providers
            .iter_mut()
            .find(|item| item.id == id)
            .ok_or_else(|| "提供商已被删除".to_string())?;
        target.models = merge_discovered_models(&target.models, outcome.models);
        if target.last_model.is_none() {
            target.last_model = target
                .models
                .iter()
                .find(|row| row.has_capability("chat"))
                .or_else(|| target.models.first())
                .map(|row| row.id.clone());
        }
        normalize_state(&mut next);
        auto_select_missing_defaults(&next.providers, &id, &mut next.defaults);
        persist_state(&self.path, &next)?;
        *state = next;
        Ok(state.providers.iter().map(provider_view).collect())
    }

    pub fn resolve_provider(&self, provider_ref: &str) -> Result<ResolvedModel, String> {
        let provider_id = normalized_provider_ref(provider_ref);
        let state = self.state.lock();
        let provider = state
            .providers
            .iter()
            .find(|item| item.id == provider_id)
            .ok_or_else(|| format!("提供商不存在：{provider_id}"))?;
        if !provider.enabled {
            return Err(format!("提供商已禁用：{}", provider.name));
        }
        let model = provider
            .last_model
            .as_deref()
            .and_then(|model_id| provider.models.iter().find(|row| row.id == model_id))
            .or_else(|| {
                provider
                    .models
                    .iter()
                    .find(|row| row.has_capability("chat"))
            })
            .or_else(|| provider.models.first())
            .cloned()
            .ok_or_else(|| format!("提供商 {} 还没有配置模型", provider.name))?;
        Ok(resolved_model(provider, model))
    }

    pub fn resolve_chat(&self, provider_ref: &str, model_id: &str) -> Result<ResolvedChat, String> {
        let state = self.state.lock();
        let (mut provider_id, inline_model) = if provider_ref.trim().is_empty() {
            state
                .defaults
                .chat
                .as_ref()
                .map(|target| (target.provider_id.clone(), Some(target.model_id.clone())))
                .unwrap_or_else(|| {
                    (
                        state
                            .providers
                            .iter()
                            .find(|item| item.active && item.enabled)
                            .map(|item| item.id.clone())
                            .unwrap_or_default(),
                        None,
                    )
                })
        } else {
            parse_provider_model_ref(provider_ref)
        };
        if provider_id.is_empty() {
            return Err("还没有可用的聊天模型，请先在设置里配置模型提供商".into());
        }
        provider_id = normalized_provider_ref(&provider_id);
        let provider = state
            .providers
            .iter()
            .find(|item| item.id == provider_id)
            .ok_or_else(|| format!("提供商不存在：{provider_id}"))?;
        if !provider.enabled {
            return Err(format!("提供商已禁用：{}", provider.name));
        }
        let wanted = model_id.trim().to_string();
        let wanted = if wanted.is_empty() {
            inline_model
                .or_else(|| {
                    state
                        .defaults
                        .chat
                        .as_ref()
                        .filter(|target| target.provider_id == provider_id)
                        .map(|target| target.model_id.clone())
                })
                .or_else(|| provider.last_model.clone())
                .or_else(|| {
                    provider
                        .models
                        .iter()
                        .find(|row| row.has_capability("chat"))
                        .map(|row| row.id.clone())
                })
                .unwrap_or_default()
        } else {
            wanted
        };
        if wanted.is_empty() {
            return Err(format!("提供商 {} 还没有选择聊天模型", provider.name));
        }
        let model = provider
            .models
            .iter()
            .find(|row| row.id == wanted)
            .cloned()
            .ok_or_else(|| format!("提供商 {} 没有模型：{wanted}", provider.name))?;
        if !model.capabilities.is_empty() && !model.has_capability("chat") {
            return Err(format!("模型 {} 不具备聊天能力", model.id));
        }
        Ok(resolved_model(provider, model))
    }

    pub fn media_models(&self, capability: &str) -> Vec<MediaModel> {
        let capabilities = capability_aliases(capability);
        let state = self.state.lock();
        let mut rows = Vec::new();
        for provider in state.providers.iter().filter(|item| item.enabled) {
            for model in &provider.models {
                if model_has_any_capability(model, capabilities) {
                    rows.push(MediaModel {
                        provider_id: provider.id.clone(),
                        provider_name: provider.name.clone(),
                        model_id: model.id.clone(),
                        model_name: model.name.clone(),
                        capabilities: model.capabilities.clone(),
                        context_window: model.context_window,
                        max_output_tokens: model.max_output_tokens,
                    });
                }
            }
        }
        rows
    }

    pub fn resolve_media(
        &self,
        capability: &str,
        model_hint: Option<&str>,
    ) -> Result<ResolvedMedia, String> {
        let capabilities = capability_aliases(capability);
        let state = self.state.lock();
        let role = role_for_capability(capability);
        let hint = model_hint.map(str::trim).filter(|value| !value.is_empty());
        let (hint_provider, hint_model) = match hint {
            Some(value) => {
                if let Some(rest) = value.strip_prefix("provider:") {
                    if let Some((provider_id, model_id)) = rest.split_once('/') {
                        (
                            Some(provider_id.trim().to_string()),
                            (!model_id.trim().is_empty()).then(|| model_id.trim().to_string()),
                        )
                    } else {
                        (Some(rest.trim().to_string()), None)
                    }
                } else {
                    (None, Some(value.to_string()))
                }
            }
            None => (None, None),
        };
        let mut preferred_provider = hint_provider;
        let mut preferred_model = hint_model;
        if let Some(target) = role.and_then(|role| default_target(&state.defaults, role)) {
            if hint.is_none() {
                preferred_provider = Some(target.provider_id.clone());
                preferred_model = Some(target.model_id.clone());
            } else if hint == Some(target.model_id.as_str())
                && preferred_provider
                    .as_deref()
                    .is_none_or(|provider| provider == target.provider_id)
            {
                preferred_provider = Some(target.provider_id.clone());
            }
        }
        if hint.is_none() && preferred_provider.is_none() {
            if let Some(active) = state
                .providers
                .iter()
                .find(|item| item.active && item.enabled)
            {
                if let Some(last) = active.last_model.as_deref() {
                    if active
                        .models
                        .iter()
                        .find(|row| row.id == last)
                        .is_some_and(|row| model_has_any_capability(row, capabilities))
                    {
                        preferred_provider = Some(active.id.clone());
                        preferred_model = Some(last.to_string());
                    }
                }
            }
        }

        for provider in state.providers.iter().filter(|item| item.enabled) {
            if preferred_provider
                .as_deref()
                .is_some_and(|id| id != provider.id)
            {
                continue;
            }
            for model in &provider.models {
                if !model_has_any_capability(model, capabilities) {
                    continue;
                }
                if preferred_model
                    .as_deref()
                    .is_some_and(|wanted| wanted != model.id)
                {
                    continue;
                }
                return Ok(resolved_model(provider, model.clone()));
            }
        }

        if let Some(provider) = preferred_provider.as_deref().and_then(|id| {
            state
                .providers
                .iter()
                .find(|item| item.enabled && item.id == id)
        }) {
            if let Some(model) = preferred_model
                .as_deref()
                .and_then(|wanted| provider.models.iter().find(|row| row.id == wanted))
                .or_else(|| {
                    provider
                        .models
                        .iter()
                        .find(|row| model_has_any_capability(row, capabilities))
                })
            {
                return Ok(resolved_model(provider, model.clone()));
            }
        }
        Err(match hint {
            Some(model) => format!("没有支持 {capability} 能力的模型：{model}"),
            None => format!("还没有配置支持 {capability} 能力的模型提供商"),
        })
    }

    fn persist(&self, state: &StoreState) -> Result<(), String> {
        persist_state(&self.path, state)
    }
}

pub fn providers_path(paths: &Paths) -> PathBuf {
    paths.support.join(PROVIDERS_FILE)
}

pub fn provider_presets() -> Vec<ProviderPreset> {
    vec![
        ProviderPreset {
            id: "openai".into(),
            name: "OpenAI".into(),
            protocol: "openai".into(),
            base_url: "https://api.openai.com/v1".into(),
            requires_api_key: true,
            description: "OpenAI 官方 API，支持对话、视觉与工具调用".into(),
        },
        ProviderPreset {
            id: "mimi-local".into(),
            name: "本机 MIMI".into(),
            protocol: "openai".into(),
            base_url: "http://127.0.0.1:9000/v1".into(),
            requires_api_key: false,
            description: "连接正在运行的 mimi 本机 OpenAI 兼容网关".into(),
        },
        ProviderPreset {
            id: "anthropic".into(),
            name: "Anthropic".into(),
            protocol: "anthropic".into(),
            base_url: "https://api.anthropic.com".into(),
            requires_api_key: true,
            description: "Claude 官方 Messages API".into(),
        },
        ProviderPreset {
            id: "deepseek".into(),
            name: "DeepSeek".into(),
            protocol: "openai".into(),
            base_url: "https://api.deepseek.com/v1".into(),
            requires_api_key: true,
            description: "DeepSeek 深度求索 OpenAI 兼容接口".into(),
        },
        ProviderPreset {
            id: "openrouter".into(),
            name: "OpenRouter".into(),
            protocol: "openai".into(),
            base_url: "https://openrouter.ai/api/v1".into(),
            requires_api_key: true,
            description: "通过 OpenRouter 聚合访问多家模型".into(),
        },
        ProviderPreset {
            id: "gemini".into(),
            name: "Google Gemini".into(),
            protocol: "openai".into(),
            base_url: "https://generativelanguage.googleapis.com/v1beta/openai".into(),
            requires_api_key: true,
            description: "Google Gemini 的 OpenAI 兼容接口".into(),
        },
        ProviderPreset {
            id: "ollama".into(),
            name: "Ollama".into(),
            protocol: "openai".into(),
            base_url: "http://127.0.0.1:11434/v1".into(),
            requires_api_key: false,
            description: "本机 Ollama 服务，无需 API Key".into(),
        },
        ProviderPreset {
            id: "lmstudio".into(),
            name: "LM Studio".into(),
            protocol: "openai".into(),
            base_url: "http://127.0.0.1:1234/v1".into(),
            requires_api_key: false,
            description: "本机 LM Studio OpenAI 兼容服务".into(),
        },
        ProviderPreset {
            id: "siliconflow".into(),
            name: "硅基流动".into(),
            protocol: "openai".into(),
            base_url: "https://api.siliconflow.cn/v1".into(),
            requires_api_key: true,
            description: "SiliconFlow 硅基流动模型服务".into(),
        },
        ProviderPreset {
            id: "custom".into(),
            name: "自定义 OpenAI 兼容".into(),
            protocol: "openai".into(),
            base_url: "http://127.0.0.1:8000/v1".into(),
            requires_api_key: false,
            description: "任意 OpenAI 兼容的自定义端点".into(),
        },
    ]
}

pub fn infer_model_capabilities(model_id: &str) -> Vec<String> {
    let id = model_id.trim().to_ascii_lowercase();
    if id.is_empty() {
        return vec!["chat".into()];
    }
    let has = |needles: &[&str]| needles.iter().any(|needle| id.contains(needle));
    let kling = id
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .any(|part| part.starts_with("kling"));

    let omnimodal_chat = has(&["omni", "gpt-4o-audio", "gpt-4o-realtime", "gemini-live"]);
    let image_only = has(&[
        "dall-e",
        "gpt-image",
        "flux",
        "stable-diffusion",
        "stablediffusion",
        "sdxl",
        "imagen",
        "image-gen",
        "text-to-image",
        "qwen-image",
        "seedream",
        "kolors",
    ]);
    let video_only = has(&[
        "sora",
        "veo",
        "seedance",
        "cogvideo",
        "hailuo",
        "wan-video",
        "wan2",
        "video-gen",
        "text-to-video",
    ]) || kling;
    let speech_only = has(&[
        "tts",
        "speech",
        "voice",
        "kokoro",
        "cosyvoice",
        "fish-audio",
    ]);
    let audio_only = has(&["whisper", "transcribe", "audio", "asr", "parakeet"]);
    let is_chat = omnimodal_chat || !(image_only || video_only || speech_only || audio_only);

    let mut capabilities = Vec::new();
    if is_chat {
        capabilities.push("chat".into());
        capabilities.push("tool-use".into());
        if has(&[
            "gpt-4o",
            "gpt-4.1",
            "gpt-5",
            "o1",
            "o3",
            "o4",
            "claude",
            "gemini",
            "qwen-vl",
            "qwen2.5-vl",
            "qwen3-vl",
            "llava",
            "pixtral",
            "vision",
            "grok-vision",
            "glm-4v",
            "glm-4.5v",
            "kimi-vl",
            "doubao-vision",
            "internvl",
        ]) {
            capabilities.push("vision".into());
        }
        if has(&[
            "o1",
            "o3",
            "o4",
            "gpt-5",
            "deepseek-r1",
            "reasoner",
            "reasoning",
            "qwen3",
            "claude-3-7",
            "claude-3.7",
            "claude-4",
            "claude-opus-4",
            "claude-sonnet-4",
            "gemini-2.5",
            "thinking",
            "z1",
        ]) {
            capabilities.push("reasoning".into());
        }
    }
    if has(&[
        "dall-e",
        "gpt-image",
        "flux",
        "stable-diffusion",
        "stablediffusion",
        "sdxl",
        "imagen",
        "image-gen",
        "text-to-image",
        "qwen-image",
        "seedream",
        "kolors",
    ]) {
        capabilities.push("image".into());
    }
    if has(&[
        "sora",
        "veo",
        "seedance",
        "cogvideo",
        "hailuo",
        "wan-video",
        "wan2",
        "video-gen",
        "text-to-video",
    ]) || kling
    {
        capabilities.push("video".into());
    }
    if has(&[
        "tts",
        "speech",
        "voice",
        "kokoro",
        "cosyvoice",
        "fish-audio",
    ]) {
        capabilities.push("speech".into());
    }
    if has(&["whisper", "transcribe", "audio", "asr", "parakeet"]) {
        capabilities.push("audio".into());
    }
    if capabilities.is_empty() {
        capabilities.push("chat".into());
    }
    dedup_capabilities(capabilities)
}

pub fn endpoint_for(protocol: &str, base_url: &str, kind: EndpointKind) -> Result<String, String> {
    let base = normalize_base_url(base_url)?;
    let mut root = base.as_str();
    for suffix in [
        "/chat/completions",
        "/messages",
        "/models",
        "/images/generations",
        "/audio/speech",
        "/video/generations",
    ] {
        if let Some(stripped) = root.strip_suffix(suffix) {
            root = stripped;
            break;
        }
    }
    root = root.trim_end_matches('/');
    if protocol.eq_ignore_ascii_case("anthropic") {
        let api_root = if root.ends_with("/v1") || root.ends_with("/v1beta") {
            root.to_string()
        } else {
            format!("{root}/v1")
        };
        return Ok(match kind {
            EndpointKind::Models => format!("{api_root}/models"),
            EndpointKind::Chat => format!("{api_root}/messages"),
            EndpointKind::Images => format!("{api_root}/images/generations"),
            EndpointKind::Speech => format!("{api_root}/audio/speech"),
            EndpointKind::Video => format!("{api_root}/video/generations"),
        });
    }
    Ok(match kind {
        EndpointKind::Models => format!("{root}/models"),
        EndpointKind::Chat => format!("{root}/chat/completions"),
        EndpointKind::Images => format!("{root}/images/generations"),
        EndpointKind::Speech => format!("{root}/audio/speech"),
        EndpointKind::Video => format!("{root}/video/generations"),
    })
}

pub fn error_chain(error: &dyn std::error::Error) -> String {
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

pub fn chat_request(
    resolved: &ResolvedChat,
    settings: &Settings,
    model: &str,
    messages: &[Value],
    tools: &[Value],
    stream: bool,
) -> Result<Value, String> {
    let model_id = if model.trim().is_empty() {
        resolved.model.id.as_str()
    } else {
        model.trim()
    };
    let mut body = json!({
        "model": model_id,
        "messages": messages,
        "stream": stream,
        "temperature": settings.temperature,
        "top_p": settings.top_p,
    });
    if settings.max_tokens > 0 {
        body["max_tokens"] = json!(settings.max_tokens);
    }
    if settings.thinking_mode != "off" {
        if let Some(effort) = settings.effective_reasoning_effort() {
            body["reasoning_effort"] = json!(effort);
        }
    }
    if !tools.is_empty() {
        body["tools"] = json!(tools);
        body["tool_choice"] = json!("auto");
    }
    if resolved.send_extra_sampling {
        body["top_k"] = json!(settings.top_k);
        body["min_p"] = json!(settings.min_p);
        body["presence_penalty"] = json!(settings.presence_penalty);
        body["repetition_penalty"] = json!(settings.repetition_penalty);
    }
    adapt_chat_body(resolved, settings, &body)
}

/// Convert an OpenAI Chat Completions request body into the provider's native
/// wire format. Existing `chat.rs` can keep building its OpenAI-shaped body and
/// pass it through this function before transport.
pub fn adapt_chat_body(
    resolved: &ResolvedChat,
    settings: &Settings,
    openai_body: &Value,
) -> Result<Value, String> {
    if resolved.protocol.eq_ignore_ascii_case("anthropic") {
        return openai_body_to_anthropic(resolved, settings, openai_body);
    }
    let mut body = openai_body
        .as_object()
        .cloned()
        .ok_or_else(|| "聊天请求体必须是 JSON 对象".to_string())?;
    body.insert("model".into(), Value::String(resolved.model.id.clone()));
    if !resolved.send_extra_sampling {
        for key in ["top_k", "min_p", "presence_penalty", "repetition_penalty"] {
            body.remove(key);
        }
    }
    Ok(Value::Object(body))
}

pub fn title_request(
    resolved: &ResolvedChat,
    system: &str,
    user_content: &str,
) -> Result<Value, String> {
    let mut body = json!({
        "model": resolved.model.id,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": user_content}
        ],
        "stream": false,
        "temperature": 0.2,
        "max_tokens": 64,
    });
    if resolved.model.has_capability("reasoning") {
        body["reasoning_effort"] = json!("none");
    }
    adapt_chat_body(resolved, &Settings::default(), &body)
}

pub async fn stream_chat<F>(
    client: &reqwest::Client,
    resolved: &ResolvedChat,
    body: &Value,
    cancel: &CancellationToken,
    mut on_delta: F,
) -> Result<ChatCompletion, String>
where
    F: FnMut(&StreamDelta),
{
    let url = resolved.chat_url()?;
    let headers = request_headers(resolved, Some("text/event-stream"))?;
    let request = client
        .post(url)
        .headers(headers)
        .json(body)
        .timeout(Duration::from_secs(900));
    let response = tokio::select! {
        _ = cancel.cancelled() => {
            return Ok(ChatCompletion {
                interrupted: true,
                ..ChatCompletion::default()
            });
        }
        result = request.send() => result.map_err(|error| {
            format!("请求模型提供商失败：{}", error_chain(&error))
        })?,
    };
    let status = response.status();
    if !status.is_success() {
        let text = read_response_text(response, cancel).await?;
        return Err(response_error(status, &text, resolved.api_key.as_deref()));
    }
    let content_type = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if content_type.contains("application/json") {
        let bytes = read_response_bytes(response, cancel).await?;
        let text = String::from_utf8_lossy(&bytes);
        if let Ok(value) = serde_json::from_str::<Value>(&text) {
            return parse_nonstream_response(resolved, &value, &mut on_delta);
        }
        return parse_sse_offline(resolved, &bytes, &mut on_delta);
    }

    let mut accumulator = StreamAccumulator::new();
    let mut decoder = SseDecoder::default();
    let mut stream = response.bytes_stream();
    let mut saw_event = false;
    loop {
        let chunk = tokio::select! {
            _ = cancel.cancelled() => {
                accumulator.completion.interrupted = true;
                return Ok(accumulator.finish());
            }
            chunk = stream.next() => chunk,
        };
        let Some(chunk) = chunk else {
            break;
        };
        let chunk = chunk.map_err(|error| format!("读取模型流失败：{}", error_chain(&error)))?;
        for event in decoder.feed(&chunk) {
            saw_event = true;
            if handle_sse_event(resolved, &event, &mut accumulator, &mut on_delta, cancel)? {
                return Ok(accumulator.finish());
            }
        }
    }
    for event in decoder.finish() {
        saw_event = true;
        if handle_sse_event(resolved, &event, &mut accumulator, &mut on_delta, cancel)? {
            return Ok(accumulator.finish());
        }
    }
    if !saw_event {
        let raw = decoder.raw_bytes();
        if !raw.trim_ascii().is_empty() {
            if let Ok(value) = serde_json::from_slice::<Value>(raw) {
                return parse_nonstream_response(resolved, &value, &mut on_delta);
            }
        }
    }
    Ok(accumulator.finish())
}

pub async fn complete_text(
    client: &reqwest::Client,
    resolved: &ResolvedChat,
    body: &Value,
    cancel: &CancellationToken,
) -> Result<String, String> {
    let url = resolved.chat_url()?;
    let headers = request_headers(resolved, Some("application/json"))?;
    let request = client
        .post(url)
        .headers(headers)
        .json(body)
        .timeout(Duration::from_secs(120));
    let response = tokio::select! {
        _ = cancel.cancelled() => return Err("已取消".into()),
        result = request.send() => result.map_err(|error| {
            format!("请求模型提供商失败：{}", error_chain(&error))
        })?,
    };
    let status = response.status();
    if !status.is_success() {
        let text = read_response_text(response, cancel).await?;
        return Err(response_error(status, &text, resolved.api_key.as_deref()));
    }
    let bytes = read_response_bytes(response, cancel).await?;
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("模型响应不是有效 JSON：{error}"))?;
    extract_visible_text(resolved, &value)
}

pub async fn complete_title(
    client: &reqwest::Client,
    resolved: &ResolvedChat,
    system: &str,
    user_content: &str,
    cancel: &CancellationToken,
) -> Result<String, String> {
    let body = title_request(resolved, system, user_content)?;
    let text = complete_text(client, resolved, &body, cancel).await?;
    Ok(text.trim().to_string())
}

pub fn image_request_body(
    model: &str,
    prompt: &str,
    size: &str,
    count: u32,
    extra: Option<&Value>,
) -> Value {
    let mut body = json!({
        "model": model,
        "prompt": prompt,
        "n": count.clamp(1, 4),
        "size": if size.trim().is_empty() { "1024x1024" } else { size.trim() },
        "response_format": "b64_json",
    });
    if let Some(Value::Object(extra)) = extra {
        if let Some(target) = body.as_object_mut() {
            for (key, value) in extra {
                target.insert(key.clone(), value.clone());
            }
        }
    }
    body
}

pub fn speech_request_body(
    model: &str,
    text: &str,
    voice: Option<&str>,
    instructions: Option<&str>,
) -> Value {
    let mut body = json!({
        "model": model,
        "input": text,
        "voice": voice.map(str::trim).filter(|value| !value.is_empty()).unwrap_or("nova"),
        "response_format": "wav",
    });
    if let Some(instructions) = instructions
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        body["instructions"] = Value::String(instructions.to_string());
    }
    body
}

pub fn video_request_body(
    model: &str,
    prompt: &str,
    width: u32,
    height: u32,
    num_frames: u32,
    steps: u32,
) -> Value {
    json!({
        "model": model,
        "prompt": prompt,
        "width": width,
        "height": height,
        "num_frames": num_frames,
        "steps": steps,
        "stream": true,
    })
}

pub async fn send_media_json(
    client: &reqwest::Client,
    resolved: &ResolvedMedia,
    endpoint: EndpointKind,
    body: &Value,
    cancel: &CancellationToken,
) -> Result<Value, String> {
    let url = resolved.endpoint(endpoint)?;
    let headers = request_headers(resolved, Some("application/json"))?;
    let request = client
        .post(url)
        .headers(headers)
        .json(body)
        .timeout(Duration::from_secs(900));
    let response = tokio::select! {
        _ = cancel.cancelled() => return Err("已取消".into()),
        result = request.send() => result.map_err(|error| {
            format!("请求媒体接口失败：{}", error_chain(&error))
        })?,
    };
    let status = response.status();
    let bytes = read_response_bytes(response, cancel).await?;
    if !status.is_success() {
        return Err(response_error(
            status,
            &String::from_utf8_lossy(&bytes),
            resolved.api_key.as_deref(),
        ));
    }
    serde_json::from_slice(&bytes).map_err(|error| format!("媒体响应不是有效 JSON：{error}"))
}

pub async fn generate_image_request(
    client: &reqwest::Client,
    resolved: &ResolvedMedia,
    prompt: &str,
    size: &str,
    count: u32,
    extra: Option<&Value>,
    cancel: &CancellationToken,
) -> Result<Value, String> {
    let body = image_request_body(&resolved.model.id, prompt, size, count, extra);
    send_media_json(client, resolved, EndpointKind::Images, &body, cancel).await
}

pub async fn synthesize_speech_request(
    client: &reqwest::Client,
    resolved: &ResolvedMedia,
    text: &str,
    voice: Option<&str>,
    instructions: Option<&str>,
    cancel: &CancellationToken,
) -> Result<Vec<u8>, String> {
    let url = resolved.speech_url()?;
    let headers = request_headers(resolved, Some("*/*"))?;
    let body = speech_request_body(&resolved.model.id, text, voice, instructions);
    let request = client
        .post(url)
        .headers(headers)
        .json(&body)
        .timeout(Duration::from_secs(600));
    let response = tokio::select! {
        _ = cancel.cancelled() => return Err("已取消".into()),
        result = request.send() => result.map_err(|error| {
            format!("请求语音接口失败：{}", error_chain(&error))
        })?,
    };
    let status = response.status();
    let bytes = read_response_bytes(response, cancel).await?;
    if !status.is_success() {
        return Err(response_error(
            status,
            &String::from_utf8_lossy(&bytes),
            resolved.api_key.as_deref(),
        ));
    }
    decode_speech_audio(&bytes)
}

#[allow(clippy::too_many_arguments)]
pub async fn send_video_request(
    client: &reqwest::Client,
    resolved: &ResolvedMedia,
    prompt: &str,
    width: u32,
    height: u32,
    num_frames: u32,
    steps: u32,
    cancel: &CancellationToken,
) -> Result<reqwest::Response, String> {
    let url = resolved.video_url()?;
    let headers = request_headers(resolved, Some("text/event-stream"))?;
    let body = video_request_body(&resolved.model.id, prompt, width, height, num_frames, steps);
    let request = client
        .post(url)
        .headers(headers)
        .json(&body)
        .timeout(Duration::from_secs(3600));
    let response = tokio::select! {
        _ = cancel.cancelled() => return Err("已取消".into()),
        result = request.send() => result.map_err(|error| {
            format!("请求视频接口失败：{}", error_chain(&error))
        })?,
    };
    if !response.status().is_success() {
        let status = response.status();
        let text = read_response_text(response, cancel).await?;
        return Err(response_error(status, &text, resolved.api_key.as_deref()));
    }
    Ok(response)
}

fn provider_view(provider: &Provider) -> ProviderView {
    ProviderView {
        id: provider.id.clone(),
        name: provider.name.clone(),
        template: provider.template.clone(),
        protocol: provider.protocol.clone(),
        base_url: provider.base_url.clone(),
        enabled: provider.enabled,
        has_api_key: provider
            .api_key
            .as_deref()
            .is_some_and(|key| !key.is_empty()),
        api_key_hint: provider.api_key.as_deref().and_then(api_key_hint),
        extra_headers: provider.extra_headers.clone(),
        send_extra_sampling: provider.send_extra_sampling,
        models: provider.models.clone(),
        active: provider.active,
        last_model: provider.last_model.clone(),
    }
}

fn api_key_hint(key: &str) -> Option<String> {
    let key = key.trim();
    if key.is_empty() {
        return None;
    }
    let chars = key.chars().collect::<Vec<_>>();
    if chars.len() <= 8 {
        return Some("••••".into());
    }
    Some(format!(
        "••••{}",
        chars[chars.len() - 4..].iter().collect::<String>()
    ))
}

fn normalize_provider(mut provider: Provider, strict: bool) -> Result<Provider, String> {
    provider.id = provider.id.trim().to_string();
    if provider.id.is_empty() {
        provider.id = uuid::Uuid::new_v4().to_string();
    }
    validate_provider_id(&provider.id)?;
    provider.name = provider.name.trim().chars().take(120).collect();
    if provider.name.is_empty() {
        provider.name = provider
            .template
            .trim()
            .chars()
            .take(120)
            .collect::<String>();
    }
    if provider.name.is_empty() {
        if strict {
            return Err("提供商名称不能为空".into());
        }
        provider.name = provider.id.clone();
    }
    provider.template = normalize_template(&provider.template);
    provider.protocol = normalize_protocol(&provider.protocol);
    provider.base_url = match normalize_base_url(&provider.base_url) {
        Ok(url) => url,
        Err(error) if strict => return Err(error),
        Err(_) => {
            return Err("baseUrl 无效".into());
        }
    };
    provider.api_key = provider
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .map(ToString::to_string);
    if provider
        .api_key
        .as_deref()
        .is_some_and(|key| key.contains(['\r', '\n']))
    {
        return Err("API Key 不能包含换行".into());
    }
    provider.extra_headers = normalize_headers(provider.extra_headers)?;
    provider.models = normalize_models(provider.models);
    provider.last_model = provider
        .last_model
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(ToString::to_string);
    if provider
        .last_model
        .as_ref()
        .is_some_and(|id| !provider.models.iter().any(|row| row.id == *id))
    {
        provider.last_model = None;
    }
    if provider.last_model.is_none() {
        provider.last_model = provider
            .models
            .iter()
            .find(|row| row.has_capability("chat"))
            .or_else(|| provider.models.first())
            .map(|row| row.id.clone());
    }
    Ok(provider)
}

fn normalize_disk(mut disk: ProviderDisk) -> (StoreState, bool) {
    let mut changed = disk.version < PROVIDER_DISK_VERSION;
    let original_providers = disk.providers.len();
    let mut providers = Vec::new();
    let mut seen_ids = HashSet::new();
    for provider in disk.providers {
        match normalize_provider(provider, false) {
            Ok(provider) if seen_ids.insert(provider.id.clone()) => providers.push(provider),
            Ok(_) | Err(_) => changed = true,
        }
    }
    if providers.len() != original_providers {
        changed = true;
    }
    let mut state = StoreState {
        providers,
        defaults: disk.defaults,
    };
    changed |= normalize_state(&mut state);
    if disk.version < PROVIDER_DISK_VERSION {
        disk.version = PROVIDER_DISK_VERSION;
    }
    (state, changed)
}

fn normalize_state(state: &mut StoreState) -> bool {
    let mut changed = false;
    for provider in &mut state.providers {
        if provider
            .last_model
            .as_ref()
            .is_some_and(|id| !provider.models.iter().any(|row| row.id == *id))
        {
            provider.last_model = provider
                .models
                .iter()
                .find(|row| row.has_capability("chat"))
                .or_else(|| provider.models.first())
                .map(|row| row.id.clone());
            changed = true;
        }
        if !provider.enabled && provider.active {
            provider.active = false;
            changed = true;
        }
    }
    let active_count = state
        .providers
        .iter()
        .filter(|provider| provider.enabled && provider.active)
        .count();
    if active_count > 1 {
        let mut kept = false;
        for provider in &mut state.providers {
            if provider.active {
                if kept || !provider.enabled {
                    provider.active = false;
                    changed = true;
                } else {
                    kept = true;
                }
            }
        }
    }
    changed |= sanitize_defaults(&mut state.defaults, &state.providers);
    changed
}

fn sanitize_defaults(defaults: &mut ProviderDefaults, providers: &[Provider]) -> bool {
    let mut changed = false;
    for role in ["chat", "speech", "image", "video"] {
        let target = default_target(defaults, role).cloned();
        let Some(target) = target else {
            continue;
        };
        let valid = providers.iter().any(|provider| {
            provider.enabled
                && provider.id == target.provider_id
                && provider
                    .models
                    .iter()
                    .any(|model| model.id == target.model_id && model_matches_role(model, role))
        });
        if !valid {
            set_default_target(defaults, role, None);
            changed = true;
        }
    }
    changed
}

fn auto_select_missing_defaults(
    providers: &[Provider],
    provider_id: &str,
    defaults: &mut ProviderDefaults,
) {
    let Some(provider) = providers
        .iter()
        .find(|item| item.id == provider_id && item.enabled)
    else {
        return;
    };
    for role in ["chat", "speech", "image", "video"] {
        if default_target(defaults, role).is_some() {
            continue;
        }
        if let Some(model) = provider
            .models
            .iter()
            .find(|model| model_matches_role(model, role))
        {
            set_default_target(
                defaults,
                role,
                Some(ProviderTarget {
                    provider_id: provider.id.clone(),
                    model_id: model.id.clone(),
                }),
            );
        }
    }
}

fn clear_provider_from_defaults(provider_id: &str, defaults: &mut ProviderDefaults) {
    for role in ["chat", "speech", "image", "video"] {
        if default_target(defaults, role).is_some_and(|target| target.provider_id == provider_id) {
            set_default_target(defaults, role, None);
        }
    }
}

fn normalize_models(models: Vec<ProviderModel>) -> Vec<ProviderModel> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for mut model in models.into_iter().take(MAX_MODELS) {
        model.id = model.id.trim().to_string();
        if model.id.is_empty() || !seen.insert(model.id.clone()) {
            continue;
        }
        model.name = model.name.trim().chars().take(160).collect();
        if model.name.is_empty() {
            model.name = model.id.clone();
        }
        model.capabilities = if model.capabilities.is_empty() {
            infer_model_capabilities(&model.id)
        } else {
            dedup_capabilities(
                model
                    .capabilities
                    .into_iter()
                    .map(|item| item.trim().to_ascii_lowercase())
                    .filter(|item| !item.is_empty())
                    .collect(),
            )
        };
        model.context_window = model.context_window.filter(|value| *value > 0);
        model.max_output_tokens = model.max_output_tokens.filter(|value| *value > 0);
        out.push(model);
    }
    out
}

fn normalize_protocol(raw: &str) -> String {
    let value = raw.trim().to_ascii_lowercase();
    match value.as_str() {
        "anthropic" | "claude" => "anthropic".into(),
        _ => "openai".into(),
    }
}

fn normalize_template(raw: &str) -> String {
    let value = raw.trim().to_ascii_lowercase();
    if value.is_empty() {
        "custom".into()
    } else {
        value
    }
}

fn validate_provider_id(id: &str) -> Result<(), String> {
    if id.is_empty() {
        return Err("提供商 id 不能为空".into());
    }
    if id.len() > 96
        || !id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
    {
        return Err("提供商 id 只能包含字母、数字、点、下划线和连字符".into());
    }
    Ok(())
}

pub fn normalize_base_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("Base URL 不能为空".into());
    }
    let parsed = url::Url::parse(trimmed).map_err(|error| format!("Base URL 无效：{error}"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("Base URL 只支持 http 或 https".into());
    }
    if parsed.host_str().is_none() {
        return Err("Base URL 缺少主机地址".into());
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err("Base URL 不能包含查询参数或锚点".into());
    }
    Ok(trimmed.to_string())
}

fn normalize_headers(
    headers: BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    for (key, value) in headers {
        let key = key.trim();
        if key.is_empty() {
            continue;
        }
        let value = value.trim();
        if key.contains(['\r', '\n']) || value.contains(['\r', '\n']) {
            return Err("自定义请求头不能包含换行".into());
        }
        HeaderName::from_bytes(key.as_bytes())
            .map_err(|error| format!("请求头名称无效（{key}）：{error}"))?;
        HeaderValue::from_str(value).map_err(|error| format!("请求头值无效（{key}）：{error}"))?;
        out.insert(key.to_string(), value.to_string());
    }
    Ok(out)
}

fn dedup_capabilities(capabilities: Vec<String>) -> Vec<String> {
    let order = [
        "chat",
        "vision",
        "tool-use",
        "reasoning",
        "speech",
        "audio",
        "image",
        "video",
    ];
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for wanted in order {
        if capabilities.iter().any(|item| item == wanted) && seen.insert(wanted.to_string()) {
            out.push(wanted.to_string());
        }
    }
    for item in capabilities {
        if seen.insert(item.clone()) {
            out.push(item);
        }
    }
    out
}

fn capability_aliases(capability: &str) -> &'static [&'static str] {
    match capability.trim().to_ascii_lowercase().as_str() {
        "speech" | "audio" | "voice" => &["speech", "audio"],
        "image" | "images" => &["image"],
        "video" | "videos" => &["video"],
        "chat" => &["chat"],
        "vision" => &["vision"],
        _ => &[],
    }
}

fn model_has_any_capability(model: &ProviderModel, capabilities: &[&str]) -> bool {
    capabilities
        .iter()
        .any(|capability| model.has_capability(capability))
}

fn role_for_capability(capability: &str) -> Option<&'static str> {
    match capability.trim().to_ascii_lowercase().as_str() {
        "chat" => Some("chat"),
        "speech" | "audio" | "voice" => Some("speech"),
        "image" | "images" => Some("image"),
        "video" | "videos" => Some("video"),
        _ => None,
    }
}

fn model_matches_role(model: &ProviderModel, role: &str) -> bool {
    match role {
        "chat" => model.has_capability("chat"),
        "speech" => model.has_capability("speech") || model.has_capability("audio"),
        "image" => model.has_capability("image"),
        "video" => model.has_capability("video"),
        _ => false,
    }
}

fn normalize_default_role(raw: &str) -> Result<&'static str, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "chat" => Ok("chat"),
        "speech" | "voice" | "audio" => Ok("speech"),
        "image" => Ok("image"),
        "video" => Ok("video"),
        other => Err(format!("未知的默认角色：{other}")),
    }
}

fn default_target<'a>(defaults: &'a ProviderDefaults, role: &str) -> Option<&'a ProviderTarget> {
    match role {
        "chat" => defaults.chat.as_ref(),
        "speech" => defaults.speech.as_ref(),
        "image" => defaults.image.as_ref(),
        "video" => defaults.video.as_ref(),
        _ => None,
    }
}

fn set_default_target(defaults: &mut ProviderDefaults, role: &str, target: Option<ProviderTarget>) {
    match role {
        "chat" => defaults.chat = target,
        "speech" => defaults.speech = target,
        "image" => defaults.image = target,
        "video" => defaults.video = target,
        _ => {}
    }
}

pub(crate) fn normalized_provider_ref(raw: &str) -> String {
    raw.trim()
        .strip_prefix("provider:")
        .unwrap_or(raw.trim())
        .to_string()
}

fn parse_provider_model_ref(raw: &str) -> (String, Option<String>) {
    let trimmed = raw.trim();
    let rest = trimmed.strip_prefix("provider:").unwrap_or(trimmed);
    if let Some((provider_id, model_id)) = rest.split_once(':') {
        (
            provider_id.trim().to_string(),
            (!model_id.trim().is_empty()).then(|| model_id.trim().to_string()),
        )
    } else {
        (rest.trim().to_string(), None)
    }
}

fn resolved_model(provider: &Provider, model: ProviderModel) -> ResolvedModel {
    ResolvedModel {
        provider_id: provider.id.clone(),
        provider_name: provider.name.clone(),
        template: provider.template.clone(),
        protocol: provider.protocol.clone(),
        base_url: provider.base_url.clone(),
        api_key: provider.api_key.clone(),
        extra_headers: provider.extra_headers.clone(),
        send_extra_sampling: provider.send_extra_sampling,
        last_model: provider.last_model.clone(),
        model,
    }
}

fn persist_state(path: &Path, state: &StoreState) -> Result<(), String> {
    let disk = ProviderDisk {
        version: PROVIDER_DISK_VERSION,
        providers: state.providers.clone(),
        defaults: state.defaults.clone(),
    };
    let mut bytes = serde_json::to_vec_pretty(&disk).map_err(|error| error.to_string())?;
    bytes.push(b'\n');
    write_private_atomic(path, &bytes)
}

fn write_private_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let temp = path.with_extension("tmp");
    let mut options = OpenOptions::new();
    options.create(true).truncate(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&temp)
        .map_err(|error| format!("创建临时提供商配置失败：{error}"))?;
    file.write_all(bytes)
        .map_err(|error| format!("写入临时提供商配置失败：{error}"))?;
    file.sync_all()
        .map_err(|error| format!("同步临时提供商配置失败：{error}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o600));
    }
    drop(file);
    if let Err(error) = std::fs::rename(&temp, path) {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("替换提供商配置失败：{error}"));
    }
    tighten_file_permissions(path);
    Ok(())
}

fn tighten_file_permissions(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = path;
}

fn quarantine_corrupt(path: &Path, error: &serde_json::Error) {
    let mut backup = path.with_extension("corrupt");
    let mut serial = 1u32;
    while backup.exists() {
        backup = path.with_extension(format!("corrupt.{serial}"));
        serial += 1;
    }
    match std::fs::rename(path, &backup) {
        Ok(()) => eprintln!(
            "模型提供商配置解析失败（{error}），已备份到 {}",
            backup.display()
        ),
        Err(rename_error) => eprintln!(
            "模型提供商配置解析失败（{error}），备份到 {} 也失败：{rename_error}",
            backup.display()
        ),
    }
}

fn request_headers(resolved: &ResolvedModel, accept: Option<&str>) -> Result<HeaderMap, String> {
    let mut headers = HeaderMap::new();
    if let Some(key) = resolved.api_key.as_deref().filter(|key| !key.is_empty()) {
        if resolved.protocol.eq_ignore_ascii_case("anthropic") {
            headers.insert(
                HeaderName::from_static("x-api-key"),
                HeaderValue::from_str(key).map_err(|_| "API Key 含有无效请求头字符".to_string())?,
            );
            headers.insert(
                HeaderName::from_static("anthropic-version"),
                HeaderValue::from_static(ANTHROPIC_VERSION),
            );
        } else {
            headers.insert(
                AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {key}"))
                    .map_err(|_| "API Key 含有无效请求头字符".to_string())?,
            );
        }
    }
    if let Some(accept) = accept {
        headers.insert(
            ACCEPT,
            HeaderValue::from_str(accept).map_err(|_| "Accept 请求头无效".to_string())?,
        );
    }
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    for (key, value) in &resolved.extra_headers {
        let name = HeaderName::from_bytes(key.as_bytes())
            .map_err(|error| format!("请求头名称无效（{key}）：{error}"))?;
        let value = HeaderValue::from_str(value)
            .map_err(|error| format!("请求头值无效（{key}）：{error}"))?;
        headers.insert(name, value);
    }
    Ok(headers)
}

fn request_headers_for_provider(
    provider: &Provider,
    accept: Option<&str>,
) -> Result<HeaderMap, String> {
    let resolved = ResolvedModel {
        provider_id: provider.id.clone(),
        provider_name: provider.name.clone(),
        template: provider.template.clone(),
        protocol: provider.protocol.clone(),
        base_url: provider.base_url.clone(),
        api_key: provider.api_key.clone(),
        extra_headers: provider.extra_headers.clone(),
        send_extra_sampling: provider.send_extra_sampling,
        last_model: provider.last_model.clone(),
        model: ProviderModel::default(),
    };
    request_headers(&resolved, accept)
}

struct ModelsFetchOutcome {
    status: StatusCode,
    models: Vec<ProviderModel>,
    message: String,
}

async fn fetch_models(
    client: &reqwest::Client,
    provider: &Provider,
) -> Result<ModelsFetchOutcome, String> {
    let url = endpoint_for(&provider.protocol, &provider.base_url, EndpointKind::Models)?;
    let headers = request_headers_for_provider(provider, Some("application/json"))?;
    let response = client
        .get(url)
        .headers(headers)
        .timeout(Duration::from_secs(25))
        .send()
        .await
        .map_err(|error| format!("连接模型提供商失败：{}", error_chain(&error)))?;
    let status = response.status();
    let text = response
        .bytes()
        .await
        .map_err(|error| format!("读取模型列表失败：{}", error_chain(&error)))?;
    let text = String::from_utf8_lossy(&text);
    if !status.is_success() {
        return Ok(ModelsFetchOutcome {
            status,
            models: Vec::new(),
            message: response_error(status, &text, provider.api_key.as_deref()),
        });
    }
    let value: Value =
        serde_json::from_str(&text).map_err(|error| format!("模型列表响应无效：{error}"))?;
    let models = parse_models_response(&value);
    let message = format!("连接成功，发现 {} 个模型", models.len());
    Ok(ModelsFetchOutcome {
        status,
        models,
        message,
    })
}

fn parse_models_response(value: &Value) -> Vec<ProviderModel> {
    let rows = value
        .get("data")
        .and_then(Value::as_array)
        .or_else(|| value.get("models").and_then(Value::as_array))
        .cloned()
        .unwrap_or_default();
    let mut models = Vec::new();
    let mut seen = HashSet::new();
    for row in rows {
        let raw_id = row
            .get("id")
            .or_else(|| row.get("name"))
            .or_else(|| row.get("model"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let id = raw_id.strip_prefix("models/").unwrap_or(raw_id).trim();
        if id.is_empty() || !seen.insert(id.to_string()) {
            continue;
        }
        let name = row
            .get("display_name")
            .or_else(|| row.get("displayName"))
            .or_else(|| row.get("name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty() && *name != raw_id)
            .unwrap_or(id);
        let explicit = row
            .get("capabilities")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|item| item.trim().to_ascii_lowercase())
                    .filter(|item| !item.is_empty())
                    .collect::<Vec<_>>()
            })
            .filter(|items| !items.is_empty());
        let capabilities = explicit.unwrap_or_else(|| infer_model_capabilities(id));
        let context_window = first_positive_u64(
            &row,
            &[
                "context_window",
                "contextWindow",
                "context_length",
                "contextLength",
                "max_context_tokens",
                "max_input_tokens",
            ],
        );
        let max_output_tokens = first_positive_u64(
            &row,
            &[
                "max_output_tokens",
                "maxOutputTokens",
                "max_completion_tokens",
                "max_tokens",
                "output_token_limit",
            ],
        );
        let loaded = row
            .get("mimi")
            .and_then(|mimi| mimi.get("loaded"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || row.get("loaded").and_then(Value::as_bool).unwrap_or(false);
        models.push((
            loaded,
            ProviderModel {
                id: id.to_string(),
                name: name.to_string(),
                capabilities: dedup_capabilities(capabilities),
                context_window,
                max_output_tokens,
                manual: false,
            },
        ));
        if models.len() >= MAX_MODELS {
            break;
        }
    }
    // Prefer the model the local gateway already has resident so the default
    // chat selection does not immediately trigger another model swap.
    models.sort_by_key(|(loaded, _)| !loaded);
    models.into_iter().map(|(_, model)| model).collect()
}

fn first_positive_u64(row: &Value, keys: &[&str]) -> Option<u64> {
    keys.iter().find_map(|key| {
        row.get(*key)
            .and_then(Value::as_u64)
            .filter(|value| *value > 0)
    })
}

fn merge_discovered_models(
    existing: &[ProviderModel],
    discovered: Vec<ProviderModel>,
) -> Vec<ProviderModel> {
    let mut existing_by_id = existing
        .iter()
        .cloned()
        .map(|model| (model.id.clone(), model))
        .collect::<HashMap<_, _>>();
    let mut seen = HashSet::new();
    let mut merged = Vec::new();
    for mut incoming in discovered {
        if !seen.insert(incoming.id.clone()) {
            continue;
        }
        if let Some(previous) = existing_by_id.remove(&incoming.id) {
            if !previous.capabilities.is_empty() {
                incoming.capabilities = previous.capabilities;
            }
            if previous.name != previous.id && !previous.name.is_empty() {
                incoming.name = previous.name;
            }
            if previous.context_window.is_some() {
                incoming.context_window = previous.context_window;
            }
            if previous.max_output_tokens.is_some() {
                incoming.max_output_tokens = previous.max_output_tokens;
            }
            if previous.manual {
                incoming.manual = true;
            }
        }
        merged.push(incoming);
    }
    // The remote service is authoritative for discovered models: drop any local
    // model it no longer returns (e.g. one deleted upstream). Keep models the
    // user added manually so a refresh never removes them.
    for previous in existing {
        if previous.manual && seen.insert(previous.id.clone()) {
            merged.push(previous.clone());
        }
    }
    merged
}

fn response_error(status: StatusCode, body: &str, api_key: Option<&str>) -> String {
    let detail = extract_error_message(body)
        .unwrap_or_else(|| body.trim().chars().take(MAX_ERROR_BODY_CHARS).collect());
    let detail = sanitize_secret(&detail, api_key);
    if detail.is_empty() {
        format!("提供商返回 HTTP {}", status.as_u16())
    } else {
        format!(
            "提供商返回 HTTP {}：{}",
            status.as_u16(),
            detail
                .chars()
                .take(MAX_ERROR_BODY_CHARS)
                .collect::<String>()
        )
    }
}

fn sanitize_secret(text: &str, secret: Option<&str>) -> String {
    match secret.map(str::trim).filter(|secret| !secret.is_empty()) {
        Some(secret) => text.replace(secret, "[redacted]"),
        None => text.to_string(),
    }
}

fn extract_error_message(body: &str) -> Option<String> {
    let value: Value = serde_json::from_str(body).ok()?;
    if let Some(message) = value
        .pointer("/error/message")
        .and_then(Value::as_str)
        .or_else(|| value.get("message").and_then(Value::as_str))
        .or_else(|| {
            value
                .pointer("/error/error/message")
                .and_then(Value::as_str)
        })
    {
        return Some(message.to_string());
    }
    value
        .get("error")
        .and_then(Value::as_str)
        .map(str::to_string)
}

async fn read_response_bytes(
    response: reqwest::Response,
    cancel: &CancellationToken,
) -> Result<Vec<u8>, String> {
    tokio::select! {
        _ = cancel.cancelled() => Err("已取消".into()),
        result = response.bytes() => result
            .map(|bytes| bytes.to_vec())
            .map_err(|error| format!("读取模型响应失败：{}", error_chain(&error))),
    }
}

async fn read_response_text(
    response: reqwest::Response,
    cancel: &CancellationToken,
) -> Result<String, String> {
    read_response_bytes(response, cancel)
        .await
        .map(|bytes| String::from_utf8_lossy(&bytes).to_string())
}

fn openai_body_to_anthropic(
    resolved: &ResolvedChat,
    settings: &Settings,
    body: &Value,
) -> Result<Value, String> {
    let rows = body
        .get("messages")
        .and_then(Value::as_array)
        .ok_or_else(|| "聊天请求缺少 messages".to_string())?;
    let (system, messages) = convert_messages_to_anthropic(rows)?;
    let mut anthropic = Map::new();
    anthropic.insert("model".into(), Value::String(resolved.model.id.clone()));
    anthropic.insert("messages".into(), Value::Array(messages));
    anthropic.insert(
        "stream".into(),
        json!(body.get("stream").and_then(Value::as_bool).unwrap_or(true)),
    );
    if let Some(system) = system.filter(|value| !value.trim().is_empty()) {
        anthropic.insert("system".into(), Value::String(system));
    }
    let configured_max = body
        .get("max_tokens")
        .and_then(Value::as_u64)
        .filter(|value| *value > 0);
    let effective_effort = body
        .get("reasoning_effort")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            (settings.thinking_mode != "off")
                .then(|| settings.effective_reasoning_effort().map(str::to_string))
                .flatten()
        })
        .filter(|effort| effort != "none");
    let thinking_budget = if resolved.model.has_capability("reasoning") {
        effective_effort.as_deref().map(|effort| match effort {
            "low" => 1024u64,
            "high" => 8192,
            "xhigh" => 16384,
            _ => 4096,
        })
    } else {
        None
    };
    let fallback_max = thinking_budget
        .map(|budget| budget.saturating_add(4096))
        .unwrap_or(DEFAULT_ANTHROPIC_MAX_TOKENS);
    let mut max_tokens = configured_max
        .or(resolved.model.max_output_tokens)
        .unwrap_or(fallback_max);
    let mut thinking_enabled = false;
    if let Some(budget) = thinking_budget {
        if max_tokens <= budget + 512 && configured_max.is_none() {
            max_tokens = budget.saturating_add(4096);
        }
        if max_tokens > budget + 512 {
            thinking_enabled = true;
            anthropic.insert(
                "thinking".into(),
                json!({"type": "enabled", "budget_tokens": budget}),
            );
        }
    }
    anthropic.insert("max_tokens".into(), json!(max_tokens));
    if let Some(temperature) = body.get("temperature").and_then(Value::as_f64) {
        anthropic.insert(
            "temperature".into(),
            json!(if thinking_enabled { 1.0 } else { temperature }),
        );
    }
    if !thinking_enabled {
        if let Some(top_p) = body.get("top_p").and_then(Value::as_f64) {
            anthropic.insert("top_p".into(), json!(top_p));
        }
    }
    if !thinking_enabled && resolved.send_extra_sampling {
        if let Some(top_k) = body.get("top_k").and_then(Value::as_i64) {
            anthropic.insert("top_k".into(), json!(top_k));
        }
    }
    if let Some(tools) = body.get("tools").and_then(Value::as_array) {
        let converted = tools
            .iter()
            .filter_map(openai_tool_to_anthropic)
            .collect::<Vec<_>>();
        if !converted.is_empty() {
            anthropic.insert("tools".into(), Value::Array(converted));
            anthropic.insert("tool_choice".into(), json!({"type": "auto"}));
        }
    }
    Ok(Value::Object(anthropic))
}

fn convert_messages_to_anthropic(rows: &[Value]) -> Result<(Option<String>, Vec<Value>), String> {
    let mut system_parts = Vec::new();
    let mut messages: Vec<Value> = Vec::new();
    for row in rows {
        let role = row.get("role").and_then(Value::as_str).unwrap_or("user");
        if role == "system" {
            if let Some(text) = message_text(row.get("content")) {
                if !text.trim().is_empty() {
                    system_parts.push(text);
                }
            }
            continue;
        }
        if role == "tool" {
            let call_id = row
                .get("tool_call_id")
                .or_else(|| row.get("toolCallId"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let content = message_text(row.get("content")).unwrap_or_default();
            push_anthropic_message(
                &mut messages,
                "user",
                vec![json!({
                    "type": "tool_result",
                    "tool_use_id": call_id,
                    "content": content,
                })],
            );
            continue;
        }
        let target_role = if role == "assistant" {
            "assistant"
        } else {
            "user"
        };
        let mut blocks = Vec::new();
        if let Some(content) = row.get("content") {
            blocks.extend(convert_content_to_anthropic(content)?);
        }
        if target_role == "assistant" {
            if let Some(calls) = row.get("tool_calls").and_then(Value::as_array) {
                for call in calls {
                    let fallback_id = uuid::Uuid::new_v4().to_string();
                    let id = call
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or(&fallback_id);
                    let function = call.get("function").unwrap_or(call);
                    let name = function
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("tool");
                    let input = match function.get("arguments") {
                        Some(Value::String(arguments)) => serde_json::from_str::<Value>(arguments)
                            .ok()
                            .filter(Value::is_object)
                            .unwrap_or_else(|| json!({"_raw": arguments})),
                        Some(value) if value.is_object() => value.clone(),
                        _ => json!({}),
                    };
                    blocks.push(json!({
                        "type": "tool_use",
                        "id": id,
                        "name": name,
                        "input": input,
                    }));
                }
            }
        }
        if blocks.is_empty() {
            continue;
        }
        push_anthropic_message(&mut messages, target_role, blocks);
    }
    Ok((
        (!system_parts.is_empty()).then(|| system_parts.join("\n\n")),
        messages,
    ))
}

fn push_anthropic_message(messages: &mut Vec<Value>, role: &str, blocks: Vec<Value>) {
    if blocks.is_empty() {
        return;
    }
    if let Some(last) = messages.last_mut() {
        if last.get("role").and_then(Value::as_str) == Some(role) {
            if let Some(content) = last.get_mut("content").and_then(Value::as_array_mut) {
                content.extend(blocks);
                return;
            }
        }
    }
    messages.push(json!({"role": role, "content": blocks}));
}

fn convert_content_to_anthropic(content: &Value) -> Result<Vec<Value>, String> {
    match content {
        Value::String(text) => Ok(if text.is_empty() {
            Vec::new()
        } else {
            vec![json!({"type": "text", "text": text})]
        }),
        Value::Array(parts) => {
            let mut blocks = Vec::new();
            for part in parts {
                match part.get("type").and_then(Value::as_str) {
                    Some("text") | Some("input_text") | Some("output_text") => {
                        if let Some(text) = part.get("text").and_then(Value::as_str) {
                            blocks.push(json!({"type": "text", "text": text}));
                        }
                    }
                    Some("image_url") => {
                        let url = part
                            .get("image_url")
                            .and_then(|value| {
                                value
                                    .get("url")
                                    .and_then(Value::as_str)
                                    .or_else(|| value.as_str())
                            })
                            .unwrap_or("");
                        if let Some(block) = anthropic_image_block(url) {
                            blocks.push(block);
                        }
                    }
                    Some("image") => blocks.push(part.clone()),
                    Some("thinking")
                    | Some("redacted_thinking")
                    | Some("tool_use")
                    | Some("tool_result") => blocks.push(part.clone()),
                    Some(_) => {
                        if let Some(text) = part.get("text").and_then(Value::as_str) {
                            blocks.push(json!({"type": "text", "text": text}));
                        }
                    }
                    None => {
                        if let Some(text) = part.as_str() {
                            blocks.push(json!({"type": "text", "text": text}));
                        }
                    }
                }
            }
            Ok(blocks)
        }
        Value::Object(_) => convert_content_to_anthropic(&Value::Array(vec![content.clone()])),
        _ => Ok(Vec::new()),
    }
}

fn anthropic_image_block(url: &str) -> Option<Value> {
    let url = url.trim();
    if let Some(rest) = url.strip_prefix("data:") {
        let (meta, data) = rest.split_once(',')?;
        let media_type = meta.split(';').next().unwrap_or("image/png");
        let encoding = meta
            .split(';')
            .nth(1)
            .unwrap_or("base64")
            .trim()
            .to_ascii_lowercase();
        if encoding != "base64" {
            return None;
        }
        return Some(json!({
            "type": "image",
            "source": {
                "type": "base64",
                "media_type": media_type,
                "data": data,
            }
        }));
    }
    if url.starts_with("http://") || url.starts_with("https://") {
        return Some(json!({
            "type": "image",
            "source": {"type": "url", "url": url}
        }));
    }
    None
}

fn openai_tool_to_anthropic(tool: &Value) -> Option<Value> {
    let function = tool.get("function").unwrap_or(tool);
    let name = function.get("name").and_then(Value::as_str)?;
    let description = function
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("");
    let input_schema = function
        .get("parameters")
        .cloned()
        .unwrap_or_else(|| json!({"type": "object", "properties": {}}));
    Some(json!({
        "name": name,
        "description": description,
        "input_schema": input_schema,
    }))
}

fn message_text(content: Option<&Value>) -> Option<String> {
    match content? {
        Value::String(text) => Some(text.clone()),
        Value::Array(parts) => {
            let texts = parts
                .iter()
                .filter_map(|part| {
                    part.get("text")
                        .and_then(Value::as_str)
                        .or_else(|| part.as_str())
                })
                .collect::<Vec<_>>();
            (!texts.is_empty()).then(|| texts.join("\n"))
        }
        _ => None,
    }
}

fn parse_nonstream_response<F>(
    resolved: &ResolvedChat,
    value: &Value,
    on_delta: &mut F,
) -> Result<ChatCompletion, String>
where
    F: FnMut(&StreamDelta),
{
    if let Some(error) = stream_error_message(value) {
        return Err(error);
    }
    let mut accumulator = StreamAccumulator::new();
    if resolved.protocol.eq_ignore_ascii_case("anthropic") && value.get("choices").is_none() {
        accumulator.consume_anthropic_nonstream(value)?;
    } else {
        accumulator.consume_openai_message(value)?;
    }
    let delta = accumulator.take_pending_delta();
    if delta.content_nonempty()
        || delta.reasoning_nonempty()
        || !delta.tool_calls.is_empty()
        || delta.usage.is_some()
        || delta.finish_reason.is_some()
    {
        on_delta(&delta);
    }
    Ok(accumulator.finish())
}

fn parse_sse_offline<F>(
    resolved: &ResolvedChat,
    bytes: &[u8],
    on_delta: &mut F,
) -> Result<ChatCompletion, String>
where
    F: FnMut(&StreamDelta),
{
    let mut decoder = SseDecoder::default();
    let mut accumulator = StreamAccumulator::new();
    let cancel = CancellationToken::new();
    for event in decoder.feed(bytes) {
        if handle_sse_event(resolved, &event, &mut accumulator, on_delta, &cancel)? {
            return Ok(accumulator.finish());
        }
    }
    for event in decoder.finish() {
        if handle_sse_event(resolved, &event, &mut accumulator, on_delta, &cancel)? {
            return Ok(accumulator.finish());
        }
    }
    Ok(accumulator.finish())
}

fn handle_sse_event<F>(
    resolved: &ResolvedChat,
    event: &SseEvent,
    accumulator: &mut StreamAccumulator,
    on_delta: &mut F,
    cancel: &CancellationToken,
) -> Result<bool, String>
where
    F: FnMut(&StreamDelta),
{
    if cancel.is_cancelled() {
        accumulator.completion.interrupted = true;
        return Ok(true);
    }
    let data = event.data.trim();
    if data.is_empty() {
        return Ok(false);
    }
    if data == "[DONE]" {
        return Ok(true);
    }
    let Ok(value) = serde_json::from_str::<Value>(data) else {
        return Ok(false);
    };
    if let Some(error) = stream_error_message(&value) {
        return Err(error);
    }
    let is_anthropic =
        resolved.protocol.eq_ignore_ascii_case("anthropic") && value.get("choices").is_none();
    if is_anthropic {
        let (delta, done) = accumulator.consume_anthropic_event(&value)?;
        if delta.content_nonempty()
            || delta.reasoning_nonempty()
            || !delta.tool_calls.is_empty()
            || delta.usage.is_some()
            || delta.finish_reason.is_some()
        {
            on_delta(&delta);
        }
        return Ok(done);
    }
    let delta = accumulator.consume_openai_delta(&value)?;
    if delta.content_nonempty()
        || delta.reasoning_nonempty()
        || !delta.tool_calls.is_empty()
        || delta.usage.is_some()
        || delta.finish_reason.is_some()
    {
        on_delta(&delta);
    }
    Ok(false)
}

impl StreamDelta {
    fn content_nonempty(&self) -> bool {
        !self.content.is_empty()
    }

    fn reasoning_nonempty(&self) -> bool {
        !self.reasoning.is_empty()
    }
}

struct StreamAccumulator {
    completion: ChatCompletion,
    pending: StreamDelta,
    anthropic_blocks: Vec<AnthropicBlock>,
    anthropic_tool_slots: HashMap<u64, usize>,
    anthropic_next_tool: usize,
}

#[derive(Clone, Default)]
struct AnthropicBlock {
    tool_slot: Option<usize>,
}

impl StreamAccumulator {
    fn new() -> Self {
        Self {
            completion: ChatCompletion::default(),
            pending: StreamDelta::default(),
            anthropic_blocks: Vec::new(),
            anthropic_tool_slots: HashMap::new(),
            anthropic_next_tool: 0,
        }
    }

    fn take_pending_delta(&mut self) -> StreamDelta {
        std::mem::take(&mut self.pending)
    }

    fn ensure_tool(&mut self, index: usize) -> &mut ToolCall {
        while self.completion.tool_calls.len() <= index {
            self.completion.tool_calls.push(ToolCall::default());
        }
        &mut self.completion.tool_calls[index]
    }

    fn apply_tool_delta(&mut self, delta: ToolCallDelta) {
        let target = self.ensure_tool(delta.index);
        if let Some(id) = delta.id.as_deref().filter(|value| !value.is_empty()) {
            target.id = id.to_string();
        }
        if let Some(name) = delta.name.as_deref().filter(|value| !value.is_empty()) {
            target.name = name.to_string();
        }
        target.arguments.push_str(&delta.arguments);
        self.pending.tool_calls.push(delta);
    }

    fn consume_openai_delta(&mut self, value: &Value) -> Result<StreamDelta, String> {
        let mut delta = StreamDelta::default();
        if let Some(usage) = value.get("usage").filter(|usage| usage.is_object()) {
            let parsed = parse_usage(usage);
            self.completion.usage.merge(&parsed);
            delta.usage = Some(parsed);
        }
        let choice = value
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|rows| rows.first());
        let Some(choice) = choice else {
            return Ok(delta);
        };
        let source = choice
            .get("delta")
            .or_else(|| choice.get("message"))
            .unwrap_or(&Value::Null);
        let (content, reasoning) = openai_content_and_reasoning(source);
        if !content.is_empty() {
            self.completion.content.push_str(&content);
            delta.content.push_str(&content);
        }
        if !reasoning.is_empty() {
            self.completion.reasoning.push_str(&reasoning);
            delta.reasoning.push_str(&reasoning);
        }
        let tool_deltas = parse_openai_tool_deltas(source);
        for tool_delta in &tool_deltas {
            let target = self.ensure_tool(tool_delta.index);
            if let Some(id) = tool_delta.id.as_deref() {
                target.id = id.to_string();
            }
            if let Some(name) = tool_delta.name.as_deref() {
                target.name = name.to_string();
            }
            target.arguments.push_str(&tool_delta.arguments);
        }
        if !tool_deltas.is_empty() {
            self.pending.tool_calls.extend(tool_deltas.clone());
        }
        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
            self.completion.finish_reason = Some(reason.to_string());
            delta.finish_reason = Some(reason.to_string());
        }
        self.pending.content.push_str(&delta.content);
        self.pending.reasoning.push_str(&delta.reasoning);
        if delta.usage.is_some() {
            self.pending.usage = delta.usage.clone();
        }
        if delta.finish_reason.is_some() {
            self.pending.finish_reason = delta.finish_reason.clone();
        }
        Ok(delta)
    }

    fn consume_openai_message(&mut self, value: &Value) -> Result<(), String> {
        let choice = value
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|rows| rows.first())
            .ok_or_else(|| {
                extract_error_message(&value.to_string())
                    .unwrap_or_else(|| "模型响应缺少 choices".into())
            })?;
        let message = choice.get("message").unwrap_or(&Value::Null);
        let (content, reasoning) = openai_content_and_reasoning(message);
        self.completion.content.push_str(&content);
        self.completion.reasoning.push_str(&reasoning);
        self.pending.content.push_str(&content);
        self.pending.reasoning.push_str(&reasoning);
        let tool_deltas = parse_openai_tool_deltas(message);
        for tool_delta in tool_deltas {
            self.apply_tool_delta(tool_delta);
        }
        if let Some(usage) = value.get("usage").filter(|usage| usage.is_object()) {
            let parsed = parse_usage(usage);
            self.completion.usage.merge(&parsed);
            self.pending.usage = Some(parsed);
        }
        let finish = choice
            .get("finish_reason")
            .or_else(|| value.get("finish_reason"))
            .and_then(Value::as_str)
            .map(str::to_string);
        if finish.is_some() {
            self.completion.finish_reason = finish.clone();
            self.pending.finish_reason = finish;
        }
        Ok(())
    }

    fn consume_anthropic_event(&mut self, value: &Value) -> Result<(StreamDelta, bool), String> {
        let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
        let mut delta = StreamDelta::default();
        match kind {
            "message_start" => {
                if let Some(usage) = value.pointer("/message/usage") {
                    let parsed = parse_usage(usage);
                    self.completion.usage.merge(&parsed);
                    delta.usage = Some(parsed);
                }
            }
            "content_block_start" => {
                let block_index = value.get("index").and_then(Value::as_u64).unwrap_or(0);
                let block = value.get("content_block").unwrap_or(&Value::Null);
                let block_type = block
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if block_type == "tool_use" {
                    let slot = self.anthropic_next_tool;
                    self.anthropic_next_tool += 1;
                    self.anthropic_tool_slots.insert(block_index, slot);
                    let id = block
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let name = block
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let mut tool_delta = ToolCallDelta {
                        index: slot,
                        id: (!id.is_empty()).then_some(id),
                        name: (!name.is_empty()).then_some(name),
                        arguments: String::new(),
                    };
                    if let Some(input) = block
                        .get("input")
                        .filter(|input| input.as_object().is_some_and(|object| !object.is_empty()))
                    {
                        let arguments = input.to_string();
                        tool_delta.arguments = arguments;
                    }
                    self.apply_tool_delta(tool_delta.clone());
                    delta.tool_calls.push(tool_delta);
                } else if block_type == "text" {
                    if let Some(text) = block.get("text").and_then(Value::as_str) {
                        if !text.is_empty() {
                            self.completion.content.push_str(text);
                            self.pending.content.push_str(text);
                            delta.content.push_str(text);
                        }
                    }
                } else if block_type == "thinking" {
                    if let Some(text) = block.get("thinking").and_then(Value::as_str) {
                        if !text.is_empty() {
                            self.completion.reasoning.push_str(text);
                            self.pending.reasoning.push_str(text);
                            delta.reasoning.push_str(text);
                        }
                    }
                }
                while self.anthropic_blocks.len() <= block_index as usize {
                    self.anthropic_blocks.push(AnthropicBlock::default());
                }
                self.anthropic_blocks[block_index as usize] = AnthropicBlock {
                    tool_slot: self.anthropic_tool_slots.get(&block_index).copied(),
                };
            }
            "content_block_delta" => {
                let block_index = value.get("index").and_then(Value::as_u64).unwrap_or(0);
                let block_delta = value.get("delta").unwrap_or(&Value::Null);
                let delta_type = block_delta
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                match delta_type {
                    "text_delta" => {
                        if let Some(text) = block_delta.get("text").and_then(Value::as_str) {
                            self.completion.content.push_str(text);
                            self.pending.content.push_str(text);
                            delta.content.push_str(text);
                        }
                    }
                    "thinking_delta" => {
                        if let Some(text) = block_delta
                            .get("thinking")
                            .or_else(|| block_delta.get("text"))
                            .and_then(Value::as_str)
                        {
                            self.completion.reasoning.push_str(text);
                            self.pending.reasoning.push_str(text);
                            delta.reasoning.push_str(text);
                        }
                    }
                    "input_json_delta" => {
                        if let Some(partial) =
                            block_delta.get("partial_json").and_then(Value::as_str)
                        {
                            let slot = self
                                .anthropic_blocks
                                .get(block_index as usize)
                                .and_then(|block| block.tool_slot)
                                .or_else(|| self.anthropic_tool_slots.get(&block_index).copied());
                            if let Some(slot) = slot {
                                let tool_delta = ToolCallDelta {
                                    index: slot,
                                    id: None,
                                    name: None,
                                    arguments: partial.to_string(),
                                };
                                self.apply_tool_delta(tool_delta.clone());
                                delta.tool_calls.push(tool_delta);
                            }
                        }
                    }
                    _ => {}
                }
            }
            "message_delta" => {
                if let Some(usage) = value.get("usage") {
                    let parsed = parse_usage(usage);
                    self.completion.usage.merge(&parsed);
                    delta.usage = Some(parsed);
                }
                if let Some(reason) = value
                    .get("delta")
                    .and_then(|delta| delta.get("stop_reason"))
                    .and_then(Value::as_str)
                {
                    self.completion.finish_reason = Some(reason.to_string());
                    delta.finish_reason = Some(reason.to_string());
                }
            }
            "message_stop" => return Ok((delta, true)),
            "error" => {
                let message = value
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .or_else(|| value.get("message").and_then(Value::as_str))
                    .unwrap_or("Anthropic 流返回错误");
                return Err(message.to_string());
            }
            _ => {}
        }
        self.pending.usage = delta.usage.clone().or(self.pending.usage.take());
        if let Some(reason) = delta.finish_reason.as_ref() {
            self.pending.finish_reason = Some(reason.clone());
        }
        Ok((delta, false))
    }

    fn consume_anthropic_nonstream(&mut self, value: &Value) -> Result<(), String> {
        let blocks = value
            .get("content")
            .and_then(Value::as_array)
            .ok_or_else(|| "Anthropic 响应缺少 content".to_string())?;
        for (index, block) in blocks.iter().enumerate() {
            match block.get("type").and_then(Value::as_str).unwrap_or("") {
                "text" => {
                    if let Some(text) = block.get("text").and_then(Value::as_str) {
                        self.completion.content.push_str(text);
                        self.pending.content.push_str(text);
                    }
                }
                "thinking" => {
                    if let Some(text) = block.get("thinking").and_then(Value::as_str) {
                        self.completion.reasoning.push_str(text);
                        self.pending.reasoning.push_str(text);
                    }
                }
                "tool_use" => {
                    let id = block
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let name = block
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let arguments = block
                        .get("input")
                        .map(Value::to_string)
                        .unwrap_or_else(|| "{}".into());
                    self.apply_tool_delta(ToolCallDelta {
                        index,
                        id: (!id.is_empty()).then_some(id),
                        name: (!name.is_empty()).then_some(name),
                        arguments,
                    });
                }
                _ => {}
            }
        }
        if let Some(usage) = value.get("usage") {
            let parsed = parse_usage(usage);
            self.completion.usage.merge(&parsed);
            self.pending.usage = Some(parsed);
        }
        if let Some(reason) = value.get("stop_reason").and_then(Value::as_str) {
            self.completion.finish_reason = Some(reason.to_string());
            self.pending.finish_reason = Some(reason.to_string());
        }
        Ok(())
    }

    fn finish(mut self) -> ChatCompletion {
        for (index, call) in self.completion.tool_calls.iter_mut().enumerate() {
            if call.id.trim().is_empty() {
                call.id = format!("call_{index}");
            }
        }
        self.completion
    }
}

fn parse_openai_tool_deltas(container: &Value) -> Vec<ToolCallDelta> {
    let rows = container
        .get("tool_calls")
        .and_then(Value::as_array)
        .or_else(|| {
            container
                .get("delta")
                .and_then(|delta| delta.get("tool_calls"))
                .and_then(Value::as_array)
        });
    let Some(rows) = rows else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (position, row) in rows.iter().enumerate() {
        let index = row
            .get("index")
            .and_then(Value::as_u64)
            .map(|value| value as usize)
            .unwrap_or(position);
        let id = row
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToString::to_string);
        let function = row.get("function").unwrap_or(row);
        let name = function
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToString::to_string);
        let arguments = match function.get("arguments") {
            Some(Value::String(value)) => value.clone(),
            Some(Value::Null) | None => String::new(),
            Some(value) => value.to_string(),
        };
        out.push(ToolCallDelta {
            index,
            id,
            name,
            arguments,
        });
    }
    out
}

fn openai_content_and_reasoning(container: &Value) -> (String, String) {
    let mut content = String::new();
    let mut reasoning = String::new();
    match container.get("content") {
        Some(Value::String(text)) => content.push_str(text),
        Some(Value::Array(parts)) => {
            for part in parts {
                let kind = part.get("type").and_then(Value::as_str).unwrap_or("text");
                let text = part
                    .get("text")
                    .or_else(|| part.get("content"))
                    .or_else(|| part.get("thinking"))
                    .and_then(Value::as_str)
                    .or_else(|| part.as_str())
                    .unwrap_or("");
                if matches!(kind, "reasoning" | "thinking") {
                    reasoning.push_str(text);
                } else {
                    content.push_str(text);
                }
            }
        }
        _ => {}
    }
    for key in ["reasoning_content", "reasoning", "thinking"] {
        if let Some(value) = container.get(key) {
            reasoning.push_str(&reasoning_value_text(value));
        }
    }
    if reasoning.is_empty() {
        if let Some(details) = container.get("reasoning_details").and_then(Value::as_array) {
            for detail in details {
                if let Some(text) = detail
                    .get("text")
                    .or_else(|| detail.get("content"))
                    .or_else(|| detail.get("reasoning"))
                    .and_then(Value::as_str)
                {
                    reasoning.push_str(text);
                }
            }
        }
    }
    (content, reasoning)
}

fn reasoning_value_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Object(object) => object
            .get("text")
            .or_else(|| object.get("content"))
            .or_else(|| object.get("thinking"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        Value::Array(parts) => parts.iter().map(reasoning_value_text).collect::<String>(),
        _ => String::new(),
    }
}

fn parse_usage(value: &Value) -> ChatUsage {
    let prompt = value
        .get("prompt_tokens")
        .or_else(|| value.get("input_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let completion = value
        .get("completion_tokens")
        .or_else(|| value.get("output_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cached = value
        .pointer("/prompt_tokens_details/cached_tokens")
        .or_else(|| value.pointer("/input_tokens_details/cached_tokens"))
        .or_else(|| value.get("cache_read_input_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let reasoning = value
        .pointer("/completion_tokens_details/reasoning_tokens")
        .or_else(|| value.get("reasoning_tokens"))
        .and_then(Value::as_u64);
    ChatUsage {
        prompt_tokens: prompt,
        completion_tokens: completion,
        cached_tokens: cached,
        reasoning_tokens: reasoning,
    }
}

fn extract_visible_text(resolved: &ResolvedChat, value: &Value) -> Result<String, String> {
    if let Some(error) = stream_error_message(value) {
        return Err(error);
    }
    if resolved.protocol.eq_ignore_ascii_case("anthropic") && value.get("choices").is_none() {
        let blocks = value
            .get("content")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                extract_error_message(&value.to_string())
                    .unwrap_or_else(|| "Anthropic 响应缺少 content".into())
            })?;
        return Ok(blocks
            .iter()
            .filter_map(|block| {
                (block.get("type").and_then(Value::as_str) == Some("text"))
                    .then(|| block.get("text").and_then(Value::as_str))
                    .flatten()
            })
            .collect::<Vec<_>>()
            .join(""));
    }
    let choice = value
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|rows| rows.first())
        .ok_or_else(|| {
            extract_error_message(&value.to_string())
                .unwrap_or_else(|| "模型响应缺少 choices".into())
        })?;
    if let Some(message) = choice.get("message") {
        let (content, _) = openai_content_and_reasoning(message);
        return Ok(content);
    }
    Ok(choice
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string())
}

fn stream_error_message(value: &Value) -> Option<String> {
    if value.get("type").and_then(Value::as_str) == Some("error") {
        return extract_error_message(&value.to_string()).or_else(|| Some("模型流返回错误".into()));
    }
    value
        .get("error")
        .filter(|error| !error.is_null())
        .map(|error| {
            error
                .get("message")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| error.as_str().map(str::to_string))
                .unwrap_or_else(|| error.to_string())
        })
}

fn decode_speech_audio(bytes: &[u8]) -> Result<Vec<u8>, String> {
    if bytes.is_empty() {
        return Err("语音响应为空".into());
    }
    if looks_like_audio(bytes) {
        return Ok(bytes.to_vec());
    }
    let text = String::from_utf8_lossy(bytes);
    let mut payloads = Vec::new();
    let trimmed = text.trim();
    if trimmed.starts_with('{') {
        payloads.push(trimmed.to_string());
    } else {
        for line in text.lines() {
            let line = line.trim();
            if let Some(payload) = line.strip_prefix("data:") {
                let payload = payload.trim();
                if payload != "[DONE]" && payload.starts_with('{') {
                    payloads.push(payload.to_string());
                }
            }
        }
    }
    for payload in payloads.iter().rev() {
        let Ok(value) = serde_json::from_str::<Value>(payload) else {
            continue;
        };
        if let Some(error) = stream_error_message(&value) {
            return Err(error);
        }
        let encodings = ["data", "audio", "b64_json", "audio_base64"]
            .iter()
            .filter_map(|key| value.get(*key).and_then(Value::as_str))
            .chain(value.pointer("/audio/data").and_then(Value::as_str));
        let nested = value
            .get("data")
            .and_then(Value::as_array)
            .and_then(|rows| rows.first())
            .and_then(|row| row.get("b64_json").or_else(|| row.get("audio")))
            .and_then(Value::as_str);
        let mut encodings = encodings.collect::<Vec<_>>();
        if let Some(nested) = nested {
            encodings.push(nested);
        }
        for encoded in encodings {
            let encoded = encoded
                .split_once(',')
                .map(|(_, data)| data)
                .unwrap_or(encoded);
            if let Ok(audio) = base64::engine::general_purpose::STANDARD.decode(encoded) {
                if looks_like_audio(&audio) {
                    return Ok(audio);
                }
            }
        }
    }
    Err("语音响应里没有可播放的音频".into())
}

fn looks_like_audio(bytes: &[u8]) -> bool {
    bytes.starts_with(b"RIFF")
        || bytes.starts_with(b"ID3")
        || (bytes.len() >= 8 && &bytes[4..8] == b"ftyp")
        || (bytes.len() >= 2 && bytes[0] == 0xff && (bytes[1] & 0xe0) == 0xe0)
        || bytes.starts_with(b"OggS")
        || bytes.starts_with(b"fLaC")
}

#[derive(Debug, Clone)]
struct SseEvent {
    data: String,
}

#[derive(Default)]
struct SseDecoder {
    buffer: Vec<u8>,
    data: Vec<String>,
    raw: Vec<u8>,
}

impl SseDecoder {
    fn feed(&mut self, chunk: &[u8]) -> Vec<SseEvent> {
        self.raw.extend_from_slice(chunk);
        self.buffer.extend_from_slice(chunk);
        self.drain_lines()
    }

    fn finish(&mut self) -> Vec<SseEvent> {
        let mut out = Vec::new();
        if !self.buffer.is_empty() {
            let line = String::from_utf8_lossy(&std::mem::take(&mut self.buffer)).to_string();
            if let Some(event) = self.process_line(line.trim_end_matches('\r')) {
                out.push(event);
            }
        }
        if let Some(event) = self.flush_event() {
            out.push(event);
        }
        out
    }

    fn raw_bytes(&self) -> &[u8] {
        &self.raw
    }

    fn drain_lines(&mut self) -> Vec<SseEvent> {
        let mut out = Vec::new();
        while let Some(position) = self.buffer.iter().position(|byte| *byte == b'\n') {
            let mut line = self.buffer.drain(..=position).collect::<Vec<_>>();
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            let line = String::from_utf8_lossy(&line).to_string();
            if let Some(event) = self.process_line(&line) {
                out.push(event);
            }
        }
        out
    }

    fn process_line(&mut self, line: &str) -> Option<SseEvent> {
        if line.is_empty() {
            return self.flush_event();
        }
        if line.starts_with(':') {
            return None;
        }
        if let Some(rest) = line.strip_prefix("data:") {
            self.data
                .push(rest.strip_prefix(' ').unwrap_or(rest).to_string());
        }
        None
    }

    fn flush_event(&mut self) -> Option<SseEvent> {
        if self.data.is_empty() {
            return None;
        }
        Some(SseEvent {
            data: std::mem::take(&mut self.data).join("\n"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::State;
    use axum::http::HeaderMap as AxumHeaderMap;
    use axum::response::IntoResponse;
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use std::sync::Arc;

    fn temp_paths() -> Paths {
        let root = std::env::temp_dir().join(format!("mina-providers-{}", uuid::Uuid::new_v4()));
        Paths {
            home: root.clone(),
            support: root.join("support"),
            logs: root.join("logs"),
        }
    }

    fn draft(name: &str, base_url: &str) -> ProviderDraft {
        ProviderDraft {
            name: name.into(),
            template: "custom".into(),
            protocol: "openai".into(),
            base_url: base_url.into(),
            api_key: Some("sk-secret-1234567890".into()),
            enabled: true,
            models: vec![
                ProviderModel {
                    id: "gpt-4o-mini".into(),
                    name: "GPT-4o mini".into(),
                    capabilities: vec!["chat".into(), "vision".into(), "tool-use".into()],
                    context_window: Some(128_000),
                    max_output_tokens: Some(16_384),
                    manual: false,
                },
                ProviderModel {
                    id: "tts-1".into(),
                    name: "TTS 1".into(),
                    capabilities: vec!["speech".into()],
                    context_window: None,
                    max_output_tokens: None,
                    manual: false,
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn save_redacts_key_preserves_on_blank_and_clears_when_requested() {
        let paths = temp_paths();
        let store = ProviderStore::load(&paths);
        let views = store
            .save(draft("本地网关", "https://example.com/v1/"))
            .unwrap();
        assert_eq!(views.len(), 1);
        assert_eq!(views[0].base_url, "https://example.com/v1");
        assert!(views[0].has_api_key);
        assert_eq!(views[0].api_key_hint.as_deref(), Some("••••7890"));
        assert!(!serde_json::to_string(&views)
            .unwrap()
            .contains("sk-secret-1234567890"));
        let id = views[0].id.clone();

        let mut update = draft("改名", "https://example.com/v1");
        update.id = Some(id.clone());
        update.api_key = Some("   ".into());
        store.save(update).unwrap();
        let saved: ProviderDisk =
            serde_json::from_str(&std::fs::read_to_string(providers_path(&paths)).unwrap())
                .unwrap();
        assert_eq!(
            saved.providers[0].api_key.as_deref(),
            Some("sk-secret-1234567890")
        );

        let mut clear = draft("改名", "https://example.com/v1");
        clear.id = Some(id);
        clear.clear_api_key = Some(true);
        let views = store.save(clear).unwrap();
        assert!(!views[0].has_api_key);
        assert!(views[0].api_key_hint.is_none());
        let _ = std::fs::remove_dir_all(paths.home);
    }

    #[test]
    fn persisted_file_is_private_and_reloads_defaults() {
        let paths = temp_paths();
        let store = ProviderStore::load(&paths);
        let views = store.save(draft("Test", "https://example.com/v1")).unwrap();
        let defaults = store.defaults();
        assert_eq!(defaults.chat.as_ref().unwrap().provider_id, views[0].id);
        assert_eq!(defaults.chat.as_ref().unwrap().model_id, "gpt-4o-mini");
        assert_eq!(defaults.speech.as_ref().unwrap().model_id, "tts-1");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(providers_path(&paths))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
        let reloaded = ProviderStore::load(&paths);
        assert_eq!(reloaded.list().len(), 1);
        assert_eq!(reloaded.defaults().chat.unwrap().model_id, "gpt-4o-mini");
        let _ = std::fs::remove_dir_all(paths.home);
    }

    #[test]
    fn corrupt_file_is_quarantined_without_overwrite() {
        let paths = temp_paths();
        std::fs::create_dir_all(&paths.support).unwrap();
        let path = providers_path(&paths);
        let broken = r#"{"providers":[{"id":"a","apiKey":"sk-"#;
        std::fs::write(&path, broken).unwrap();
        let store = ProviderStore::load(&paths);
        assert!(store.list().is_empty());
        assert!(!path.exists());
        assert_eq!(
            std::fs::read_to_string(path.with_extension("corrupt")).unwrap(),
            broken
        );
        let _ = std::fs::remove_dir_all(paths.home);
    }

    #[test]
    fn delete_cleans_defaults_and_active_model_accepts_provider_prefix() {
        let paths = temp_paths();
        let store = ProviderStore::load(&paths);
        let first = store.save(draft("A", "https://a.example/v1")).unwrap()[0]
            .id
            .clone();
        let mut second_draft = draft("B", "https://b.example/v1");
        second_draft.models = vec![ProviderModel {
            id: "b-model".into(),
            name: "B model".into(),
            capabilities: vec!["chat".into()],
            context_window: None,
            max_output_tokens: None,
            manual: false,
        }];
        let second = store.save(second_draft).unwrap()[1].id.clone();
        let target = store
            .set_active_model(&format!("provider:{second}"), Some("b-model"))
            .unwrap();
        assert_eq!(target.provider_id, second);
        assert_eq!(store.defaults().chat.unwrap().provider_id, second);
        let views = store.delete(&second).unwrap();
        assert_eq!(views.len(), 1);
        assert_eq!(views[0].id, first);
        assert!(store.defaults().chat.is_none());
        assert_eq!(store.defaults().speech.unwrap().model_id, "tts-1");
        assert!(store.list()[0].active);
        store.deactivate_all().unwrap();
        assert!(!store.list()[0].active);
        store.deactivate_all().unwrap();
        let reloaded = ProviderStore::load(&paths);
        assert!(!reloaded.list()[0].active);
        let _ = std::fs::remove_dir_all(paths.home);
    }

    #[test]
    fn refresh_merges_existing_capabilities_and_infers_new_models() {
        let existing = vec![ProviderModel {
            id: "gpt-4o-mini".into(),
            name: "My custom name".into(),
            capabilities: vec!["chat".into(), "vision".into()],
            context_window: Some(99),
            max_output_tokens: None,
            manual: false,
        }];
        let discovered = parse_models_response(&json!({
            "data": [
                {"id": "gpt-4o-mini", "context_window": 128000},
                {"id": "claude-3-7-sonnet", "display_name": "Claude"},
                {"id": "dall-e-3"},
                {"id": "whisper-1"},
                {"id": "sora-2"}
            ]
        }));
        let merged = merge_discovered_models(&existing, discovered);
        assert_eq!(merged[0].name, "My custom name");
        assert_eq!(merged[0].capabilities, vec!["chat", "vision"]);
        assert_eq!(merged[0].context_window, Some(99));
        let claude = merged
            .iter()
            .find(|item| item.id == "claude-3-7-sonnet")
            .unwrap();
        assert!(claude.has_capability("reasoning"));
        let image = merged.iter().find(|item| item.id == "dall-e-3").unwrap();
        assert_eq!(image.capabilities, vec!["image"]);
        assert!(!image.has_capability("chat"));
        let audio = merged.iter().find(|item| item.id == "whisper-1").unwrap();
        assert!(audio.has_capability("audio"));
        let video = merged.iter().find(|item| item.id == "sora-2").unwrap();
        assert_eq!(video.capabilities, vec!["video"]);
    }

    #[test]
    fn refresh_drops_stale_discovered_models_but_keeps_manual_ones() {
        let existing = vec![
            ProviderModel {
                id: "stale-discovered".into(),
                name: "Stale".into(),
                capabilities: vec!["chat".into()],
                context_window: None,
                max_output_tokens: None,
                manual: false,
            },
            ProviderModel {
                id: "manual-model".into(),
                name: "Manual".into(),
                capabilities: vec!["chat".into()],
                context_window: None,
                max_output_tokens: None,
                manual: true,
            },
            ProviderModel {
                id: "shared".into(),
                name: "Old name".into(),
                capabilities: vec!["chat".into()],
                context_window: None,
                max_output_tokens: None,
                manual: false,
            },
        ];
        let discovered = parse_models_response(&json!({
            "data": [
                {"id": "shared", "display_name": "Remote name"},
                {"id": "fresh"}
            ]
        }));
        let merged = merge_discovered_models(&existing, discovered);
        let ids: Vec<&str> = merged.iter().map(|model| model.id.as_str()).collect();
        // Remote is authoritative: a discovered model it no longer returns is pruned.
        assert!(!ids.contains(&"stale-discovered"));
        // A manually added model survives even though the remote omits it.
        assert!(ids.contains(&"manual-model"));
        assert!(ids.contains(&"fresh"));
        assert!(ids.contains(&"shared"));
        assert_eq!(merged.len(), 3);
    }

    #[test]
    fn save_reselects_chat_default_when_default_model_is_removed() {
        let paths = temp_paths();
        let store = ProviderStore::load(&paths);
        let mut first = draft("A", "https://a.example/v1");
        first.models = vec![
            ProviderModel {
                id: "chat-1".into(),
                name: "Chat 1".into(),
                capabilities: vec!["chat".into()],
                context_window: None,
                max_output_tokens: None,
                manual: false,
            },
            ProviderModel {
                id: "chat-2".into(),
                name: "Chat 2".into(),
                capabilities: vec!["chat".into()],
                context_window: None,
                max_output_tokens: None,
                manual: false,
            },
        ];
        let id = store.save(first).unwrap()[0].id.clone();
        store
            .set_default("chat", Some(&id), Some("chat-1"))
            .unwrap();
        assert_eq!(store.defaults().chat.unwrap().model_id, "chat-1");

        let mut second = draft("A", "https://a.example/v1");
        second.id = Some(id.clone());
        second.models = vec![ProviderModel {
            id: "chat-2".into(),
            name: "Chat 2".into(),
            capabilities: vec!["chat".into()],
            context_window: None,
            max_output_tokens: None,
            manual: false,
        }];
        store.save(second).unwrap();

        // The default must be re-selected to a remaining model, not left empty.
        assert_eq!(store.defaults().chat.unwrap().model_id, "chat-2");
        let _ = std::fs::remove_dir_all(paths.home);
    }

    #[test]
    fn endpoint_building_handles_openai_and_anthropic_bases() {
        assert_eq!(
            endpoint_for("openai", "https://api.example.com/v1/", EndpointKind::Chat).unwrap(),
            "https://api.example.com/v1/chat/completions"
        );
        assert_eq!(
            endpoint_for(
                "openai",
                "https://api.example.com/v1/chat/completions",
                EndpointKind::Models
            )
            .unwrap(),
            "https://api.example.com/v1/models"
        );
        assert_eq!(
            endpoint_for("anthropic", "https://api.anthropic.com", EndpointKind::Chat).unwrap(),
            "https://api.anthropic.com/v1/messages"
        );
        assert_eq!(
            endpoint_for(
                "anthropic",
                "https://api.anthropic.com/v1/",
                EndpointKind::Models
            )
            .unwrap(),
            "https://api.anthropic.com/v1/models"
        );
    }

    #[test]
    fn chat_request_only_sends_extra_sampling_when_enabled() {
        let paths = temp_paths();
        let store = ProviderStore::load(&paths);
        let views = store.save(draft("Test", "https://example.com/v1")).unwrap();
        let mut resolved = store.resolve_chat(&views[0].id, "gpt-4o-mini").unwrap();
        let settings = Settings::default();
        let messages = vec![json!({"role":"user","content":"你好"})];
        let body = chat_request(&resolved, &settings, "gpt-4o-mini", &messages, &[], true).unwrap();
        assert!(body.get("top_k").is_none());
        assert_eq!(body["temperature"], 1.0);

        let mut update = draft("Test", "https://example.com/v1");
        update.id = Some(views[0].id.clone());
        update.send_extra_sampling = true;
        store.save(update).unwrap();
        resolved = store.resolve_chat(&views[0].id, "gpt-4o-mini").unwrap();
        let body = chat_request(&resolved, &settings, "gpt-4o-mini", &messages, &[], true).unwrap();
        assert_eq!(body["top_k"], 20);
        assert_eq!(body["repetition_penalty"], 1.0);
        let _ = std::fs::remove_dir_all(paths.home);
    }

    #[test]
    fn anthropic_body_converts_tools_images_and_reasoning() {
        let mut resolved = resolve_test_model("anthropic", "claude-sonnet-4", "reasoning");
        let settings = Settings::default();
        let body = chat_request(
            &resolved,
            &settings,
            "claude-sonnet-4",
            &[
                json!({"role":"system","content":"你是米娜娘"}),
                json!({"role":"user","content":[
                    {"type":"text","text":"看看图"},
                    {"type":"image_url","image_url":{"url":"data:image/png;base64,AAAA"}}
                ]}),
                json!({"role":"assistant","content":"","tool_calls":[
                    {"id":"call_1","type":"function","function":{"name":"lookup","arguments":"{\"q\":\"x\"}"}}
                ]}),
                json!({"role":"tool","tool_call_id":"call_1","content":"结果"})
            ],
            &[json!({"type":"function","function":{
                "name":"lookup","description":"查询","parameters":{"type":"object"}
            }})],
            true,
        )
        .unwrap();
        assert_eq!(body["system"], "你是米娜娘");
        assert_eq!(body["messages"][0]["content"][1]["type"], "image");
        assert_eq!(body["messages"][1]["content"][0]["type"], "tool_use");
        assert_eq!(body["messages"][2]["content"][0]["type"], "tool_result");
        assert_eq!(body["tools"][0]["name"], "lookup");
        assert_eq!(body["thinking"]["type"], "enabled");
        assert_eq!(body["temperature"], 1.0);
        resolved.protocol = "anthropic".into();
    }

    #[test]
    fn openai_stream_parser_handles_reasoning_tools_usage_and_done() {
        let resolved = resolve_test_model("openai", "gpt-4o", "reasoning");
        let mut accumulator = StreamAccumulator::new();
        let mut deltas = Vec::new();
        let cancel = CancellationToken::new();
        let chunks = vec![
            SseEvent {
                data:
                    json!({"choices":[{"delta":{"reasoning_content":"先想"},"finish_reason":null}]})
                        .to_string(),
            },
            SseEvent {
                data: json!({"choices":[{"delta":{"content":"你好"},"finish_reason":null}]})
                    .to_string(),
            },
            SseEvent {
                data: json!({"choices":[{"delta":{"tool_calls":[
                    {"index":0,"id":"call_a","function":{"name":"lookup","arguments":"{\"q\":"}}
                ]},"finish_reason":null}]})
                .to_string(),
            },
            SseEvent {
                data: json!({"choices":[{"delta":{"tool_calls":[
                    {"index":0,"function":{"arguments":"\"x\"}"}}
                ]},"finish_reason":"tool_calls"}]})
                .to_string(),
            },
            SseEvent {
                data: json!({"choices":[],"usage":{
                    "prompt_tokens":10,"completion_tokens":5,
                    "prompt_tokens_details":{"cached_tokens":2},
                    "completion_tokens_details":{"reasoning_tokens":1}
                }})
                .to_string(),
            },
        ];
        for event in chunks {
            let done = handle_sse_event(
                &resolved,
                &event,
                &mut accumulator,
                &mut |delta| deltas.push(delta.clone()),
                &cancel,
            )
            .unwrap();
            assert!(!done);
        }
        let done = handle_sse_event(
            &resolved,
            &SseEvent {
                data: "[DONE]".into(),
            },
            &mut accumulator,
            &mut |_| {},
            &cancel,
        )
        .unwrap();
        assert!(done);
        let completion = accumulator.finish();
        assert_eq!(completion.content, "你好");
        assert_eq!(completion.reasoning, "先想");
        assert_eq!(completion.tool_calls[0].id, "call_a");
        assert_eq!(completion.tool_calls[0].name, "lookup");
        assert_eq!(completion.tool_calls[0].arguments, "{\"q\":\"x\"}");
        assert_eq!(completion.usage.prompt_tokens, 10);
        assert_eq!(completion.usage.completion_tokens, 5);
        assert_eq!(completion.usage.cached_tokens, 2);
        assert_eq!(completion.finish_reason.as_deref(), Some("tool_calls"));
        assert!(deltas.iter().any(|item| item.reasoning == "先想"));
    }

    #[test]
    fn anthropic_stream_parser_handles_thinking_tools_and_usage() {
        let resolved = resolve_test_model("anthropic", "claude-sonnet-4", "reasoning");
        let mut accumulator = StreamAccumulator::new();
        let mut deltas = Vec::new();
        let cancel = CancellationToken::new();
        let payloads = [
            json!({"type":"message_start","message":{"usage":{"input_tokens":12,"cache_read_input_tokens":4}}}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"斟酌"}}),
            json!({"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}),
            json!({"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"你好"}}),
            json!({"type":"content_block_start","index":2,"content_block":{
                "type":"tool_use","id":"toolu_1","name":"lookup","input":{}
            }}),
            json!({"type":"content_block_delta","index":2,"delta":{
                "type":"input_json_delta","partial_json":"{\"q\":\"x\"}"
            }}),
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":9}}),
            json!({"type":"message_stop"}),
        ];
        let mut finished = false;
        for value in payloads {
            let event = SseEvent {
                data: value.to_string(),
            };
            let done = handle_sse_event(
                &resolved,
                &event,
                &mut accumulator,
                &mut |delta| deltas.push(delta.clone()),
                &cancel,
            )
            .unwrap();
            if done {
                finished = true;
            }
        }
        assert!(finished);
        let completion = accumulator.finish();
        assert_eq!(completion.content, "你好");
        assert_eq!(completion.reasoning, "斟酌");
        assert_eq!(completion.tool_calls[0].id, "toolu_1");
        assert_eq!(completion.tool_calls[0].arguments, "{\"q\":\"x\"}");
        assert_eq!(completion.usage.prompt_tokens, 12);
        assert_eq!(completion.usage.completion_tokens, 9);
        assert_eq!(completion.usage.cached_tokens, 4);
        assert_eq!(completion.finish_reason.as_deref(), Some("tool_use"));
        assert!(deltas.iter().any(|item| item.reasoning == "斟酌"));
    }

    #[test]
    fn sse_decoder_survives_split_utf8_and_multiline_data() {
        let mut decoder = SseDecoder::default();
        let bytes = "data: {\"text\":\"你好\"}\r\n\r\n".as_bytes();
        let split = bytes.len() - 9;
        assert!(decoder.feed(&bytes[..split]).is_empty());
        let events = decoder.feed(&bytes[split..]);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].data, "{\"text\":\"你好\"}");
    }

    #[test]
    fn media_resolution_prefers_defaults_and_reports_models() {
        let paths = temp_paths();
        let store = ProviderStore::load(&paths);
        store
            .save(draft("Media", "https://example.com/v1"))
            .unwrap();
        assert_eq!(store.media_models("speech").len(), 1);
        let speech = store.resolve_media("speech", None).unwrap();
        assert_eq!(speech.model.id, "tts-1");
        let chat = store.resolve_chat("", "").unwrap();
        assert_eq!(chat.model.id, "gpt-4o-mini");
        let _ = std::fs::remove_dir_all(paths.home);
    }

    #[tokio::test]
    async fn provider_http_uses_protocol_headers_and_refreshes_models() {
        #[derive(Clone)]
        struct MockState {
            openai_auth: Arc<Mutex<Option<String>>>,
            anthropic_key: Arc<Mutex<Option<String>>>,
            anthropic_version: Arc<Mutex<Option<String>>>,
        }

        async fn models(
            State(state): State<MockState>,
            headers: AxumHeaderMap,
        ) -> impl IntoResponse {
            *state.openai_auth.lock() = headers
                .get(AUTHORIZATION)
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
            *state.anthropic_key.lock() = headers
                .get("x-api-key")
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
            *state.anthropic_version.lock() = headers
                .get("anthropic-version")
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
            Json(json!({"data":[
                {"id":"gpt-4o-mini"},
                {"id":"claude-sonnet-4","display_name":"Claude Sonnet 4"},
                {"id":"flux-1"},
                {"id":"tts-1"},
                {"id":"sora-2"}
            ]}))
        }

        let mock_state = MockState {
            openai_auth: Arc::new(Mutex::new(None)),
            anthropic_key: Arc::new(Mutex::new(None)),
            anthropic_version: Arc::new(Mutex::new(None)),
        };
        let app = Router::new()
            .route("/v1/models", get(models))
            .with_state(mock_state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let paths = temp_paths();
        let store = ProviderStore::load(&paths);
        let id = store
            .save(draft("Mock", &format!("http://{address}/v1")))
            .unwrap()[0]
            .id
            .clone();
        let client = reqwest::Client::new();
        let result = store.test_provider(&client, &id).await;
        assert!(result.ok);
        assert_eq!(result.status, 200);
        assert_eq!(result.model_count, 5);
        assert_eq!(
            mock_state.openai_auth.lock().as_deref(),
            Some("Bearer sk-secret-1234567890")
        );

        let views = store.refresh_provider_models(&client, &id).await.unwrap();
        let mock_models = &views[0].models;
        assert!(mock_models
            .iter()
            .any(|model| model.id == "flux-1" && model.has_capability("image")));
        assert!(mock_models
            .iter()
            .any(|model| model.id == "tts-1" && model.has_capability("speech")));
        let existing = mock_models
            .iter()
            .find(|model| model.id == "gpt-4o-mini")
            .unwrap();
        assert!(existing.has_capability("vision"));
        let defaults = store.defaults();
        assert_eq!(defaults.chat.unwrap().model_id, "gpt-4o-mini");
        assert_eq!(defaults.speech.unwrap().model_id, "tts-1");
        assert_eq!(defaults.image.unwrap().model_id, "flux-1");
        assert_eq!(defaults.video.unwrap().model_id, "sora-2");

        let mut anthropic = draft("Anthropic", &format!("http://{address}"));
        anthropic.protocol = "anthropic".into();
        anthropic.models = vec![ProviderModel {
            id: "claude-sonnet-4".into(),
            name: "Claude".into(),
            capabilities: vec!["chat".into(), "reasoning".into()],
            context_window: None,
            max_output_tokens: None,
            manual: false,
        }];
        let anthropic_id = store.save(anthropic).unwrap().last().unwrap().id.clone();
        let result = store.test_provider(&client, &anthropic_id).await;
        assert!(result.ok);
        assert_eq!(
            mock_state.anthropic_key.lock().as_deref(),
            Some("sk-secret-1234567890")
        );
        assert_eq!(
            mock_state.anthropic_version.lock().as_deref(),
            Some(ANTHROPIC_VERSION)
        );

        server.abort();
        let _ = std::fs::remove_dir_all(paths.home);
    }

    #[tokio::test]
    async fn stream_chat_supports_cancellation_and_error_chain() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = Router::new().route(
            "/v1/chat/completions",
            post(|| async {
                (
                    StatusCode::UNAUTHORIZED,
                    Json(json!({"error":{"message":"invalid key sk-secret-1234567890"}})),
                )
            }),
        );
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let mut resolved = resolve_test_model("openai", "gpt-4o", "chat");
        resolved.base_url = format!("http://{address}/v1");
        resolved.api_key = Some("sk-secret-1234567890".into());
        let body = json!({"model":"gpt-4o","messages":[],"stream":true});
        let cancel = CancellationToken::new();
        let error = stream_chat(&reqwest::Client::new(), &resolved, &body, &cancel, |_| {})
            .await
            .unwrap_err();
        assert!(error.contains("401"));
        assert!(!error.contains("sk-secret-1234567890"));
        assert!(error.contains("[redacted]"));

        cancel.cancel();
        let result = stream_chat(&reqwest::Client::new(), &resolved, &body, &cancel, |_| {})
            .await
            .unwrap();
        assert!(result.interrupted);
        server.abort();
    }

    async fn mock_sse_response() -> impl IntoResponse {
        (
            [("content-type", "text/event-stream")],
            concat!(
                "event: message\n",
                "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"想想\"},\"finish_reason\":null}]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"米娜\"},\"finish_reason\":null}]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_9\",\"function\":{\"name\":\"lookup\",\"arguments\":\"{\\\"q\\\":\"}}]},\"finish_reason\":null}]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"mina\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}],\"usage\":{\"prompt_tokens\":7,\"completion_tokens\":3}}\n\n",
                "data: [DONE]\n\n"
            ),
        )
    }

    async fn mock_anthropic_message() -> impl IntoResponse {
        Json(json!({
            "content": [{"type": "text", "text": "米娜短标题"}],
            "stop_reason": "end_turn",
            "usage": {"input_tokens": 9, "output_tokens": 4}
        }))
    }

    #[tokio::test]
    async fn transport_streams_openai_sse_and_reads_anthropic_title() {
        let app = Router::new()
            .route("/v1/chat/completions", post(mock_sse_response))
            .route("/v1/messages", post(mock_anthropic_message));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let client = reqwest::Client::new();

        let mut openai = resolve_test_model("openai", "gpt-4o", "tool-use");
        openai.base_url = format!("http://{address}/v1");
        openai.api_key = None;
        let cancel = CancellationToken::new();
        let body =
            json!({"model":"gpt-4o","messages":[{"role":"user","content":"你好"}],"stream":true});
        let mut deltas = Vec::new();
        let completion = stream_chat(&client, &openai, &body, &cancel, |delta| {
            deltas.push(delta.clone());
        })
        .await
        .unwrap();
        assert_eq!(completion.content, "米娜");
        assert_eq!(completion.reasoning, "想想");
        assert_eq!(completion.tool_calls[0].id, "call_9");
        assert_eq!(completion.tool_calls[0].arguments, "{\"q\":\"mina\"}");
        assert_eq!(completion.usage.prompt_tokens, 7);
        assert_eq!(completion.finish_reason.as_deref(), Some("tool_calls"));
        assert!(deltas.iter().any(|delta| delta.content == "米娜"));

        let mut anthropic = resolve_test_model("anthropic", "claude-sonnet-4", "reasoning");
        anthropic.base_url = format!("http://{address}");
        anthropic.api_key = None;
        let title = complete_title(&client, &anthropic, "请生成标题", "用户消息：你好", &cancel)
            .await
            .unwrap();
        assert_eq!(title, "米娜短标题");
        server.abort();
    }

    #[tokio::test]
    async fn default_roles_and_media_helpers_cover_video_speech_and_images() {
        let paths = temp_paths();
        let store = ProviderStore::load(&paths);
        let mut source = draft("Media", "https://example.com/v1");
        source.models.push(ProviderModel {
            id: "video-1".into(),
            name: "Video".into(),
            capabilities: vec!["video".into()],
            context_window: None,
            max_output_tokens: None,
            manual: false,
        });
        source.models.push(ProviderModel {
            id: "alloy-tts".into(),
            name: "Second voice".into(),
            capabilities: vec!["speech".into()],
            context_window: None,
            max_output_tokens: None,
            manual: false,
        });
        let id = store.save(source).unwrap()[0].id.clone();
        let voice = store.resolve_media("speech", Some("alloy-tts")).unwrap();
        assert_eq!(voice.model.id, "alloy-tts");
        let video = store.resolve_media("video", None).unwrap();
        assert_eq!(video.model.id, "video-1");

        let defaults = store
            .set_default("speech", Some(&id), Some("alloy-tts"))
            .unwrap();
        assert_eq!(defaults.speech.unwrap().model_id, "alloy-tts");
        let cleared = store.set_default("speech", None, None).unwrap();
        assert!(cleared.speech.is_none());

        let image_body = image_request_body(
            "flux-1",
            "一只紫发猫娘",
            "1024x1024",
            2,
            Some(&json!({"quality": "high"})),
        );
        assert_eq!(image_body["n"], 2);
        assert_eq!(image_body["quality"], "high");
        assert_eq!(image_body["response_format"], "b64_json");
        let speech_body = speech_request_body("tts-1", "你好", Some("nova"), Some("轻快"));
        assert_eq!(speech_body["voice"], "nova");
        assert_eq!(speech_body["instructions"], "轻快");
        assert_eq!(speech_body["response_format"], "wav");
        let video_body = video_request_body("video-1", "星夜漫步", 768, 512, 49, 20);
        assert_eq!(video_body["stream"], true);
        assert_eq!(video_body["num_frames"], 49);

        let wav = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        assert_eq!(decode_speech_audio(&wav).unwrap(), wav);
        let encoded = base64::engine::general_purpose::STANDARD.encode(&wav);
        let json_response = format!("{{\"data\":[{{\"b64_json\":\"{encoded}\"}}]}}");
        assert_eq!(decode_speech_audio(json_response.as_bytes()).unwrap(), wav);
        let _ = std::fs::remove_dir_all(paths.home);
    }

    #[test]
    fn presets_cover_local_mimi_and_cloud_providers() {
        let presets = provider_presets();
        let local = presets
            .iter()
            .find(|preset| preset.id == "mimi-local")
            .expect("local mimi preset");
        assert_eq!(local.protocol, "openai");
        assert_eq!(local.base_url, "http://127.0.0.1:9000/v1");
        assert!(!local.requires_api_key);
        assert!(presets.iter().any(|preset| preset.id == "openai"));
        assert!(presets.iter().any(|preset| preset.id == "anthropic"));
        assert!(presets.iter().any(|preset| preset.id == "deepseek"));
        assert!(presets.iter().any(|preset| preset.id == "openrouter"));
        assert!(presets.iter().any(|preset| preset.id == "gemini"));
    }

    #[test]
    fn inkling_chat_models_are_not_misclassified_as_kling_video() {
        let capabilities = infer_model_capabilities("unsloth/Inkling-2-Mini-GGUF:UD-Q4_K_M");
        assert!(capabilities.iter().any(|cap| cap == "chat"));
        assert!(capabilities.iter().all(|cap| cap != "video"));
        let video = infer_model_capabilities("klingai/kling-v2-pro");
        assert!(video.iter().any(|cap| cap == "video"));
    }

    #[test]
    fn local_mimi_loaded_model_is_discovered_first() {
        let models = parse_models_response(&json!({
            "data": [
                {"id": "unloaded/model", "mimi": {"loaded": false}},
                {"id": "loaded/model", "mimi": {"loaded": true, "engine": "splash"}}
            ]
        }));
        assert_eq!(models[0].id, "loaded/model");
        assert_eq!(models[1].id, "unloaded/model");
    }

    fn resolve_test_model(protocol: &str, model_id: &str, extra_capability: &str) -> ResolvedModel {
        ResolvedModel {
            provider_id: "test".into(),
            provider_name: "Test".into(),
            template: "custom".into(),
            protocol: protocol.into(),
            base_url: "https://example.com/v1".into(),
            api_key: Some("test-key".into()),
            extra_headers: BTreeMap::new(),
            send_extra_sampling: false,
            last_model: Some(model_id.into()),
            model: ProviderModel {
                id: model_id.into(),
                name: model_id.into(),
                capabilities: vec!["chat".into(), extra_capability.into()],
                context_window: None,
                max_output_tokens: None,
                manual: false,
            },
        }
    }
}
