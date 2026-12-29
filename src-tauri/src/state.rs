// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

use std::sync::Arc;

use parking_lot::RwLock;
use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::chat::{ChatSnapshot, ChatStore};
use crate::downloads::DownloadManager;
use crate::engine::descriptor;
use crate::engine::runtime::{EngineRuntimeView, RuntimeManager};
use crate::engine::store::{EngineConfig, EngineConfigStore, InstalledPacks, PackView};
use crate::gateway::GatewayView;
use crate::logs::{now_seconds, LogLine, LogStore};
use crate::metrics::{Meter, MetricsSnapshot};
use crate::models::{Hardware, ModelRow, Recommendation};
use crate::paths::Paths;
use crate::settings::{Settings, SettingsStore};
use crate::workspaces::{Workspace, WorkspaceStore};

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineView {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub accent: String,
    pub adapter: String,
    pub default_port: u16,
    pub min_macos: String,
    pub switch_mode: String,
    pub capabilities: Vec<String>,
    pub license: Option<String>,
    pub upstream_repository: Option<String>,
    pub installed: Option<PackView>,
    pub installed_versions: Vec<PackView>,
    pub enabled: bool,
    pub auto_start: bool,
    pub last_model: Option<String>,
    /// Last model made resident by this engine's background helper slot.
    pub image_model: Option<String>,
    pub configured_port: Option<u16>,
    pub tuning: crate::engine::manifest::Tuning,
    /// Model id → draft directory (empty string = explicitly off).
    pub draft_assignments: Option<std::collections::BTreeMap<String, String>>,
    pub active: bool,
    pub runtime: EngineRuntimeView,
    pub models: Vec<ModelRow>,
    pub provider: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSnapshot {
    pub version: String,
    pub support_dir: String,
    pub logs_dir: String,
    pub hardware: Hardware,
    pub settings: Settings,
    pub engines: Vec<EngineView>,
    pub provider_engines: Vec<EngineView>,
    pub providers: Vec<crate::providers::ProviderView>,
    pub provider_defaults: crate::providers::ProviderDefaults,
    pub active_engine: Option<String>,
    pub default_engine: Option<String>,
    pub chat: ChatSnapshot,
    pub workspaces: Vec<Workspace>,
    pub personas: Vec<crate::personas::Persona>,
    pub voices: Vec<crate::voices::VoicePreset>,
    pub downloads: Vec<crate::downloads::DownloadTask>,
    pub gateway: GatewayView,
    pub metrics: MetricsSnapshot,
    pub logs: Vec<LogLine>,
    pub issues: Vec<String>,
    pub started_at: f64,
}

pub struct AppState {
    pub app: AppHandle,
    pub paths: Paths,
    pub settings: RwLock<SettingsStore>,
    pub config: RwLock<EngineConfigStore>,
    pub packs: RwLock<InstalledPacks>,
    pub runtime: Arc<RuntimeManager>,
    pub logs: RwLock<LogStore>,
    pub meter: Arc<Meter>,
    pub chat: ChatStore,
    /// 成人内容（18+）标记表：生成产物路径 → 打标时间，见 `adult.rs`。
    pub adult: crate::adult::AdultFlagStore,
    /// Native voice-message playback. HTML audio needs a user gesture in
    /// WKWebView, so auto-playing a finished reply is owned by the backend.
    pub tts_player: Arc<crate::audio::Player>,
    pub http: reqwest::Client,
    pub gateway: RwLock<GatewayView>,
    pub gateway_cancel: parking_lot::Mutex<Option<tokio_util::sync::CancellationToken>>,
    /// Process-level lock for omp install / check / update: one writer at a
    /// time against the omp binary, independent of which page is mounted.
    pub omp_op: tokio::sync::Mutex<()>,
    /// 每个会话一个常驻 `omp acp` 子进程，见 `acp.rs`。Arc 供受理路径把
    /// 会话引导挪出 send IPC 关键路径。
    pub acp: Arc<crate::acp::AcpManager>,
    pub downloads: Arc<DownloadManager>,
    pub packs_installer: Arc<crate::packs::PackInstaller>,
    pub providers: crate::providers::ProviderStore,
    pub personas: crate::personas::PersonaStore,
    pub voices: crate::voices::VoiceStore,
    pub workspaces: WorkspaceStore,
    pub upstream: crate::upstream::UpstreamChecker,
    /// The menu bar icon, kept for the whole run so the Settings toggle only has
    /// to change its visibility. `None` when the platform refused to build one.
    pub tray: parking_lot::Mutex<Option<tauri::tray::TrayIcon>>,
    pub started_at: f64,
}

impl AppState {
    pub fn new(app: AppHandle, paths: Paths) -> Arc<Self> {
        let settings = SettingsStore::load(&paths);
        let config = EngineConfigStore::load(&paths);
        // MINA is an agent client: local inference engines may run separately
        // (for example MIMI on 127.0.0.1:9000) and are reached through model
        // provider settings, never started or managed by this app.
        let packs = InstalledPacks::default();
        let logs = LogStore::new(&paths);
        let meter = Meter::new(&paths);
        let chat = ChatStore::load(&paths);
        let adult = crate::adult::AdultFlagStore::load(&paths);
        let downloads = Arc::new(DownloadManager::load(&paths));
        let providers = crate::providers::ProviderStore::load(&paths);
        let personas = crate::personas::PersonaStore::load(&paths);
        let voices = crate::voices::VoiceStore::load(&paths);
        let workspaces = WorkspaceStore::load(&paths);
        let upstream = crate::upstream::UpstreamChecker::new(&paths);
        let acp = crate::acp::AcpManager::new().with_support_dir(paths.support.clone());
        let http = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(15))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let state = Arc::new(Self {
            app,
            paths,
            settings: RwLock::new(settings),
            config: RwLock::new(config),
            packs: RwLock::new(packs),
            runtime: Arc::new(RuntimeManager::new()),
            logs: RwLock::new(logs),
            meter: meter.clone(),
            chat,
            adult,
            tts_player: crate::audio::Player::new(),
            http,
            gateway: RwLock::new(GatewayView {
                running: false,
                port: 0,
                base_url: String::new(),
                failure: None,
            }),
            gateway_cancel: parking_lot::Mutex::new(None),
            omp_op: tokio::sync::Mutex::new(()),
            acp: Arc::new(acp),
            downloads,
            packs_installer: Arc::new(crate::packs::PackInstaller::new()),
            providers,
            personas,
            voices,
            workspaces,
            upstream,
            tray: parking_lot::Mutex::new(None),
            started_at: now_seconds(),
        });
        meter.spawn_sampler(state.app.clone());
        state
    }

    pub fn emit(&self, event: &str, payload: impl Serialize + Clone) {
        let _ = self
            .app
            .emit_to(tauri::EventTarget::webview("main"), event, payload);
    }

    pub fn log_line(&self, source: &str, level: &str, text: &str) {
        let line = {
            let mut logs = self.logs.write();
            logs.push(source, level, text)
        };
        if let Some(line) = line {
            self.emit("log://line", &line);
        }
    }

    pub fn log_line_engine(&self, source: &str, text: &str) {
        let line = {
            let mut logs = self.logs.write();
            logs.push_engine_line(source, text)
        };
        if let Some(line) = line {
            self.emit("log://line", &line);
        }
    }

    pub fn log_tail(&self, source: &str, limit: usize) -> Vec<LogLine> {
        self.logs
            .read()
            .lines
            .iter()
            .filter(|line| line.source == source)
            .rev()
            .take(limit)
            .cloned()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect()
    }

    pub fn refresh_packs(&self) {
        let packs = InstalledPacks::scan(&self.paths);
        *self.packs.write() = packs;
        crate::sharing::synchronize(&self.paths);
    }

    pub fn engine_views(&self) -> Vec<EngineView> {
        let packs = self.packs.read();
        let config = self.config.read();
        let active = config.active_id();
        let views: Vec<EngineView> = descriptor::catalog()
            .into_iter()
            .map(|engine| {
                let installed = packs.latest(&engine.id);
                let versions: Vec<PackView> = packs
                    .by_engine
                    .get(&engine.id)
                    .map(|packs| packs.iter().map(|pack| pack.view()).collect())
                    .unwrap_or_default();
                let config_entry = config.config(&engine.id);
                let descriptor = installed
                    .map(|pack| pack.descriptor())
                    .unwrap_or_else(|| engine.clone());
                let models = crate::models::installed_models(
                    &self.paths,
                    &engine.id,
                    descriptor.model_layout,
                );
                EngineView {
                    id: engine.id.clone(),
                    name: engine.display_name.clone(),
                    summary: engine.summary.clone(),
                    accent: engine.accent.clone(),
                    adapter: format!("{:?}", engine.adapter).to_ascii_lowercase(),
                    default_port: engine.default_port,
                    min_macos: engine.min_macos.clone(),
                    switch_mode: match engine.switch_mode {
                        crate::engine::descriptor::SwitchMode::Hot => "hot".into(),
                        crate::engine::descriptor::SwitchMode::Restart => "restart".into(),
                    },
                    capabilities: engine.capabilities.clone(),
                    license: engine.license.clone(),
                    upstream_repository: engine.upstream_repository.clone(),
                    installed: installed.map(|pack| pack.view()),
                    installed_versions: versions,
                    enabled: config_entry.enabled,
                    auto_start: config_entry.auto_start,
                    last_model: config_entry.last_model.clone(),
                    image_model: config
                        .config(&crate::engine::runtime::auxiliary_slot(&engine.id))
                        .last_model,
                    configured_port: config_entry.port,
                    tuning: config.tuning(&engine.id),
                    draft_assignments: config_entry.draft_assignments.clone(),
                    active: active.as_deref() == Some(engine.id.as_str()),
                    // When only the background helper (image) instance runs,
                    // surface it on the engine card so the user can see the
                    // capability is resident and stop it from one place.
                    runtime: self.runtime.preferred_view(&engine.id),
                    models,
                    provider: false,
                }
            })
            .collect();
        views
    }

    /// Project configured model providers into the same view shape the chat
    /// and model picker use for local engines. They never enter `engines`, so
    /// the local engine and model management pages stay unchanged. Disabled
    /// providers are left out: the picker must not offer models that the
    /// backend would reject with 「提供商已禁用」.
    pub fn provider_engine_views(&self) -> Vec<EngineView> {
        self.providers
            .views()
            .into_iter()
            .filter(|provider| provider.enabled)
            .map(provider_engine_view)
            .collect()
    }

    /// Show or hide the menu bar icon. `"dock"` keeps only the Dock icon; the
    /// icon itself stays registered either way, so the toggle needs no restart.
    pub fn set_tray_visible(&self, visible: bool) -> Result<(), String> {
        let tray = self.tray.lock();
        let tray = tray.as_ref().ok_or("没有菜单栏图标")?;
        // Two Result layers: the closure's own `set_visible`, and the main
        // thread dispatch around it.
        match tray.with_inner_tray_icon(move |inner| inner.set_visible(visible)) {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err(error.to_string()),
            Err(error) => Err(error.to_string()),
        }
    }

    pub fn recommendations_for(&self, engine: &str) -> Vec<Recommendation> {
        let packs = self.packs.read();
        crate::models::recommendations(&self.paths, &packs, engine)
    }

    pub fn update_engine_config(
        &self,
        id: &str,
        change: impl FnOnce(&mut EngineConfig),
    ) -> Result<(), String> {
        let mut config = self.config.write();
        let mut entry = config.config(id);
        change(&mut entry);
        config.set(id, &entry)
    }

    pub fn snapshot(&self) -> AppSnapshot {
        let settings = self.settings.read().value.clone();
        let chat = self.chat.snapshot();
        let workspaces = self.workspaces.list();
        let personas = self.personas.list();
        let voices = self.voices.list();
        let downloads = Vec::new();
        let gateway = GatewayView {
            running: false,
            port: 0,
            base_url: String::new(),
            failure: None,
        };
        let metrics = self.meter.snapshot();
        let logs = self
            .logs
            .read()
            .lines
            .iter()
            .rev()
            .take(400)
            .cloned()
            .collect::<Vec<_>>();
        let logs = logs.into_iter().rev().collect();
        let issues = Vec::new();
        let engines = Vec::new();
        let provider_engines = self.provider_engine_views();
        let providers = self.providers.views();
        let provider_defaults = self.providers.defaults();
        let active_engine = None;
        let default_engine = None;
        AppSnapshot {
            version: env!("CARGO_PKG_VERSION").into(),
            support_dir: self.paths.support.display().to_string(),
            logs_dir: self.paths.logs.display().to_string(),
            hardware: crate::models::hardware(),
            settings,
            engines,
            provider_engines,
            providers,
            provider_defaults,
            active_engine,
            default_engine,
            chat,
            workspaces,
            personas,
            voices,
            downloads,
            gateway,
            metrics,
            logs,
            issues,
            started_at: self.started_at,
        }
    }

    pub fn engine_launch_candidates(&self) -> Vec<(String, Option<String>)> {
        let packs = self.packs.read();
        let config = self.config.read();
        let settings = self.settings.read().value.clone();
        let mut result = Vec::new();
        for id in descriptor::catalog_ids() {
            if packs.latest(id).is_none() {
                continue;
            }
            let entry = config.config(id);
            if entry.auto_start {
                result.push((id.to_string(), entry.last_model.clone()));
            }
        }
        if settings.auto_start_engine && result.is_empty() {
            if let Some(id) = config
                .default_id()
                .or_else(|| config.active_id())
                .or_else(|| {
                    descriptor::catalog_ids()
                        .into_iter()
                        .find(|id| packs.latest(id).is_some())
                        .map(str::to_string)
                })
            {
                if packs.latest(&id).is_some() {
                    result.push((id.clone(), config.config(&id).last_model));
                }
            }
        }
        result
    }
}

fn provider_engine_view(provider: crate::providers::ProviderView) -> EngineView {
    let engine_id = format!("provider:{}", provider.id);
    let models: Vec<ModelRow> = provider
        .models
        .iter()
        .map(|model| ModelRow {
            id: model.id.clone(),
            engine: engine_id.clone(),
            name: model.name.clone(),
            path: String::new(),
            bytes: 0,
            modified: 0.0,
            quantization: None,
            family: None,
            capabilities: model.capabilities.clone(),
            shared: false,
        })
        .collect();
    let mut capabilities: Vec<String> = Vec::new();
    for model in &provider.models {
        for capability in &model.capabilities {
            if !capabilities.contains(capability) {
                capabilities.push(capability.clone());
            }
        }
    }
    let runtime = EngineRuntimeView {
        state: if provider.enabled { "ready" } else { "stopped" }.into(),
        loaded_models: provider
            .last_model
            .iter()
            .filter(|_| provider.active && provider.enabled)
            .cloned()
            .collect(),
        ..EngineRuntimeView::default()
    };
    EngineView {
        id: engine_id,
        name: provider.name.clone(),
        summary: format!(
            "{} · {}",
            if provider.protocol == "anthropic" {
                "Anthropic"
            } else {
                "OpenAI 兼容"
            },
            provider.base_url
        ),
        accent: "#7c3aed".into(),
        adapter: provider.protocol.clone(),
        default_port: 0,
        min_macos: String::new(),
        switch_mode: "hot".into(),
        capabilities,
        license: None,
        upstream_repository: None,
        installed: None,
        installed_versions: Vec::new(),
        enabled: provider.enabled,
        auto_start: false,
        last_model: provider.last_model.clone(),
        image_model: None,
        configured_port: None,
        tuning: Default::default(),
        draft_assignments: None,
        active: provider.active && provider.enabled,
        runtime,
        models,
        provider: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{ProviderModel, ProviderView};

    #[test]
    fn provider_view_projects_models_and_runtime_for_the_chat_picker() {
        let provider = ProviderView {
            id: "main".into(),
            name: "Example".into(),
            template: "openai".into(),
            protocol: "openai".into(),
            base_url: "https://api.example.com/v1".into(),
            enabled: true,
            has_api_key: true,
            api_key_hint: None,
            extra_headers: Default::default(),
            send_extra_sampling: false,
            models: vec![
                ProviderModel {
                    id: "chat-model".into(),
                    name: "Chat".into(),
                    capabilities: vec!["chat".into(), "vision".into()],
                    context_window: None,
                    max_output_tokens: None,
                    manual: false,
                },
                ProviderModel {
                    id: "speech-model".into(),
                    name: "Speech".into(),
                    capabilities: vec!["speech".into()],
                    context_window: None,
                    max_output_tokens: None,
                    manual: false,
                },
            ],
            active: true,
            last_model: Some("chat-model".into()),
        };
        let view = provider_engine_view(provider);
        assert_eq!(view.id, "provider:main");
        assert!(view.provider);
        assert!(view.active);
        assert_eq!(view.runtime.state, "ready");
        assert_eq!(view.runtime.loaded_models, vec!["chat-model"]);
        assert_eq!(view.models.len(), 2);
        assert!(view.models.iter().all(|row| row.engine == "provider:main"));
        assert!(view.capabilities.contains(&"chat".into()));
        assert!(view.capabilities.contains(&"speech".into()));
    }
}
