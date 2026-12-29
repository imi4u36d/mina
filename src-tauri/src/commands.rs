// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

use std::collections::HashMap;
use std::sync::Arc;

use base64::Engine as _;
use serde_json::json;
use tauri::{Manager, State};

use crate::chat::{ChatMessage, ChatSnapshot, SendReceipt, StreamRequest};
use crate::downloads::DownloadTask;
use crate::engine::manifest::Tuning;
use crate::engine::runtime::EngineRuntimeView;
use crate::engine::store::EngineConfig;
use crate::logs::LogLine;
use crate::models::{Hardware, ModelRow, SystemMemoryUsage};
use crate::settings::Settings;
use crate::state::{AppSnapshot, AppState, EngineView};
use crate::workspaces::Workspace;

type Shared<'a> = State<'a, Arc<AppState>>;

#[tauri::command]
pub fn log_js(state: Shared<'_>, message: String) {
    state.log_line("app", "warning", &format!("webview: {message}"));
}

#[tauri::command]
pub fn bootstrap(state: Shared<'_>) -> AppSnapshot {
    state.snapshot()
}

#[tauri::command]
pub fn refresh(state: Shared<'_>) -> AppSnapshot {
    state.refresh_packs();
    state.snapshot()
}

#[tauri::command]
pub fn app_info(state: Shared<'_>) -> serde_json::Value {
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "supportDir": state.paths.support.display().to_string(),
        "logsDir": state.paths.logs.display().to_string(),
        "startedAt": state.started_at,
    })
}

#[tauri::command]
pub fn hardware_info() -> Hardware {
    crate::models::hardware()
}

#[tauri::command]
pub fn system_memory_usage() -> SystemMemoryUsage {
    crate::models::system_memory_usage()
}

#[tauri::command]
pub fn update_settings(state: Shared<'_>, settings: Settings) -> Result<Settings, String> {
    let mut store = state.settings.write();
    let saved = store.update(settings)?;
    drop(store);
    state.emit("settings://changed", saved.clone());
    Ok(saved)
}

fn emit_providers_changed(state: &AppState) {
    state.emit(
        "providers://changed",
        json!({
            "providers": state.providers.views(),
            "providerEngines": state.provider_engine_views(),
            "providerDefaults": state.providers.defaults(),
        }),
    );
}

#[tauri::command]
pub fn providers(state: Shared<'_>) -> Vec<crate::providers::ProviderView> {
    state.providers.views()
}

#[tauri::command]
pub fn provider_presets() -> Vec<crate::providers::ProviderPreset> {
    crate::providers::provider_presets()
}

#[tauri::command]
pub fn save_provider(
    state: Shared<'_>,
    draft: crate::providers::ProviderDraft,
) -> Result<Vec<crate::providers::ProviderView>, String> {
    let views = state.providers.save(draft)?;
    sync_acp_model_policy(state.inner());
    emit_providers_changed(state.inner());
    Ok(views)
}

#[tauri::command]
pub fn delete_provider(
    state: Shared<'_>,
    id: String,
) -> Result<Vec<crate::providers::ProviderView>, String> {
    let views = state.providers.delete(&id)?;
    sync_acp_model_policy(state.inner());
    emit_providers_changed(state.inner());
    Ok(views)
}

#[tauri::command]
pub async fn test_provider(
    state: Shared<'_>,
    id: String,
) -> Result<crate::providers::ProviderTestResult, String> {
    Ok(state.providers.test_provider(&state.http, &id).await)
}

#[tauri::command]
pub async fn refresh_provider_models(
    state: Shared<'_>,
    id: String,
) -> Result<Vec<crate::providers::ProviderView>, String> {
    let views = state
        .providers
        .refresh_provider_models(&state.http, &id)
        .await?;
    sync_acp_model_policy(state.inner());
    emit_providers_changed(state.inner());
    Ok(views)
}

#[tauri::command]
pub fn set_provider_default(
    state: Shared<'_>,
    role: String,
    provider_id: Option<String>,
    model_id: Option<String>,
) -> Result<crate::providers::ProviderDefaults, String> {
    let defaults =
        state
            .providers
            .set_default(&role, provider_id.as_deref(), model_id.as_deref())?;
    emit_providers_changed(state.inner());
    Ok(defaults)
}

#[tauri::command]
pub async fn hub_search(
    state: Shared<'_>,
    query: String,
    sort: String,
    format: String,
    page: u32,
    source: String,
) -> Result<crate::hub::HubPage, String> {
    let state = state.inner().clone();
    Ok(crate::hub::search(&state, &query, &sort, &format, page, &source).await)
}

#[tauri::command]
pub async fn hub_repo(
    state: Shared<'_>,
    repo: String,
    source: Option<String>,
) -> Result<crate::hub::HubRepo, String> {
    let state = state.inner().clone();
    let source = source.unwrap_or_else(|| state.settings.read().value.hub_source.clone());
    Ok(crate::hub::repo(&state, &repo, &source).await)
}

#[tauri::command]
pub async fn pack_index(
    state: Shared<'_>,
    force: Option<bool>,
) -> Result<crate::packs::PackIndexView, String> {
    let state = state.inner().clone();
    Ok(crate::packs::PackInstaller::index(&state, force.unwrap_or(false)).await)
}

#[tauri::command]
pub fn pack_tasks(state: Shared<'_>) -> Vec<crate::packs::PackTaskView> {
    state.packs_installer.tasks()
}

#[tauri::command]
pub async fn check_upstream_updates(
    state: Shared<'_>,
    force: Option<bool>,
) -> Result<Vec<crate::upstream::UpstreamStatus>, String> {
    let state = state.inner().clone();
    let rows = state
        .upstream
        .check_all(&state, force.unwrap_or(false))
        .await;
    state.emit("upstream://changed", rows.clone());
    Ok(rows)
}

#[tauri::command]
pub async fn install_pack(
    state: Shared<'_>,
    engine: String,
    version: String,
) -> Result<crate::packs::PackTaskView, String> {
    let state = state.inner().clone();
    state.packs_installer.start(&state, &engine, &version).await
}

#[tauri::command]
pub fn cancel_pack_install(state: Shared<'_>, id: String) {
    state.packs_installer.cancel(&id);
}

#[tauri::command]
pub async fn remove_pack(state: Shared<'_>, engine: String, version: String) -> Result<(), String> {
    let app = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || crate::packs::remove_pack(&app, &engine, &version))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub fn engines(state: Shared<'_>) -> Vec<EngineView> {
    state.engine_views()
}

#[tauri::command]
pub fn refresh_packs(state: Shared<'_>) -> Vec<EngineView> {
    state.refresh_packs();
    state.engine_views()
}

#[tauri::command]
pub async fn start_engine(
    state: Shared<'_>,
    engine: String,
    model: Option<String>,
) -> Result<EngineRuntimeView, String> {
    let state = state.inner().clone();
    state.log_line("app", "info", &format!("请求启动引擎 {engine}"));
    state.runtime.start(&state, &engine, model).await
}

#[tauri::command]
pub async fn stop_engine(state: Shared<'_>, engine: String) -> Result<(), String> {
    let state = state.inner().clone();
    state.runtime.stop(&state, &engine).await
}

#[tauri::command]
pub async fn restart_engine(
    state: Shared<'_>,
    engine: String,
    model: Option<String>,
) -> Result<EngineRuntimeView, String> {
    let state = state.inner().clone();
    state.runtime.restart(&state, &engine, model).await
}

#[tauri::command]
pub async fn activate_engine(
    state: Shared<'_>,
    engine: String,
    model: Option<String>,
) -> Result<EngineRuntimeView, String> {
    let state = state.inner().clone();
    let view = state.runtime.activate(&state, &engine, model).await?;
    state.providers.deactivate_all()?;
    emit_providers_changed(&state);
    Ok(view)
}

#[tauri::command]
pub async fn switch_model(
    state: Shared<'_>,
    engine: String,
    model: String,
) -> Result<EngineRuntimeView, String> {
    let state = state.inner().clone();
    if !engine.starts_with("provider:") {
        return Err(
            "MINA 是模型提供商 Agent，不启动本地推理引擎；请在设置 → 模型提供商中配置服务".into(),
        );
    }
    state.providers.set_active_model(&engine, Some(&model))?;
    emit_providers_changed(&state);
    state.emit(
        "models://changed",
        json!({"engine": engine, "model": model}),
    );
    Ok(EngineRuntimeView {
        state: "ready".into(),
        model: Some(model),
        ..EngineRuntimeView::default()
    })
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn update_engine_config(
    state: Shared<'_>,
    engine: String,
    enabled: Option<bool>,
    auto_start: Option<bool>,
    port: Option<u16>,
    last_model: Option<String>,
    tuning: Option<Tuning>,
    make_default: Option<bool>,
) -> Result<EngineView, String> {
    state.update_engine_config(&engine, |entry| {
        if let Some(enabled) = enabled {
            entry.enabled = enabled;
        }
        if let Some(auto_start) = auto_start {
            entry.auto_start = auto_start;
        }
        if let Some(port) = port {
            entry.port = Some(port);
        }
        if let Some(model) = last_model.clone() {
            entry.last_model = Some(model);
        }
        if let Some(tuning) = tuning.clone() {
            entry.tuning = Some(tuning);
        }
    })?;
    if make_default == Some(true) {
        state.config.write().set_default(&engine)?;
    }
    state
        .engine_views()
        .into_iter()
        .find(|view| view.id == engine)
        .ok_or_else(|| "引擎不存在".into())
}

/// Record which installed image model the `generate_images` tool should use by
/// default. This is only a preference for the drawing capability; it never
/// becomes the chat model and never starts the helper runtime.
#[tauri::command]
pub fn set_image_model(state: Shared<'_>, engine: String, model: String) -> Result<(), String> {
    if crate::images::image_engine(&state).as_deref() != Some(engine.as_str()) {
        return Err("这个引擎不提供画图能力".into());
    }
    if !crate::images::image_models(&state)
        .iter()
        .any(|row| row.id == model)
    {
        return Err(format!("没有这个图像模型：{model}"));
    }
    let slot = crate::engine::runtime::auxiliary_slot(&engine);
    state.update_engine_config(&slot, |entry| {
        entry.last_model = Some(model.clone());
    })?;
    state.providers.set_default("image", None, None)?;
    emit_providers_changed(&state);
    state.emit("models://changed", json!({"engine": engine}));
    Ok(())
}

/// On-demand synthesis for the speaker button on an assistant message. The
/// voice tool uses the same helper/default model, but this path does not need
/// a chat turn or a persisted attachment.
#[tauri::command]
pub async fn synthesize_speech(
    state: Shared<'_>,
    text: String,
    instructions: Option<String>,
    voice: Option<String>,
    seed: Option<u64>,
) -> Result<String, String> {
    let state = state.inner().clone();
    crate::tts::synthesize_now(
        &state,
        &text,
        instructions.as_deref(),
        voice.as_deref(),
        seed,
    )
    .await
}

/// Play a generated WAV through the native player. The webview cannot start
/// audible media without a gesture, and a finished voice reply has to speak on
/// its own.
#[tauri::command]
pub fn play_speech(state: Shared<'_>, path: String) -> Result<(), String> {
    state.tts_player.play(state.inner(), &path)
}

#[tauri::command]
pub fn stop_speech(state: Shared<'_>) -> bool {
    state.tts_player.stop(state.inner())
}

#[tauri::command]
pub fn set_default_engine(state: Shared<'_>, engine: String) -> Result<(), String> {
    state.config.write().set_default(&engine)
}

#[tauri::command]
pub fn models(state: Shared<'_>, engine: String) -> Vec<ModelRow> {
    let layout = crate::models::pack_layout(&state.paths, &engine);
    crate::models::installed_models(&state.paths, &engine, layout)
}

#[tauri::command]
pub fn all_models(state: Shared<'_>) -> Vec<ModelRow> {
    let mut rows = Vec::new();
    for view in state.engine_views() {
        rows.extend(view.models);
    }
    rows
}

#[tauri::command]
pub async fn delete_model(state: Shared<'_>, engine: String, model: String) -> Result<(), String> {
    let paths = state.paths.clone();
    let engine_for_delete = engine.clone();
    let model_for_delete = model.clone();
    tauri::async_runtime::spawn_blocking(move || {
        crate::models::remove_model(&paths, &engine_for_delete, &model_for_delete)
    })
    .await
    .map_err(|error| error.to_string())??;
    state.log_line("app", "info", &format!("删除模型 {engine}/{model}"));
    state.emit("models://changed", json!({"engine": engine}));
    Ok(())
}

#[tauri::command]
pub fn draft_options(
    state: Shared<'_>,
    engine: String,
    model: String,
) -> crate::models::DraftOptionsView {
    let config = state.config.read().config(&engine);
    let tuning = state.config.read().tuning(&engine);
    crate::models::draft_options(
        &state.paths,
        &engine,
        &model,
        config.draft_assignments.as_ref(),
        tuning.draft_model.as_deref(),
    )
}

#[tauri::command]
pub fn set_draft_assignment(
    state: Shared<'_>,
    engine: String,
    model: String,
    choice: String,
) -> Result<crate::state::EngineView, String> {
    if engine != "splash" {
        return Err("DFlash2 草稿头目前只用于 Splash".into());
    }
    let config = state.config.read().config(&engine);
    let tuning = state.config.read().tuning(&engine);
    let options = crate::models::draft_options(
        &state.paths,
        &engine,
        &model,
        config.draft_assignments.as_ref(),
        tuning.draft_model.as_deref(),
    );
    if !options.editable {
        return Err(options
            .note
            .clone()
            .unwrap_or_else(|| "这个模型不能单独绑定草稿头".into()));
    }
    let choice = match choice.as_str() {
        "auto" => crate::models::DraftChoice::Auto,
        "off" => crate::models::DraftChoice::Off,
        path => {
            let option = options
                .options
                .iter()
                .find(|option| option.path == path)
                .ok_or_else(|| "草稿头不在本机可选列表里".to_string())?;
            crate::models::DraftChoice::Custom(option.path.clone())
        }
    };
    state.update_engine_config(&engine, |entry| {
        crate::models::apply_draft_choice(&mut entry.draft_assignments, &model, &choice);
    })?;
    state.log_line(
        "app",
        "info",
        &format!(
            "Splash 草稿绑定：{model} → {}",
            match &choice {
                crate::models::DraftChoice::Auto => "自动",
                crate::models::DraftChoice::Off => "关闭",
                crate::models::DraftChoice::Custom(path) => path,
            }
        ),
    );
    state.emit(
        "models://changed",
        json!({"engine": engine, "model": model}),
    );
    state
        .engine_views()
        .into_iter()
        .find(|view| view.id == engine)
        .ok_or_else(|| "引擎不存在".into())
}

#[tauri::command]
pub fn download_model(
    state: Shared<'_>,
    engine: String,
    repo: String,
    variant: Option<String>,
    companion: Option<String>,
    source: Option<String>,
    update: Option<bool>,
) -> Result<DownloadTask, String> {
    let state = state.inner().clone();
    let source = source.unwrap_or_else(|| {
        crate::hub::default_download_source(&state.settings.read().value.hub_source).to_string()
    });
    let task = state.downloads.start_with_source(
        &state,
        &engine,
        &repo,
        variant,
        companion,
        &source,
        update.unwrap_or(false),
    )?;
    state.emit("download://progress", task.clone());
    Ok(task)
}

#[tauri::command]
pub fn download_draft(
    state: Shared<'_>,
    repo: String,
    variant: Option<String>,
    source: Option<String>,
    update: Option<bool>,
) -> Result<DownloadTask, String> {
    let state = state.inner().clone();
    let source = source.unwrap_or_else(|| {
        crate::hub::default_download_source(&state.settings.read().value.hub_source).to_string()
    });
    let task = state.downloads.start_draft_with_source(
        &state,
        &repo,
        variant,
        &source,
        update.unwrap_or(false),
    )?;
    state.emit("download://progress", task.clone());
    Ok(task)
}

#[tauri::command]
pub fn download_shared_model(
    state: Shared<'_>,
    engines: Vec<String>,
    repo: String,
    variant: Option<String>,
    companion: Option<String>,
    source: Option<String>,
    update: Option<bool>,
) -> Result<DownloadTask, String> {
    let state = state.inner().clone();
    let source = source.unwrap_or_else(|| {
        crate::hub::default_download_source(&state.settings.read().value.hub_source).to_string()
    });
    let task = state.downloads.start_shared_with_source(
        &state,
        &engines,
        &repo,
        variant,
        companion,
        &source,
        update.unwrap_or(false),
    )?;
    state.emit("download://progress", task.clone());
    Ok(task)
}

#[tauri::command]
pub fn repo_installs(state: Shared<'_>, repo: String) -> Vec<crate::downloads::RepoInstall> {
    crate::downloads::installs_for(&state.paths, &repo)
}

#[tauri::command]
pub async fn delete_shared_model(state: Shared<'_>, repo: String) -> Result<(), String> {
    let app = state.inner().clone();
    let repo_for_delete = repo.clone();
    tauri::async_runtime::spawn_blocking(move || {
        crate::sharing::delete_shared(&app, &repo_for_delete)
    })
    .await
    .map_err(|error| error.to_string())??;
    state.log_line("app", "info", &format!("删除共享模型 {repo}"));
    state.emit("models://changed", json!({}));
    Ok(())
}

#[tauri::command]
pub fn shared_models(state: Shared<'_>) -> Vec<serde_json::Value> {
    crate::sharing::shared_summaries(&state.paths)
        .into_iter()
        .map(|(repo, engines, bytes)| {
            json!({
                "repo": repo,
                "engines": engines.into_iter().collect::<Vec<_>>(),
                "bytes": bytes,
            })
        })
        .collect()
}

#[tauri::command]
pub fn download_tasks(state: Shared<'_>) -> Vec<DownloadTask> {
    state.downloads.list()
}

#[tauri::command]
pub async fn pause_download(state: Shared<'_>, id: String) -> Result<(), String> {
    state.downloads.pause(&id);
    state.log_line("app", "info", &format!("暂停下载 {id}"));
    state.downloads.emit_task(&state, &id);
    Ok(())
}

#[tauri::command]
pub async fn resume_download(state: Shared<'_>, id: String) -> Result<DownloadTask, String> {
    let task = state
        .downloads
        .list()
        .into_iter()
        .find(|task| task.id == id)
        .ok_or_else(|| "没有这个下载任务".to_string())?;
    let started = match crate::downloads::resume_target(&task) {
        crate::downloads::ResumeTarget::Draft => state.downloads.start_draft_with_source(
            &state,
            &task.repo,
            task.variant.clone(),
            task.source.as_deref().unwrap_or("huggingFace"),
            task.updating,
        )?,
        crate::downloads::ResumeTarget::Shared(engines) => {
            state.downloads.start_shared_with_source(
                &state,
                &engines,
                &task.repo,
                task.variant.clone(),
                task.companion.clone(),
                task.source.as_deref().unwrap_or("huggingFace"),
                task.updating,
            )?
        }
        crate::downloads::ResumeTarget::Engine(engine) => state.downloads.start_with_source(
            &state,
            &engine,
            &task.repo,
            task.variant.clone(),
            task.companion.clone(),
            task.source.as_deref().unwrap_or("huggingFace"),
            task.updating,
        )?,
    };
    state.log_line("app", "info", &format!("继续下载 {id}"));
    state.emit("download://progress", started.clone());
    Ok(started)
}

#[tauri::command]
pub async fn cancel_download(state: Shared<'_>, id: String) -> Result<(), String> {
    state.downloads.cancel(&id);
    state.log_line("app", "info", &format!("取消下载 {id}"));
    state.downloads.emit_task(&state, &id);
    Ok(())
}

#[tauri::command]
pub async fn remove_download(state: Shared<'_>, id: String) -> Result<(), String> {
    state.downloads.remove(&id).await?;
    state.downloads.emit_all(&state);
    Ok(())
}

#[tauri::command]
pub fn metrics(state: Shared<'_>) -> crate::metrics::MetricsSnapshot {
    state.meter.snapshot()
}

/// The engine's instant-by-instant reading, for a page that repaints faster
/// than the poller's own second. Returns nothing when the engine is stopped,
/// does not answer, or reports no live work — a caller falls back to the
/// snapshot it already has rather than treating silence as zero.
#[tauri::command]
pub async fn engine_throughput(
    state: Shared<'_>,
    engine: String,
) -> Result<Option<crate::engine::runtime::EngineThroughput>, String> {
    Ok(state.runtime.live_throughput(&state, &engine).await)
}

#[tauri::command]
pub fn chat_snapshot(state: Shared<'_>) -> ChatSnapshot {
    state.chat.snapshot()
}

#[tauri::command]
pub fn new_chat(
    state: Shared<'_>,
    workspace_id: Option<String>,
    agent: Option<String>,
) -> ChatSnapshot {
    // 引擎归属由输入框模式决定，并在 new_thread 里归一化（含空白草稿复用）。
    let thread = state.chat.new_thread(workspace_id, agent.as_deref());
    if let Some(default_persona) =
        crate::personas::default_persona(state.inner()).map(|persona| persona.id)
    {
        state.chat.set_persona(&thread.id, Some(default_persona));
    }
    let snapshot = state.chat.snapshot();
    state.emit("chat://threads", &snapshot);
    snapshot
}

#[tauri::command]
pub fn open_chat(state: Shared<'_>, thread_id: String) -> Result<ChatSnapshot, String> {
    state
        .chat
        .open_thread(&thread_id)
        .ok_or_else(|| "会话不存在".to_string())?;
    let snapshot = state.chat.snapshot();
    state.emit("chat://threads", &snapshot);
    Ok(snapshot)
}

#[tauri::command]
pub fn delete_chat(state: Shared<'_>, thread_id: String) -> ChatSnapshot {
    // 线程删除后它的 omp 子进程不再有归属，必须静默停掉；不能发
    // chat://error，否则前端会收到一条指向已删除线程的悬空错误。
    state.acp.stop_silent(&thread_id);
    state.chat.delete_thread(&thread_id);
    let snapshot = state.chat.snapshot();
    state.emit("chat://threads", &snapshot);
    snapshot
}

#[tauri::command]
pub fn rename_chat(state: Shared<'_>, thread_id: String, title: String) -> ChatSnapshot {
    state.chat.rename_thread(&thread_id, &title);
    let snapshot = state.chat.snapshot();
    state.emit("chat://threads", &snapshot);
    snapshot
}

#[tauri::command]
pub fn pin_chat(state: Shared<'_>, thread_id: String, pinned: bool) -> ChatSnapshot {
    state.chat.pin_thread(&thread_id, pinned);
    let snapshot = state.chat.snapshot();
    state.emit("chat://threads", &snapshot);
    snapshot
}

#[tauri::command]
pub fn move_chat(
    state: Shared<'_>,
    thread_id: String,
    workspace_id: Option<String>,
) -> ChatSnapshot {
    state.chat.set_workspace(&thread_id, workspace_id);
    let snapshot = state.chat.snapshot();
    state.emit("chat://threads", &snapshot);
    snapshot
}

#[tauri::command]
pub fn set_chat_persona(
    state: Shared<'_>,
    thread_id: String,
    persona_id: Option<String>,
) -> ChatSnapshot {
    let valid = persona_id
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty() && state.personas.get(id).is_some())
        .or_else(|| crate::personas::default_persona(&state).map(|persona| persona.id));
    state.chat.set_persona(&thread_id, valid);
    let snapshot = state.chat.snapshot();
    state.emit("chat://threads", &snapshot);
    snapshot
}

#[tauri::command]
pub fn set_chat_voice(state: Shared<'_>, thread_id: String, enabled: bool) -> ChatSnapshot {
    state.chat.set_voice_replies(&thread_id, enabled);
    let snapshot = state.chat.snapshot();
    state.emit("chat://threads", &snapshot);
    snapshot
}

#[tauri::command]
pub fn set_chat_agent(state: Shared<'_>, thread_id: String, agent: String) -> ChatSnapshot {
    state.chat.set_agent(&thread_id, &agent);
    let snapshot = state.chat.snapshot();
    state.emit("chat://threads", &snapshot);
    snapshot
}

#[tauri::command]
pub async fn set_chat_permission_mode(
    state: Shared<'_>,
    thread_id: String,
    mode: String,
) -> Result<ChatSnapshot, String> {
    let state = state.inner().clone();
    let thread = state
        .chat
        .snapshot()
        .threads
        .into_iter()
        .find(|thread| thread.id == thread_id)
        .ok_or_else(|| "会话不存在".to_string())?;
    let cwd = resolve_acp_cwd(&state, thread.workspace_id.as_deref());
    state
        .acp
        .set_permission_mode(&thread_id, &mode, &cwd, &state.paths.home)
        .await?;
    state.chat.set_permission_mode(&thread_id, &mode);
    let snapshot = state.chat.snapshot();
    state.emit("chat://threads", &snapshot);
    Ok(snapshot)
}

#[tauri::command]
pub fn clear_chat(state: Shared<'_>) -> ChatSnapshot {
    // clear_conversation 只清空当前打开视图和 active_thread，不删除 threads
    // 中的线程及其消息；历史线程重新打开后 omp 会话上下文仍与消息记录一致，
    // 按 thread_id 缓存的会话依然有效，因此这里无需停掉 omp 子进程。
    state.chat.clear_conversation();
    let snapshot = state.chat.snapshot();
    state.emit("chat://threads", &snapshot);
    snapshot
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn send_message(
    state: Shared<'_>,
    engine: String,
    model: String,
    text: String,
    images: Option<Vec<String>>,
    files: Option<Vec<crate::chat::UserAttachment>>,
    workspace_id: Option<String>,
    persona_id: Option<String>,
    voice_replies: Option<bool>,
    thread_id: Option<String>,
) -> Result<SendReceipt, String> {
    let state = state.inner().clone();
    send_chat_impl(
        state,
        engine,
        model,
        text,
        images,
        files,
        workspace_id,
        Some(persona_id),
        voice_replies,
        thread_id,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn send_chat_impl(
    state: Arc<AppState>,
    engine: String,
    model: String,
    text: String,
    images: Option<Vec<String>>,
    files: Option<Vec<crate::chat::UserAttachment>>,
    workspace_id: Option<String>,
    persona_override: Option<Option<String>>,
    voice_replies: Option<bool>,
    thread_id: Option<String>,
) -> Result<SendReceipt, String> {
    if !engine.starts_with("provider:") {
        return Err("MINA 是模型提供商 Agent，只能通过设置中配置的模型提供商对话".into());
    }
    if model.trim().is_empty() {
        return Err("先选择一个模型".into());
    }
    // Media checkpoints are capabilities, not chat weights. The pickers hide
    // them, but a persisted selection (or the control API) can still name one;
    // reject it here instead of sending a doomed chat request.
    if !engine.starts_with("provider:") {
        let layout = crate::models::pack_layout(&state.paths, &engine);
        let model_path = crate::engine::store::model_path(&state.paths, &engine, layout, &model);
        if model_path.exists() {
            let name = model.rsplit('/').next().unwrap_or(&model);
            let capabilities = crate::models::model_capabilities(&model_path, name);
            if !capabilities.is_empty() && !capabilities.iter().any(|item| item == "chat") {
                return Err(format!("{model} 没有聊天能力，不能作为聊天模型"));
            }
        }
    }
    let images = images.unwrap_or_default();
    let files = files.unwrap_or_default();
    if text.trim().is_empty() && images.is_empty() && files.is_empty() {
        return Err("消息是空的".into());
    }
    let mut thread = state
        .chat
        .resolve_thread(thread_id.as_deref(), workspace_id)?;
    let first_turn = thread.messages.is_empty();
    if thread.messages.is_empty() {
        let resolved = match persona_override {
            Some(explicit) => explicit
                .map(|id| id.trim().to_string())
                .filter(|id| !id.is_empty() && state.personas.get(id).is_some())
                .or_else(|| {
                    thread
                        .persona_id
                        .clone()
                        .filter(|id| state.personas.get(id).is_some())
                })
                .or_else(|| crate::personas::default_persona(&state).map(|persona| persona.id)),
            None => thread
                .persona_id
                .clone()
                .filter(|id| state.personas.get(id).is_some())
                .or_else(|| crate::personas::default_persona(&state).map(|persona| persona.id)),
        };
        if resolved != thread.persona_id {
            state.chat.set_persona(&thread.id, resolved.clone());
            thread.persona_id = resolved;
        }
    }
    // The composer switch is per conversation. Persist the value alongside the
    // first message too, so a brand-new thread keeps the choice.
    if let Some(enabled) = voice_replies {
        if thread.voice_replies != enabled {
            state.chat.set_voice_replies(&thread.id, enabled);
            thread.voice_replies = enabled;
        }
    }
    let voice_replies = thread.voice_replies;
    let turn_persona_id = thread
        .persona_id
        .clone()
        .filter(|id| state.personas.get(id).is_some())
        .or_else(|| crate::personas::default_persona(&state).map(|persona| persona.id));
    let user = ChatMessage::user(text, Some(model.clone()), images, files);
    let title_user = user.content.clone();
    let title_has_images = !user.user_image_paths.is_empty();
    let mut assistant = ChatMessage::assistant(model.clone());
    assistant.persona_id = turn_persona_id.clone();
    state.chat.append(&thread.id, user.clone());
    state.chat.append(&thread.id, assistant.clone());
    // The first user message sets the sidebar title inside `append`; carry it
    // on the start event so the list does not wait for a full snapshot.
    let title = state
        .chat
        .thread_title(&thread.id)
        .unwrap_or_else(|| thread.title.clone());
    let turn_id = assistant.id.clone();
    let cancel = state.chat.register_cancel(&turn_id);
    state.emit(
        "chat://start",
        json!({
            "threadId": thread.id,
            "turnId": turn_id,
            "workspaceId": thread.workspace_id,
            "personaId": turn_persona_id.clone(),
            "voiceReplies": voice_replies,
            "title": title,
            "user": user,
            "assistant": assistant,
            "engine": engine,
            "model": model,
            "kind": "chat",
        }),
    );

    let task_state = state.clone();
    let thread_id = thread.id.clone();
    let engine_for_task = engine.clone();
    let model_for_task = model.clone();
    let assistant_for_task = assistant.clone();
    let turn_for_task = turn_id.clone();
    let voice_cancel = cancel.clone();
    tauri::async_runtime::spawn(async move {
        let started = crate::logs::now_seconds();
        let outcome = crate::chat::run_turn(StreamRequest {
            state: &task_state,
            engine: &engine_for_task,
            model: &model_for_task,
            thread_id: &thread_id,
            turn_id: &turn_for_task,
            cancel,
            voice_replies,
        })
        .await;
        let mut message = assistant_for_task;
        let mut title_reply = String::new();
        match outcome {
            Ok(outcome) => {
                message.content = outcome.content;
                message.reasoning = if outcome.reasoning.is_empty() {
                    None
                } else {
                    Some(outcome.reasoning)
                };
                message.tool_calls = outcome.tool_calls;
                message.tool_results = outcome.tool_results;
                if !outcome.image_paths.is_empty() {
                    message.image_paths = outcome.image_paths.clone();
                    message.image_path = outcome.image_paths.first().cloned();
                    message.image_note = outcome
                        .image_note
                        .clone()
                        .or_else(|| Some("generate_images 工具生成".into()));
                    message.image_seed = outcome.image_seed;
                    message.image_model = outcome.image_model.clone();
                }
                if !outcome.speech_paths.is_empty() {
                    message.speech_paths = outcome.speech_paths.clone();
                    message.speech_path = outcome.speech_paths.first().cloned();
                    message.speech_note = outcome
                        .speech_note
                        .clone()
                        .or_else(|| Some("generate_speech 工具生成".into()));
                    // A voice-only answer still needs a transcript in the
                    // bubble and in the next request's context.
                    if message.content.trim().is_empty() {
                        if let Some(text) = outcome.speech_text.clone() {
                            message.content = text;
                        }
                    }
                }
                message.prompt_tokens = Some(outcome.prompt_tokens);
                message.completion_tokens = Some(outcome.completion_tokens);
                message.cached_tokens = Some(outcome.cached_tokens);
                message.reasoning_tokens = outcome.reasoning_tokens;
                message.finish_reason = outcome.finish_reason;
                message.first_token_seconds = outcome.first_token_seconds;
                message.thinking_seconds = outcome.first_token_seconds;
                message.seconds = Some(outcome.seconds.max(0.0));
                message.interrupted = outcome.interrupted;
                message.streaming = false;
                let decode =
                    (outcome.seconds - outcome.first_token_seconds.unwrap_or(0.0)).max(0.05);
                let completion = if outcome.completion_tokens > 0 {
                    outcome.completion_tokens
                } else {
                    estimate_tokens(&message.content)
                        + estimate_tokens(message.reasoning.as_deref().unwrap_or(""))
                };
                message.tokens_per_second = if completion > 0 {
                    Some(completion as f64 / decode)
                } else {
                    None
                };
                // Per-conversation voice switch: speak the final answer on the
                // dedicated helper. A tool-generated voice already attached to
                // this turn wins over a second synthesis.
                if voice_replies
                    && !outcome.interrupted
                    && message.speech_paths.is_empty()
                    && !message.content.trim().is_empty()
                {
                    task_state.emit(
                        "chat://phase",
                        json!({
                            "threadId": thread_id,
                            "turnId": turn_for_task,
                            "phase": "正在生成语音",
                        }),
                    );
                    match crate::tts::synthesize_reply(&task_state, &message.content, &voice_cancel)
                        .await
                    {
                        Ok(speech) => {
                            message.speech_paths = speech.paths;
                            message.speech_path = message.speech_paths.first().cloned();
                            message.speech_note = Some(speech.note);
                        }
                        Err(error) => {
                            if !voice_cancel.is_cancelled() {
                                task_state.log_line(
                                    "tts",
                                    "warning",
                                    &format!("语音回复失败：{error}"),
                                );
                            }
                        }
                    }
                    task_state.emit(
                        "chat://phase",
                        json!({
                            "threadId": thread_id,
                            "turnId": turn_for_task,
                            "phase": "",
                        }),
                    );
                }
                title_reply = message.content.clone();
                task_state.chat.replace(&thread_id, message.clone());
                task_state.emit(
                    "chat://done",
                    json!({
                        "threadId": thread_id,
                        "turnId": turn_for_task,
                        "message": message,
                        "interrupted": outcome.interrupted,
                        "duration": crate::logs::now_seconds() - started,
                    }),
                );
                // A finished voice reply speaks on its own. Playback is native
                // because WKWebView refuses audible media without a gesture.
                // A streamed reply already queued its sentences on the player,
                // so only fall back to the whole WAV when nothing was spoken.
                if !outcome.interrupted && !outcome.speech_played {
                    if let Some(path) = message.speech_paths.first() {
                        if let Err(error) = task_state.tts_player.play(&task_state, path) {
                            task_state.log_line(
                                "tts",
                                "warning",
                                &format!("语音自动播放失败：{error}"),
                            );
                        }
                    }
                }
            }
            Err(error) => {
                // Keep whatever the turn checkpointed before the failure: a
                // mid-stream read error must not wipe the reasoning, tool
                // calls and partial answer already on screen — same semantics
                // as 停止, which keeps the streamed prefix.
                if let Some(stored) = task_state.chat.message(&thread_id, &turn_for_task) {
                    message.content = stored.content;
                    message.reasoning = stored.reasoning;
                    message.tool_calls = stored.tool_calls;
                    message.tool_results = stored.tool_results;
                }
                message.streaming = false;
                message.interrupted = true;
                message.error = Some(error.clone());
                message.seconds = Some((crate::logs::now_seconds() - started).max(0.0));
                task_state.chat.replace(&thread_id, message.clone());
                task_state.emit(
                    "chat://error",
                    json!({
                        "threadId": thread_id,
                        "turnId": turn_for_task,
                        "message": error,
                        "assistant": message,
                    }),
                );
            }
        }
        // Keep the token registered through speech synthesis so 停止 can abort
        // a long voice render as well as the text stream.
        task_state.chat.forget_cancel(&turn_for_task);
        // First turn only: summarize the exchanged messages into a short title
        // after the reply finishes, so the summarizer never competes with the
        // streaming answer for the local model.
        if first_turn {
            let title_state = task_state.clone();
            let title_engine = engine_for_task.clone();
            let title_model = model_for_task.clone();
            let title_thread = thread_id.clone();
            tauri::async_runtime::spawn(async move {
                let generated = crate::chat::generate_thread_title(
                    &title_state,
                    &title_engine,
                    &title_model,
                    &title_user,
                    &title_reply,
                )
                .await;
                let title = generated.unwrap_or_else(|| {
                    if title_user.trim().is_empty() && title_has_images {
                        "图片对话".into()
                    } else {
                        crate::chat::fallback_title(&title_user)
                    }
                });
                if let Some(stored) = title_state.chat.set_generated_title(&title_thread, &title) {
                    title_state.emit(
                        "chat://thread-title",
                        json!({"threadId": title_thread, "title": stored}),
                    );
                }
            });
        }
        // No full snapshot here: `chat://start` and `chat://done` already carry
        // every field this turn changed (title, message, thread order), and the
        // whole history is megabytes once conversations pile up.
    });

    Ok(SendReceipt {
        thread_id: thread.id,
        turn_id,
        workspace_id: thread.workspace_id,
        persona_id: turn_persona_id,
        user,
        assistant,
    })
}

enum VideoTurnOutcome {
    Done {
        message: ChatMessage,
        interrupted: bool,
    },
    Error {
        message: ChatMessage,
        error: String,
    },
}

/// 统一视频回合终态：用户主动取消时与普通对话 / ACP 一致走 `chat://done`
/// （`interrupted = true`），避免「立即发送」排队消息被当成失败而中断派发。
fn finalize_video_outcome(
    mut message: ChatMessage,
    result: Result<crate::videos::GeneratedVideo, String>,
    cancelled: bool,
    elapsed: f64,
) -> VideoTurnOutcome {
    message.streaming = false;
    message.seconds = Some(elapsed.max(0.0));
    match result {
        Ok(video) => {
            message.video_path = Some(video.path);
            message.video_note = Some(video.note);
            message.prompt_tokens = Some(0);
            message.completion_tokens = Some(0);
            VideoTurnOutcome::Done {
                message,
                interrupted: false,
            }
        }
        Err(_) if cancelled => {
            message.interrupted = true;
            VideoTurnOutcome::Done {
                message,
                interrupted: true,
            }
        }
        Err(error) => {
            message.interrupted = true;
            message.error = Some(error.clone());
            VideoTurnOutcome::Error { message, error }
        }
    }
}

#[tauri::command]
pub async fn generate_video(
    state: Shared<'_>,
    engine: String,
    model: String,
    prompt: String,
    images: Option<Vec<String>>,
    workspace_id: Option<String>,
    thread_id: Option<String>,
) -> Result<SendReceipt, String> {
    let state = state.inner().clone();
    if !engine.starts_with("provider:") {
        return Err("MINA 是模型提供商 Agent，只能通过设置中配置的模型提供商生成视频".into());
    }
    if prompt.trim().is_empty() && images.as_ref().map(|rows| rows.is_empty()).unwrap_or(true) {
        return Err("描述是空的".into());
    }
    let thread = state
        .chat
        .resolve_thread(thread_id.as_deref(), workspace_id)?;
    let first_turn = thread.messages.is_empty();
    let turn_persona_id = thread
        .persona_id
        .clone()
        .filter(|id| state.personas.get(id).is_some())
        .or_else(|| crate::personas::default_persona(&state).map(|persona| persona.id));
    let user = ChatMessage::user(
        prompt.clone(),
        Some(model.clone()),
        images.unwrap_or_default(),
        Vec::new(),
    );
    let mut assistant = ChatMessage::assistant(model.clone());
    assistant.streaming = true;
    assistant.persona_id = turn_persona_id.clone();
    state.chat.append(&thread.id, user.clone());
    state.chat.append(&thread.id, assistant.clone());
    if first_turn {
        let title = crate::chat::fallback_title(&user.content);
        if let Some(stored) = state.chat.set_generated_title(&thread.id, &title) {
            state.emit(
                "chat://thread-title",
                json!({"threadId": thread.id, "title": stored}),
            );
        }
    }
    let title = state
        .chat
        .thread_title(&thread.id)
        .unwrap_or_else(|| thread.title.clone());
    let turn_id = assistant.id.clone();
    let cancel = state.chat.register_cancel(&turn_id);
    state.emit(
        "chat://start",
        json!({
            "threadId": thread.id,
            "turnId": turn_id,
            "workspaceId": thread.workspace_id,
            "personaId": turn_persona_id.clone(),
            "title": title,
            "user": user,
            "assistant": assistant,
            "engine": engine,
            "model": model,
            "kind": "video",
        }),
    );
    let task_state = state.clone();
    let thread_id = thread.id.clone();
    let engine_task = engine.clone();
    let model_task = model.clone();
    let prompt_task = prompt.clone();
    let assistant_task = assistant.clone();
    let turn_task = turn_id.clone();
    tauri::async_runtime::spawn(async move {
        let started = crate::logs::now_seconds();
        let result = crate::videos::generate(
            &task_state,
            &engine_task,
            &model_task,
            &prompt_task,
            &thread_id,
            &turn_task,
            &cancel,
        )
        .await;
        task_state.chat.forget_cancel(&turn_task);
        let duration = crate::logs::now_seconds() - started;
        match finalize_video_outcome(assistant_task, result, cancel.is_cancelled(), duration) {
            VideoTurnOutcome::Done {
                message,
                interrupted,
            } => {
                task_state.chat.replace(&thread_id, message.clone());
                task_state.emit(
                    "chat://done",
                    json!({
                        "threadId": thread_id,
                        "turnId": turn_task,
                        "message": message,
                        "interrupted": interrupted,
                        "duration": duration,
                    }),
                );
            }
            VideoTurnOutcome::Error { message, error } => {
                task_state.chat.replace(&thread_id, message.clone());
                task_state.emit(
                    "chat://error",
                    json!({
                        "threadId": thread_id,
                        "turnId": turn_task,
                        "message": error,
                        "assistant": message,
                    }),
                );
            }
        }
        // Same as a chat turn: the start/done events are authoritative, so a
        // full history snapshot would only re-serialize megabytes.
    });
    Ok(SendReceipt {
        thread_id: thread.id,
        turn_id,
        workspace_id: thread.workspace_id,
        persona_id: turn_persona_id,
        user,
        assistant,
    })
}

#[tauri::command]
pub fn stop_message(state: Shared<'_>, turn_id: String) -> bool {
    // 停止生成同时掐掉正在说的语音；队列里还没播的分句也一并清掉。
    state.tts_player.stop(state.inner());
    state.chat.cancel(&turn_id)
}

// ── omp ACP 编码会话 ───────────────────────────────────────────────────────
// 会话按草稿线程复用，和 `send_message` 一样由 active thread 承接；omp 自己
// 维护上下文，这里只负责把 ACP 事件翻译成既有的 chat://* 通道。

/// 首次 omp 回合的兜底标题：Mina 在回答结束后由模型总结标题，omp 这里直接
/// 从用户输入生成短标题，保证侧栏和页头在首轮期间不为空；已有标题（包括
/// 用户重命名）保持不变。
fn ensure_acp_fallback_title(
    chat: &crate::chat::ChatStore,
    thread_id: &str,
    text: &str,
) -> Option<String> {
    if chat
        .thread_title(thread_id)
        .is_some_and(|title| !title.trim().is_empty())
    {
        return None;
    }
    chat.set_generated_title(thread_id, &crate::chat::fallback_title(text))
}

fn sync_acp_model_policy(state: &AppState) {
    let providers = state.providers.views();
    state
        .acp
        .set_model_policy(crate::acp::AcpModelPolicy::from_providers(&providers));
}

fn resolve_acp_cwd(state: &AppState, workspace_id: Option<&str>) -> std::path::PathBuf {
    if let Some(id) = workspace_id {
        if let Some(workspace) = state
            .workspaces
            .list()
            .into_iter()
            .find(|workspace| workspace.path == id)
        {
            let path = std::path::PathBuf::from(&workspace.path);
            if path.is_dir() {
                return path;
            }
        }
    }
    state.log_line("omp", "info", "对话未绑定项目，omp 使用主目录作为工作目录");
    state.paths.home.clone()
}

#[tauri::command]
pub async fn acp_send(
    state: Shared<'_>,
    workspace_id: Option<String>,
    text: String,
    images: Option<Vec<String>>,
    files: Option<Vec<crate::chat::UserAttachment>>,
    thread_id: Option<String>,
) -> Result<SendReceipt, String> {
    let state = state.inner().clone();
    sync_acp_model_policy(&state);
    let images = images.unwrap_or_default();
    let files = files.unwrap_or_default();
    if text.trim().is_empty() && images.is_empty() && files.is_empty() {
        return Err("消息是空的".into());
    }
    // 附件按魔数在受理边界校验：不支持的格式在这里报错、前端弹 toast，
    // 而不是引导阶段静默跳过让用户丢图。嗅探只需文件头，不整读图片。
    for image in &images {
        let mut file =
            std::fs::File::open(image).map_err(|error| format!("无法读取附件 {image}: {error}"))?;
        let mut head = [0u8; 12];
        let read = std::io::Read::read(&mut file, &mut head)
            .map_err(|error| format!("无法读取附件 {image}: {error}"))?;
        if crate::acp::sniff_image_mime(&head[..read]).is_none() {
            return Err(format!("不支持的附件格式: {image}"));
        }
    }
    let thread = state
        .chat
        .resolve_thread(thread_id.as_deref(), workspace_id.clone())?;
    state.chat.set_agent(&thread.id, "omp");
    state
        .acp
        .set_thread_permission_mode(&thread.id, &thread.permission_mode);
    // 纯附件回合没有正文可摘要：用附件计数兜底标题，侧栏不至于显示「…」。
    let title_source = if text.trim().is_empty() {
        if !images.is_empty() {
            format!("图片附件 ×{}", images.len())
        } else {
            format!("文件附件 ×{}", files.len())
        }
    } else {
        text.clone()
    };
    if let Some(stored) = ensure_acp_fallback_title(&state.chat, &thread.id, &title_source) {
        state.emit(
            "chat://thread-title",
            json!({"threadId": thread.id, "title": stored}),
        );
    }
    let cwd = resolve_acp_cwd(
        &state,
        workspace_id.as_deref().or(thread.workspace_id.as_deref()),
    );
    let title = state
        .chat
        .thread_title(&thread.id)
        .unwrap_or_else(|| thread.title.clone());
    let request = crate::acp::PromptRequest {
        thread_id: thread.id,
        workspace_id: thread.workspace_id,
        persona_id: thread.persona_id,
        title: if title.is_empty() { None } else { Some(title) },
        model: thread.omp_model,
        text,
        images,
        files,
        cwd,
        home: state.paths.home.clone(),
    };
    let emitter: Arc<dyn crate::acp::AcpEmitter> = state.clone();
    // 受理与引导解耦：receipt 与 chat://start 同步返回（输入框即时清空、气泡
    // 即时上屏），omp 子进程启动与 ACP 握手在后台完成，失败按回合错误收尾。
    state.acp.clone().send_prompt(request, emitter).await
}

#[tauri::command]
pub fn acp_cancel(state: Shared<'_>, thread_id: String) -> Result<(), String> {
    state.acp.cancel(&thread_id)?;
    state.log_line("omp", "info", "已请求取消 omp 当前回合");
    Ok(())
}

#[tauri::command]
pub fn acp_stop(state: Shared<'_>, thread_id: String) -> Result<(), String> {
    let emitter: Arc<dyn crate::acp::AcpEmitter> = state.inner().clone();
    state.acp.stop(&thread_id, emitter)
}

#[tauri::command]
pub fn acp_respond_permission(
    state: Shared<'_>,
    thread_id: String,
    request_id: i64,
    option_id: Option<String>,
) -> Result<(), String> {
    state
        .acp
        .respond_permission(&thread_id, request_id, option_id)
}

#[tauri::command]
pub async fn acp_models(state: Shared<'_>) -> Result<crate::acp::AcpModelCatalog, String> {
    let state = state.inner().clone();
    sync_acp_model_policy(&state);
    state.acp.models(&state.paths.home).await
}

/// 切换一个 omp 会话（线程）的模型：有常驻 omp 进程时立即
/// `session/set_config_option`，否则校验后随该线程首个回合生效。
#[tauri::command]
pub async fn acp_set_model(
    state: Shared<'_>,
    thread_id: String,
    model: String,
) -> Result<String, String> {
    let state = state.inner().clone();
    sync_acp_model_policy(&state);
    if !state.chat.has_thread(&thread_id) {
        return Err("会话不存在".into());
    }
    let applied = state
        .acp
        .set_model(&thread_id, &model, &state.paths.home)
        .await?;
    if !state.chat.set_omp_model(&thread_id, Some(&applied)) {
        return Err("会话不存在".into());
    }
    let snapshot = state.chat.snapshot();
    state.emit("chat://threads", &snapshot);
    Ok(applied)
}

#[tauri::command]
pub fn logs(state: Shared<'_>, limit: Option<usize>) -> Vec<LogLine> {
    let logs = state.logs.read();
    let limit = limit.unwrap_or(400);
    logs.lines
        .iter()
        .rev()
        .take(limit)
        .cloned()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect()
}

#[tauri::command]
pub fn clear_logs(state: Shared<'_>, source: Option<String>) {
    state.logs.write().clear(source.as_deref());
    state.emit("logs://cleared", json!({"source": source}));
}

#[tauri::command]
pub fn workspaces(state: Shared<'_>) -> Vec<Workspace> {
    state.workspaces.list()
}

#[tauri::command]
pub fn add_workspace(state: Shared<'_>, path: String) -> Result<Vec<Workspace>, String> {
    state.workspaces.add(&path)?;
    let list = state.workspaces.list();
    state.emit("workspaces://changed", &list);
    Ok(list)
}

#[tauri::command]
pub async fn choose_workspace(state: Shared<'_>) -> Result<Option<Vec<Workspace>>, String> {
    let Some(folder) = rfd::AsyncFileDialog::new()
        .set_title("选择工作目录")
        .pick_folder()
        .await
    else {
        return Ok(None);
    };
    state.workspaces.add(&folder.path().display().to_string())?;
    let list = state.workspaces.list();
    state.emit("workspaces://changed", &list);
    Ok(Some(list))
}

#[tauri::command]
pub fn remove_workspace(state: Shared<'_>, id: String) -> Vec<Workspace> {
    state.workspaces.remove(&id);
    // 绑定该项目的会话随项目一起删除：项目只是 omp 的 cwd 绑定，会话历史
    // 存在应用数据里，删除不可逆——移除确认框已写明条数。先静默停掉失去
    // 归属的 omp 子进程，与 delete_chat 一致，不发悬空错误。
    let removed = state.chat.delete_workspace_threads(&id);
    for thread_id in &removed {
        state.acp.stop_silent(thread_id);
    }
    let snapshot = state.chat.snapshot();
    state.emit("chat://threads", &snapshot);
    let list = state.workspaces.list();
    state.emit("workspaces://changed", &list);
    list
}

#[tauri::command]
pub fn pin_workspace(state: Shared<'_>, id: String, pinned: bool) -> Vec<Workspace> {
    state.workspaces.set_pinned(&id, pinned);
    let list = state.workspaces.list();
    state.emit("workspaces://changed", &list);
    list
}

/// 工作目录当前的 git 分支，用于 code 模式输入框下方的状态行。
/// 目录不是 git 仓库、处于 detached HEAD 或 git 不可用时返回 None。
/// git rev-parse 是子进程，要几十到几百毫秒，且本命令在切工作区和每轮
/// 结束时都会触发：spawn_blocking 离开主线程（与 save_pasted_image 同因），
/// 同步命令会卡住页面切换和输入。
#[tauri::command]
pub async fn workspace_branch(path: String) -> Option<String> {
    let path = std::path::PathBuf::from(path);
    tauri::async_runtime::spawn_blocking(move || branch_for_path(&path))
        .await
        .ok()
        .flatten()
}

/// workspace_branch 的纯逻辑一半，单测才能不经过 Tauri 运行时覆盖每条
/// 声明分支：非仓库/目录不存在 → rev-parse 退出 128；detached HEAD →
/// 打印 "HEAD"；空仓库（unborn HEAD）→ 退出 128；都落到 None，不显示 HEAD。
fn branch_for_path(path: &std::path::Path) -> Option<String> {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(path)
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let branch = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!branch.is_empty() && branch != "HEAD").then_some(branch)
}

#[tauri::command]
pub fn gateway_info(state: Shared<'_>) -> crate::gateway::GatewayView {
    state.gateway.read().clone()
}

#[tauri::command]
pub fn restart_gateway(
    state: Shared<'_>,
    port: Option<u16>,
) -> Result<crate::gateway::GatewayView, String> {
    let port = port.unwrap_or_else(|| state.settings.read().value.gateway_port);
    {
        let mut settings = state.settings.write();
        let mut next = settings.value.clone();
        next.gateway_port = port;
        settings.update(next)?;
    }
    state.downloads.emit_all(&state);
    crate::gateway::spawn(state.inner().clone(), port);
    Ok(state.gateway.read().clone())
}

#[tauri::command]
pub async fn pick_images() -> Vec<String> {
    let Some(files) = rfd::AsyncFileDialog::new()
        .set_title("选择图片")
        .add_filter("图片", &["png", "jpg", "jpeg", "webp", "gif"])
        .pick_files()
        .await
    else {
        return Vec::new();
    };
    files
        .into_iter()
        .map(|file| file.path().display().to_string())
        .collect()
}

/// 对话框附件选择器返回条目：path + 分类 + 原始文件名。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentPick {
    pub path: String,
    pub kind: crate::attachments::AttachmentKind,
    pub name: String,
}

#[tauri::command]
pub async fn pick_attachments() -> Vec<AttachmentPick> {
    let mut allowed: Vec<&str> = Vec::new();
    allowed.extend_from_slice(crate::attachments::IMAGE_EXTS);
    allowed.extend_from_slice(crate::attachments::FILE_EXTS);
    allowed.extend_from_slice(crate::attachments::CODE_EXTS);
    let Some(files) = rfd::AsyncFileDialog::new()
        .set_title("添加附件")
        .add_filter("图片、文本与代码", &allowed)
        .pick_files()
        .await
    else {
        return Vec::new();
    };
    files
        .into_iter()
        .filter_map(|file| {
            let path = file.path();
            let kind = crate::attachments::kind(path)?;
            let name = path
                .file_name()
                .map(|value| value.to_string_lossy().into_owned())
                .unwrap_or_default();
            Some(AttachmentPick {
                path: path.display().to_string(),
                kind,
                name,
            })
        })
        .collect()
}

/// 拖入的文本/代码附件：webview 拿不到路径，截断后的正文写进支持目录，
/// 后续读取与选择器附件走同一条路径。
#[tauri::command]
pub fn save_pasted_text(state: Shared<'_>, text: String, ext: String) -> Result<String, String> {
    let path = write_pasted_text(&state.paths.pasted_files_dir(), &text, &ext)?;
    Ok(path.display().to_string())
}

fn write_pasted_text(
    directory: &std::path::Path,
    text: &str,
    ext: &str,
) -> Result<std::path::PathBuf, String> {
    if text.is_empty() {
        return Err("粘贴的文件是空的".into());
    }
    let limit = crate::attachments::MAX_TEXT_BYTES as usize;
    let slice = if text.len() > limit {
        let mut end = limit;
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        &text[..end]
    } else {
        text
    };
    let clean_ext: String = ext
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .take(10)
        .collect::<String>()
        .to_ascii_lowercase();
    let suffix = if clean_ext.is_empty() {
        "txt"
    } else {
        clean_ext.as_str()
    };
    std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    let path = directory.join(format!(
        "paste-{}.{}",
        uuid::Uuid::new_v4().simple(),
        suffix
    ));
    std::fs::write(&path, slice).map_err(|error| error.to_string())?;
    Ok(path)
}

/// 右键菜单「另存为…」：WebKit 自带的图片菜单在 Tauri webview 里点击无应答，
/// 对话框与落盘走原生命令。用户取消时返回 None。
#[tauri::command]
pub async fn save_image_as(path: String) -> Result<Option<String>, String> {
    let source = std::path::PathBuf::from(&path);
    if !source.exists() {
        return Err("路径不存在".into());
    }
    let file_name = source
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "image.png".into());
    let Some(save) = rfd::AsyncFileDialog::new()
        .set_title("保存图片")
        .set_file_name(file_name)
        .add_filter("图片", &["png", "jpg", "jpeg", "webp", "gif"])
        .save_file()
        .await
    else {
        return Ok(None);
    };
    // 保存面板选回原附件路径并确认替换时，fs::copy 对同一文件会先截断目标再拷贝，
    // 原图会变成 0 字节。同文件视为「已存到该路径」，直接返回不拷贝。
    if same_file(source.canonicalize(), save.path().canonicalize()) {
        return Ok(Some(save.path().display().to_string()));
    }
    tokio::fs::copy(&source, save.path())
        .await
        .map_err(|error| format!("保存图片失败：{error}"))?;
    Ok(Some(save.path().display().to_string()))
}

/// 纯判断：源与目标都能解析到现存路径且相等 ⇒ 同一文件。任一侧解析失败
/// （目标还是不存在的新文件）按不同处理，走拷贝流程。
fn same_file(
    source: std::io::Result<std::path::PathBuf>,
    target: std::io::Result<std::path::PathBuf>,
) -> bool {
    match (source, target) {
        (Ok(source), Ok(target)) => source == target,
        _ => false,
    }
}

/// 支持目录之外的附件没有 asset 协议权限，只能回落到 data URL。
/// 读文件 + base64 必须离开主线程：同步命令会卡住页面切换和输入。
/// 增加 24 MB 上限保护，防止误读超大外部文件耗尽内存。
#[tauri::command]
pub async fn image_data_url(path: String) -> Result<String, String> {
    const MAX_IMAGE_BYTES: u64 = 24 * 1024 * 1024;
    tauri::async_runtime::spawn_blocking(move || {
        let meta = std::fs::metadata(&path).map_err(|error| error.to_string())?;
        if meta.len() > MAX_IMAGE_BYTES {
            return Err("图片超过 24 MB 上限".into());
        }
        let data = std::fs::read(&path).map_err(|error| error.to_string())?;
        let mime = match path
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str()
        {
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            _ => "image/png",
        };
        let encoded = base64::engine::general_purpose::STANDARD.encode(data);
        Ok(format!("data:{mime};base64,{encoded}"))
    })
    .await
    .map_err(|error| error.to_string())?
}

/// 粘贴板里的截图：webview 只拿得到 data URL，落盘到支持目录后再走附件路径。
/// 放在支持目录而不是系统 temp，发送前不会因为系统清理而丢。
/// HEIC/TIFF 等转换要跑 sips 子进程，数百毫秒到数秒：spawn_blocking 离开
/// 主线程，同步命令会卡住页面切换和输入（与 image_data_url 同因）。
#[tauri::command]
pub async fn save_pasted_image(state: Shared<'_>, data_url: String) -> Result<String, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let path = write_pasted_image(&state.paths.pasted_images_dir(), &data_url)?;
        Ok(path.display().to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// 拖放的非图片文件：WebKit 的 DOM `File` 只暴露 name/type/size，没有路径
/// （wry 的路径收集只活在 Tauri 原生拖放 handler 里，`dragDropEnabled: false`
/// 时不参与），字节只能按 data URL 回传落盘，返回的路径进正文当文件引用。
#[tauri::command]
pub fn save_dropped_file(
    state: Shared<'_>,
    name: String,
    data_url: String,
) -> Result<String, String> {
    let (header, encoded) = data_url
        .split_once(',')
        .ok_or_else(|| "拖入数据不是 data URL".to_string())?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|error| format!("拖入文件解码失败：{error}"))?;
    let extension = dropped_file_extension(&name, header);
    write_dropped_bytes(&state.paths.dropped_files_dir(), &bytes, &extension)
        .map(|path| path.display().to_string())
}

/// 扩展名取自拖入文件名（只留字母数字）；名字不带扩展名时回落到 data URL 的
/// mime 映射，都没有就按二进制存。
fn dropped_file_extension(name: &str, header: &str) -> String {
    let from_name: String = name
        .rsplit_once('.')
        .map(|(_, extension)| extension)
        .unwrap_or("")
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .take(10)
        .collect();
    if !from_name.is_empty() {
        return from_name.to_ascii_lowercase();
    }
    let mime = header
        .strip_prefix("data:")
        .and_then(|value| value.split(';').next())
        .unwrap_or("");
    match mime {
        "text/plain" => "txt".into(),
        "text/csv" => "csv".into(),
        "text/html" => "html".into(),
        "application/json" => "json".into(),
        "application/pdf" => "pdf".into(),
        "application/zip" => "zip".into(),
        _ => "bin".into(),
    }
}

fn write_dropped_bytes(
    directory: &std::path::Path,
    bytes: &[u8],
    extension: &str,
) -> Result<std::path::PathBuf, String> {
    if bytes.is_empty() {
        return Err("拖入的文件是空的".into());
    }
    if bytes.len() > 32 * 1024 * 1024 {
        return Err("拖入的文件超过 32 MB".into());
    }
    std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    let path = directory.join(format!(
        "drop-{}.{}",
        uuid::Uuid::new_v4().simple(),
        extension
    ));
    std::fs::write(&path, bytes).map_err(|error| error.to_string())?;
    Ok(path)
}

/// WebKit 只按纯文本校验 ⌘V：剪贴板里只有位图时不会派发 paste 事件（微信 /
/// QQ 截图正是这种形态）。前端在按键后短等，如果没有 paste 事件就直接读系统
/// 剪贴板，把位图落成一张 PNG 再走同一条附件路径。
#[tauri::command]
pub fn paste_image_from_clipboard(state: Shared<'_>) -> Result<Option<String>, String> {
    let mut clipboard =
        arboard::Clipboard::new().map_err(|error| format!("打开剪贴板失败：{error}"))?;
    let image = match clipboard.get_image() {
        Ok(image) => image,
        Err(arboard::Error::ContentNotAvailable) => return Ok(None),
        Err(error) => return Err(format!("读取剪贴板图片失败：{error}")),
    };
    if image.width == 0 || image.height == 0 {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, image.width as u32, image.height as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|error| format!("编码剪贴板图片失败：{error}"))?;
        writer
            .write_image_data(&image.bytes)
            .map_err(|error| format!("编码剪贴板图片失败：{error}"))?;
    }
    let path = write_pasted_bytes(&state.paths.pasted_images_dir(), &bytes, "png")?;
    Ok(Some(path.display().to_string()))
}

fn write_pasted_image(
    directory: &std::path::Path,
    data_url: &str,
) -> Result<std::path::PathBuf, String> {
    let (_header, encoded) = data_url
        .split_once(',')
        .ok_or_else(|| "粘贴数据不是 data URL".to_string())?;
    let mut bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|error| format!("粘贴图片解码失败：{error}"))?;
    // 落盘格式按内容魔数判定，不信 data URL 的 mime：HEIC/TIFF 等白名单外
    // 的内容先经 sips 转 PNG，保证附件扩展名与内容一致且落在后端白名单内。
    let extension = match crate::acp::sniff_image_mime(&bytes) {
        Some(mime) => match mime {
            "image/jpeg" => "jpg",
            "image/gif" => "gif",
            "image/webp" => "webp",
            _ => "png",
        },
        None => {
            bytes = convert_to_png_via_sips(&bytes)?;
            "png"
        }
    };
    write_pasted_bytes(directory, &bytes, extension)
}

/// 白名单外的内容（HEIC、TIFF、BMP 等）：用 macOS 自带 sips 转成 PNG；转换
/// 失败直接报错，让用户看到 toast 而不是附件静默消失。
fn convert_to_png_via_sips(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let dir = std::env::temp_dir().join(format!(
        "mina-image-convert-{}",
        uuid::Uuid::new_v4().simple()
    ));
    let outcome = (|| {
        std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        let input = dir.join("input");
        let output = dir.join("output.png");
        std::fs::write(&input, bytes).map_err(|error| error.to_string())?;
        let status = std::process::Command::new("sips")
            .arg("-s")
            .arg("format")
            .arg("png")
            .arg(&input)
            .arg("--out")
            .arg(&output)
            .status()
            .map_err(|error| format!("图片格式转换失败：{error}"))?;
        if !status.success() {
            return Err("图片格式不受支持且无法转换为 PNG".into());
        }
        std::fs::read(&output).map_err(|error| error.to_string())
    })();
    // 无条件清理临时目录：spawn 失败、写入失败、转换失败都不留泄漏。
    let _ = std::fs::remove_dir_all(&dir);
    outcome
}

fn write_pasted_bytes(
    directory: &std::path::Path,
    bytes: &[u8],
    extension: &str,
) -> Result<std::path::PathBuf, String> {
    if bytes.is_empty() {
        return Err("粘贴的图片是空的".into());
    }
    if bytes.len() > 32 * 1024 * 1024 {
        return Err("粘贴的图片超过 32 MB".into());
    }
    std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    let path = directory.join(format!(
        "paste-{}.{}",
        uuid::Uuid::new_v4().simple(),
        extension
    ));
    std::fs::write(&path, bytes).map_err(|error| error.to_string())?;
    Ok(path)
}

/// Show or hide the menu bar icon. `"dock+menubar"` keeps it, `"dock"` hides it
/// and leaves only the Dock icon. The icon stays registered either way, so this
/// takes effect without restarting the app.
#[tauri::command]
pub fn set_tray_icon(state: Shared<'_>, mode: String) -> Result<(), String> {
    if !matches!(mode.as_str(), "dock" | "dock+menubar") {
        return Err("菜单栏图标模式应为 dock 或 dock+menubar".into());
    }
    state.set_tray_visible(mode == "dock+menubar")
}

#[tauri::command]
pub fn set_launch_at_login(enabled: bool) -> Result<(), String> {
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .ok_or_else(|| "找不到 HOME".to_string())?;
    let path = home.join("Library/LaunchAgents/com.wangzhuo.mina.plist");
    if !enabled {
        if path.exists() {
            std::fs::remove_file(&path).map_err(|error| error.to_string())?;
        }
        return Ok(());
    }
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let mut app = exe;
    for _ in 0..3 {
        app.pop();
    }
    if !app.extension().map(|value| value == "app").unwrap_or(false) {
        return Err("当前不是从 .app 启动，无法写入登录项".into());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict><key>Label</key><string>com.wangzhuo.mina</string><key>ProgramArguments</key><array><string>/usr/bin/open</string><string>-a</string><string>{}</string></array><key>RunAtLoad</key><true/></dict></plist>\n",
        xml_escape(&app.display().to_string())
    );
    std::fs::write(&path, xml).map_err(|error| error.to_string())?;
    // launchd silently ignores a malformed plist, so a path with XML special
    // characters would otherwise report success while login startup never runs.
    let lint = std::process::Command::new("plutil")
        .arg("-lint")
        .arg(&path)
        .output()
        .map_err(|error| error.to_string())?;
    if !lint.status.success() {
        let _ = std::fs::remove_file(&path);
        let detail = String::from_utf8_lossy(&lint.stderr).trim().to_string();
        return Err(format!("登录项 plist 校验失败：{detail}"));
    }
    Ok(())
}

fn xml_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

#[tauri::command]
pub fn open_path(path: String) -> Result<(), String> {
    let target = if path.starts_with("http://") || path.starts_with("https://") {
        path
    } else {
        let path = std::path::PathBuf::from(&path);
        if !path.exists() {
            return Err("路径不存在".into());
        }
        path.display().to_string()
    };
    std::process::Command::new("open")
        .arg(&target)
        .status()
        .map_err(|error| error.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn reveal_path(path: String) -> Result<(), String> {
    let target = std::path::PathBuf::from(&path);
    if !target.exists() {
        return Err("路径不存在".into());
    }
    std::process::Command::new("open")
        .arg("-R")
        .arg(&target)
        .status()
        .map_err(|error| error.to_string())?;
    Ok(())
}

/// Generated media only ever lands under support/images and support/videos.
/// Deleting resolves the path and refuses anything outside that scope, so a
/// crafted command cannot remove arbitrary files from the disk. ensure() does
/// not pre-create either directory — they appear on the first generation of
/// their kind — so a missing one is skipped instead of failing the delete.
fn in_generated_media_dirs(support: &std::path::Path, resolved: &std::path::Path) -> bool {
    for directory in [support.join("images"), support.join("videos")] {
        let Ok(base) = directory.canonicalize() else {
            continue;
        };
        if resolved.starts_with(&base) {
            return true;
        }
    }
    false
}

fn resolve_generated_media(state: &Shared<'_>, path: &str) -> Result<std::path::PathBuf, String> {
    let resolved = std::path::PathBuf::from(path)
        .canonicalize()
        .map_err(|_| "资源文件不存在".to_string())?;
    if in_generated_media_dirs(&state.paths.support, &resolved) {
        return Ok(resolved);
    }
    Err("资源文件不在受管目录内".to_string())
}

/// Delete one generated media file and every transcript reference to it, then
/// hand back the fresh snapshot so the resource page and chat agree.
#[tauri::command]
pub fn delete_media(state: Shared<'_>, path: String) -> Result<ChatSnapshot, String> {
    let resolved = resolve_generated_media(&state, &path)?;
    std::fs::remove_file(&resolved).map_err(|error| error.to_string())?;
    state.chat.strip_media_path(&path, &resolved);
    // 产物删了，标记跟着清；历史路径与解析后路径都试一次。
    if state.adult.remove(&path) || state.adult.remove(&resolved.display().to_string()) {
        state.emit("adult://flags", state.adult.flags());
    }
    let snapshot = state.chat.snapshot();
    state.emit("chat://threads", &snapshot);
    Ok(snapshot)
}

/// 资源目录用：成人内容标记全表（产物路径 → 打标时间）。进入页面时取一次即可，
/// 生成与删除都会即时更新标记表。
#[tauri::command]
pub fn adult_flags(state: Shared<'_>) -> HashMap<String, crate::adult::AdultFlag> {
    state.adult.flags()
}

#[tauri::command]
pub fn set_engine_tuning(
    state: Shared<'_>,
    engine: String,
    tuning: Tuning,
) -> Result<EngineConfig, String> {
    state.update_engine_config(&engine, |entry| {
        entry.tuning = Some(tuning.clone());
    })?;
    Ok(state.config.read().config(&engine))
}

/// The port an engine is actually serving on. A running process wins over the
/// configured port, because the app shifts to the next free one when the
/// configured port is taken.
fn serving_port(state: &Arc<AppState>, engine: &str) -> Result<u16, String> {
    if let Some(port) = state
        .runtime
        .view(engine)
        .and_then(|view| view.port)
        .filter(|port| *port > 0)
    {
        return Ok(port);
    }
    let packs = state.packs.read();
    let pack = packs
        .latest(engine)
        .ok_or_else(|| format!("{engine} 还没有安装运行时"))?;
    Ok(state.config.read().port(engine, &pack.descriptor()))
}

/// oMLX keeps per-model settings in its own store; MINA reads and writes
/// that store rather than keeping a second copy. See
/// `docs/model-settings.md`.
#[tauri::command]
pub async fn omlx_model_settings(
    state: Shared<'_>,
    engine: String,
) -> Result<Vec<crate::engine::omlx_admin::OmlxModelSettings>, String> {
    let state = state.inner().clone();
    if engine != "omlx" {
        return Err("模型设置目前只支持 oMLX".into());
    }
    let port = serving_port(&state, &engine)?;
    crate::engine::omlx_admin::models(&state, port).await
}

#[tauri::command]
pub async fn update_omlx_model_settings(
    state: Shared<'_>,
    engine: String,
    model: String,
    patch: serde_json::Value,
) -> Result<crate::engine::omlx_admin::OmlxSettingsResult, String> {
    let state = state.inner().clone();
    if engine != "omlx" {
        return Err("模型设置目前只支持 oMLX".into());
    }
    let port = serving_port(&state, &engine)?;
    let result = crate::engine::omlx_admin::update(&state, port, &model, &patch).await?;
    state.log_line(&engine, "info", &format!("{model}：{}", result.summary()));
    Ok(result)
}

#[tauri::command]
pub async fn reset_omlx_model_settings(
    state: Shared<'_>,
    engine: String,
    model: String,
) -> Result<crate::engine::omlx_admin::OmlxSettingsResult, String> {
    let state = state.inner().clone();
    if engine != "omlx" {
        return Err("模型设置目前只支持 oMLX".into());
    }
    let port = serving_port(&state, &engine)?;
    let result = crate::engine::omlx_admin::reset(&state, port, &model).await?;
    state.log_line(&engine, "info", &format!("{model}：已恢复默认设置"));
    Ok(result)
}

/// The settings the model page offers for one engine, each with the flag it
/// becomes or the reason it is unavailable. oMLX is served by its own API and
/// is not in this table.
#[tauri::command]
pub fn model_settings_fields(
    state: Shared<'_>,
    engine: String,
    model: String,
) -> Result<Vec<crate::engine::model_settings::ModelSettingView>, String> {
    let stored = state
        .config
        .read()
        .config(&engine)
        .model_settings
        .as_ref()
        .map(|map| crate::engine::model_settings::read(map, &model))
        .unwrap_or_else(|| serde_json::json!({}));
    Ok(crate::engine::model_settings::views(&engine, &stored))
}

/// Save one model's settings on an engine that stores them in `engines.json`.
/// Splash and MTPLX apply them the next time the engine starts, because they
/// restart to change models; MLX-Serve picks them up when the model loads.
#[tauri::command]
pub fn update_model_settings(
    state: Shared<'_>,
    engine: String,
    model: String,
    patch: serde_json::Value,
) -> Result<Vec<crate::engine::model_settings::ModelSettingView>, String> {
    if model.trim().is_empty() {
        return Err("没有指定模型".into());
    }
    state.update_engine_config(&engine, |entry| {
        let mut map = entry.model_settings.take().unwrap_or_default();
        let stored = map
            .get(&model)
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));
        let mut merged = stored;
        crate::engine::model_settings::apply(&mut merged, &patch);
        if merged.is_object() && merged.as_object().is_some_and(|map| map.is_empty()) {
            map.remove(&model);
        } else {
            map.insert(model.clone(), merged);
        }
        entry.model_settings = if map.is_empty() { None } else { Some(map) };
    })?;
    let stored = state
        .config
        .read()
        .config(&engine)
        .model_settings
        .as_ref()
        .map(|map| crate::engine::model_settings::read(map, &model))
        .unwrap_or_else(|| serde_json::json!({}));
    Ok(crate::engine::model_settings::views(&engine, &stored))
}

/// Clear one model's settings so it follows the model's own defaults again.
#[tauri::command]
pub fn reset_model_settings(
    state: Shared<'_>,
    engine: String,
    model: String,
) -> Result<Vec<crate::engine::model_settings::ModelSettingView>, String> {
    state.update_engine_config(&engine, |entry| {
        if let Some(map) = entry.model_settings.as_mut() {
            map.remove(&model);
            if map.is_empty() {
                entry.model_settings = None;
            }
        }
    })?;
    Ok(crate::engine::model_settings::views(
        &engine,
        &serde_json::json!({}),
    ))
}

/// 系统原生全屏（绿灯、⌃⌘F）不经过应用命令，前端靠这个查询回查状态；
/// 突破刘海全屏已移除，这里只剩原生全屏两种取值。
#[tauri::command]
pub fn fullscreen_mode(app: tauri::AppHandle) -> String {
    app.get_webview_window("main")
        .map(|window| {
            if window.is_fullscreen().unwrap_or(false) {
                "native".to_string()
            } else {
                "none".to_string()
            }
        })
        .unwrap_or_else(|| "none".into())
}

#[tauri::command]
pub fn personas(state: Shared<'_>) -> Vec<crate::personas::Persona> {
    state.personas.list()
}

#[tauri::command]
pub fn create_persona(
    state: Shared<'_>,
    draft: crate::personas::PersonaDraft,
) -> Result<Vec<crate::personas::Persona>, String> {
    state.personas.create(draft)?;
    let list = state.personas.list();
    state.emit("personas://changed", &list);
    Ok(list)
}

#[tauri::command]
pub fn update_persona(
    state: Shared<'_>,
    id: String,
    draft: crate::personas::PersonaDraft,
) -> Result<Vec<crate::personas::Persona>, String> {
    state.personas.update(&id, draft)?;
    let list = state.personas.list();
    state.emit("personas://changed", &list);
    Ok(list)
}

#[tauri::command]
pub fn duplicate_persona(
    state: Shared<'_>,
    id: String,
) -> Result<Vec<crate::personas::Persona>, String> {
    state.personas.duplicate(&id)?;
    let list = state.personas.list();
    state.emit("personas://changed", &list);
    Ok(list)
}

#[tauri::command]
pub fn delete_persona(
    state: Shared<'_>,
    id: String,
) -> Result<Vec<crate::personas::Persona>, String> {
    state.personas.delete(&id)?;
    if state.chat.clear_persona(&id) {
        let snapshot = state.chat.snapshot();
        state.emit("chat://threads", &snapshot);
    }
    let clear_default = {
        let settings = state.settings.read();
        settings.value.default_persona_id.as_deref() == Some(id.as_str())
    };
    if clear_default {
        let updated = {
            let mut store = state.settings.write();
            let mut next = store.value.clone();
            next.default_persona_id = Some(crate::personas::DEFAULT_PERSONA_ID.into());
            store.update(next)?
        };
        state.emit("settings://changed", &updated);
    }
    let list = state.personas.list();
    state.emit("personas://changed", &list);
    Ok(list)
}

#[tauri::command]
pub fn restore_builtin_personas(
    state: Shared<'_>,
) -> Result<Vec<crate::personas::Persona>, String> {
    let list = state.personas.restore_builtins()?;
    state.emit("personas://changed", &list);
    Ok(list)
}

#[tauri::command]
pub fn reset_persona(
    state: Shared<'_>,
    id: String,
) -> Result<Vec<crate::personas::Persona>, String> {
    state.personas.reset_builtin(&id)?;
    let list = state.personas.list();
    state.emit("personas://changed", &list);
    Ok(list)
}

#[tauri::command]
pub fn voices(state: Shared<'_>) -> Vec<crate::voices::VoicePreset> {
    state.voices.list()
}

#[tauri::command]
pub fn create_voice(
    state: Shared<'_>,
    draft: crate::voices::VoiceDraft,
) -> Result<Vec<crate::voices::VoicePreset>, String> {
    state.voices.create(draft)?;
    let list = state.voices.list();
    state.emit("voices://changed", &list);
    Ok(list)
}

#[tauri::command]
pub fn update_voice(
    state: Shared<'_>,
    id: String,
    draft: crate::voices::VoiceDraft,
) -> Result<Vec<crate::voices::VoicePreset>, String> {
    let updated = state.voices.update(&id, draft)?;
    crate::voices::sync_active_voice_if_needed(&state, &updated)?;
    let list = state.voices.list();
    state.emit("voices://changed", &list);
    Ok(list)
}

#[tauri::command]
pub fn duplicate_voice(
    state: Shared<'_>,
    id: String,
) -> Result<Vec<crate::voices::VoicePreset>, String> {
    state.voices.duplicate(&id)?;
    let list = state.voices.list();
    state.emit("voices://changed", &list);
    Ok(list)
}

#[tauri::command]
pub fn delete_voice(
    state: Shared<'_>,
    id: String,
) -> Result<Vec<crate::voices::VoicePreset>, String> {
    state.voices.delete(&id)?;
    let clear_active = {
        let settings = state.settings.read();
        settings.value.active_voice_id.as_deref() == Some(id.as_str())
    };
    if clear_active {
        let updated = {
            let mut store = state.settings.write();
            let mut next = store.value.clone();
            next.active_voice_id = None;
            store.update(next)?
        };
        state.emit("settings://changed", &updated);
    }
    let list = state.voices.list();
    state.emit("voices://changed", &list);
    Ok(list)
}

#[tauri::command]
pub fn restore_builtin_voices(
    state: Shared<'_>,
) -> Result<Vec<crate::voices::VoicePreset>, String> {
    let list = state.voices.restore_builtins()?;
    state.emit("voices://changed", &list);
    Ok(list)
}

#[tauri::command]
pub fn reset_voice(
    state: Shared<'_>,
    id: String,
) -> Result<Vec<crate::voices::VoicePreset>, String> {
    let restored = state.voices.reset_builtin(&id)?;
    crate::voices::sync_active_voice_if_needed(&state, &restored)?;
    let list = state.voices.list();
    state.emit("voices://changed", &list);
    Ok(list)
}

#[tauri::command]
pub fn select_voice(state: Shared<'_>, id: String) -> Result<crate::settings::Settings, String> {
    let preset = state
        .voices
        .get(&id)
        .ok_or_else(|| "音色预设不存在".to_string())?;
    crate::voices::apply_voice_in_settings(&state, &preset)
}

#[tauri::command]
pub fn save_identity_image(state: Shared<'_>, path: String) -> Result<String, String> {
    crate::personas::persist_identity_image(&state.paths, &path)
}

#[tauri::command]
pub fn set_identity_reference(
    state: Shared<'_>,
    persona_id: Option<String>,
    path: String,
    seed: Option<u64>,
    model: Option<String>,
    set_primary: Option<bool>,
) -> Result<serde_json::Value, String> {
    let target_persona_id = persona_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string);
    let (saved_path, resolved_persona_id, identity) = crate::personas::lock_reference_image(
        &state,
        target_persona_id.as_deref(),
        &path,
        seed.filter(|value| *value > 0),
        model.as_deref(),
        set_primary.unwrap_or(true),
        false,
        &[],
    )?;
    Ok(json!({
        "path": saved_path,
        "identity": identity,
        "personaId": resolved_persona_id,
    }))
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn generate_identity_portrait(
    state: Shared<'_>,
    persona_id: Option<String>,
    prompt: Option<String>,
    seed: Option<u64>,
    model: Option<String>,
    use_existing_reference: Option<bool>,
    reference_images: Option<Vec<String>>,
) -> Result<serde_json::Value, String> {
    let state = state.inner().clone();
    let target_persona_id = persona_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string);
    let identity = if let Some(pid) = target_persona_id.as_deref() {
        state
            .personas
            .get(pid)
            .ok_or_else(|| "身份预设不存在".to_string())?
            .identity
    } else {
        // Creating/editing an unsaved persona passes its own reference_images list;
        // do not accidentally inherit another persona's seed or reference photos.
        crate::personas::SelfIdentity::default()
    };

    let final_prompt = prompt
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| identity.effective_portrait_prompt(None));
    let resolved_seed = seed
        .filter(|value| *value > 0)
        .or_else(|| identity.image_seed.filter(|value| *value > 0))
        .unwrap_or_else(crate::images::random_seed);
    let existing_refs = if use_existing_reference.unwrap_or(false) {
        if let Some(explicit_refs) = reference_images {
            explicit_refs
                .into_iter()
                .map(|item| item.trim().to_string())
                .filter(|item| {
                    !item.is_empty()
                        && std::path::Path::new(item).is_file()
                        && crate::paths::contains(std::path::Path::new(item), &state.paths.support)
                })
                .take(crate::personas::MAX_REFERENCE_IMAGES)
                .collect()
        } else {
            identity.existing_reference_images()
        }
    } else {
        Vec::new()
    };
    let model_hint = model
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
        .or_else(|| identity.image_model.clone());
    let cancel = tokio_util::sync::CancellationToken::new();
    let options = crate::images::GenerateOptions {
        model_hint: model_hint.as_deref(),
        reference_paths: existing_refs,
        reference_mode: crate::images::ReferenceMode::Edit,
        strength: None,
        seed: Some(resolved_seed),
        size: "1024x1024",
    };
    let generated = crate::images::generate_with_options(
        &state,
        &final_prompt,
        options,
        "identity",
        "identity",
        &cancel,
    )
    .await?;
    let first_path = generated
        .paths
        .first()
        .ok_or_else(|| "没有生成图片".to_string())?;
    let persisted = crate::personas::persist_identity_image(&state.paths, first_path)?;
    Ok(json!({
        "path": persisted,
        "seed": generated.seed,
        "model": generated.model,
        "usedReference": generated.used_reference,
    }))
}

fn estimate_tokens(text: &str) -> u64 {
    (text.chars().count() as u64).div_ceil(3).max(1)
}

// ── omp 编码 agent ─────────────────────────────────────────────────────────
// MINA 只探测、一次性安装，并把更新委托给 omp 自带的更新器；永远不做
// 第二个更新器，避免和其他宿主（如 Tern）争写同一个二进制。

/// One omp operation at a time. The lock lives on AppState, so unmounting
/// SettingsPage (page switch) cannot release it and a second install or
/// update can never start against the same binary.
fn omp_op_lock(state: &AppState) -> Result<tokio::sync::MutexGuard<'_, ()>, String> {
    state
        .omp_op
        .try_lock()
        .map_err(|_| "已有 omp 安装或更新在进行，请稍后再试".to_string())
}

#[tauri::command]
pub async fn omp_status(state: Shared<'_>) -> Result<crate::omp::OmpStatus, String> {
    // Read-only probe; report whether an operation holds the lock so the UI
    // can show a running operation after a remount.
    let busy = state.omp_op.try_lock().is_err();
    let mut status = crate::omp::detect(&state.paths.home).await;
    status.busy = busy;
    Ok(status)
}

#[tauri::command]
pub async fn omp_install(state: Shared<'_>) -> Result<crate::omp::OmpStatus, String> {
    let _guard = omp_op_lock(state.inner())?;
    state.log_line("omp", "info", "开始安装 omp");
    let status = crate::omp::install(&state.paths.home).await?;
    state.log_line(
        "omp",
        if status.installed { "info" } else { "warning" },
        &if status.installed {
            format!("omp 已安装：{}", status.path.as_deref().unwrap_or("?"))
        } else {
            "安装器已结束，但未检测到可执行的 omp".to_string()
        },
    );
    Ok(status)
}

#[tauri::command]
pub async fn omp_check_update(state: Shared<'_>) -> Result<crate::omp::OmpOutput, String> {
    let _guard = omp_op_lock(state.inner())?;
    crate::omp::delegated_update(&state.paths.home, true).await
}

#[tauri::command]
pub async fn omp_update(state: Shared<'_>) -> Result<crate::omp::OmpOutput, String> {
    let _guard = omp_op_lock(state.inner())?;
    let output = crate::omp::delegated_update(&state.paths.home, false).await?;
    state.log_line(
        "omp",
        if output.exit_code == Some(0) {
            "info"
        } else {
            "warning"
        },
        &format!(
            "omp update 退出：{}",
            output
                .exit_code
                .map(|code| code.to_string())
                .unwrap_or_else(|| "被信号终止".to_string())
        ),
    );
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("mina-paste-{}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn pasted_images_land_in_the_support_directory() {
        let directory = temp_dir();
        let path = write_pasted_image(&directory, "data:image/png;base64,iVBORw0KGgo=").unwrap();
        assert!(path.starts_with(&directory));
        assert_eq!(
            path.extension().and_then(|value| value.to_str()),
            Some("png")
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"\x89PNG\r\n\x1a\n");
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn pasted_images_reject_non_data_urls_and_empty_payloads() {
        let directory = temp_dir();
        assert!(write_pasted_image(&directory, "not-a-data-url").is_err());
        assert!(write_pasted_image(&directory, "data:image/png;base64,").is_err());
    }

    #[test]
    fn video_outcome_emits_interrupted_done_when_cancelled() {
        let message = ChatMessage::assistant("video-model".into());
        match finalize_video_outcome(message, Err("已取消".into()), true, 1.2) {
            VideoTurnOutcome::Done {
                message,
                interrupted,
            } => {
                assert!(interrupted);
                assert!(message.interrupted);
                assert!(!message.streaming);
                assert!(message.error.is_none());
                assert_eq!(message.seconds, Some(1.2));
            }
            VideoTurnOutcome::Error { .. } => panic!("cancelled video should emit done"),
        }
    }

    #[test]
    fn video_outcome_emits_error_when_failed_without_cancel() {
        let message = ChatMessage::assistant("video-model".into());
        match finalize_video_outcome(message, Err("boom".into()), false, 0.5) {
            VideoTurnOutcome::Error { message, error } => {
                assert_eq!(error, "boom");
                assert_eq!(message.error.as_deref(), Some("boom"));
                assert!(message.interrupted);
                assert!(!message.streaming);
            }
            VideoTurnOutcome::Done { .. } => panic!("failed video should emit error"),
        }
    }

    #[test]
    fn video_outcome_emits_done_with_media_on_success() {
        let message = ChatMessage::assistant("video-model".into());
        let video = crate::videos::GeneratedVideo {
            path: "/tmp/out.mp4".into(),
            note: "ok".into(),
        };
        match finalize_video_outcome(message, Ok(video), false, 3.0) {
            VideoTurnOutcome::Done {
                message,
                interrupted,
            } => {
                assert!(!interrupted);
                assert!(!message.streaming);
                assert_eq!(message.video_path.as_deref(), Some("/tmp/out.mp4"));
                assert_eq!(message.video_note.as_deref(), Some("ok"));
                assert_eq!(message.prompt_tokens, Some(0));
                assert_eq!(message.completion_tokens, Some(0));
            }
            VideoTurnOutcome::Error { .. } => panic!("successful video should emit done"),
        }
    }

    #[test]
    fn login_item_paths_are_escaped_for_xml() {
        assert_eq!(
            xml_escape("/Applications/A&B <x> \"q\" 's'.app"),
            "/Applications/A&amp;B &lt;x&gt; &quot;q&quot; &apos;s&apos;.app"
        );
    }

    #[test]
    fn acp_fallback_title_fills_a_blank_thread_once() {
        let root = std::env::temp_dir().join(format!("mina-acp-title-{}", uuid::Uuid::new_v4()));
        let paths = crate::paths::Paths {
            home: root.clone(),
            support: root.clone(),
            logs: root.clone(),
        };
        let chat = crate::chat::ChatStore::load(&paths);
        let thread = chat.new_thread(None, None);
        assert_eq!(chat.thread_title(&thread.id).as_deref(), Some(""));
        let stored = ensure_acp_fallback_title(&chat, &thread.id, "帮我看看\n这个报错")
            .expect("blank omp thread gets a fallback title");
        assert_eq!(stored, crate::chat::fallback_title("帮我看看\n这个报错"));
        assert!(!stored.is_empty());
        assert_eq!(
            chat.thread_title(&thread.id).as_deref(),
            Some(stored.as_str())
        );
        assert_eq!(ensure_acp_fallback_title(&chat, &thread.id, "第二轮"), None);
        assert_eq!(
            chat.thread_title(&thread.id).as_deref(),
            Some(stored.as_str())
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn generated_media_scope_skips_missing_dirs_and_rejects_outside() {
        let root = std::env::temp_dir().join(format!("mina-media-scope-{}", uuid::Uuid::new_v4()));
        // 只生成过视频：images/ 还没被 ensure() 预建，视频仍应可删。
        std::fs::create_dir_all(root.join("videos")).unwrap();
        let video = root.join("videos/v.mp4");
        std::fs::write(&video, b"mp4").unwrap();
        assert!(in_generated_media_dirs(
            &root,
            &video.canonicalize().unwrap()
        ));
        // 支持目录里但未受管的子目录一律拒绝。
        let outside = root.join("pasted-images/e.png");
        std::fs::create_dir_all(outside.parent().unwrap()).unwrap();
        std::fs::write(&outside, b"png").unwrap();
        assert!(!in_generated_media_dirs(
            &root,
            &outside.canonicalize().unwrap()
        ));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn write_pasted_text_truncates_on_utf8_boundary_and_cleans_ext() {
        let dir = temp_dir();
        let long = "汉".repeat(crate::attachments::MAX_TEXT_BYTES as usize / 3 + 10);
        let path = write_pasted_text(&dir, &long, "RS/../!").unwrap();
        assert!(path.starts_with(&dir));
        assert_eq!(path.extension().and_then(|v| v.to_str()), Some("rs"));
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(!saved.contains('\u{FFFD}'));
        assert_eq!(saved.len(), crate::attachments::MAX_TEXT_BYTES as usize - 2);
        assert!(saved.chars().all(|ch| ch == '汉'));
        let fallback = write_pasted_text(&dir, "ok", "!!!").unwrap();
        assert_eq!(fallback.extension().and_then(|v| v.to_str()), Some("txt"));
        assert!(write_pasted_text(&dir, "", "txt").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn same_file_handles_identical_non_canonical_new_and_missing_paths() {
        let dir = temp_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.png");
        let other = dir.join("b.png");
        std::fs::write(&file, b"png").unwrap();
        std::fs::write(&other, b"png").unwrap();
        let non_canonical = dir.join(".").join("a.png");
        assert!(same_file(file.canonicalize(), file.canonicalize()));
        assert!(same_file(file.canonicalize(), non_canonical.canonicalize()));
        assert!(!same_file(file.canonicalize(), other.canonicalize()));
        assert!(!same_file(
            file.canonicalize(),
            dir.join("new.png").canonicalize()
        ));
        assert!(!same_file(
            dir.join("missing.png").canonicalize(),
            dir.join("missing.png").canonicalize()
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn git_sandbox() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("mina-branch-{}", uuid::Uuid::new_v4()))
    }

    fn run_git(dir: &std::path::Path, args: &[&str]) {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .expect("git 应在测试环境可用");
        assert!(
            output.status.success(),
            "git {} 失败：{}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    /// 提交需要提交者身份：不依赖开发机的全局 gitconfig，也不让全局的
    /// gpgsign 配置把测试拖进交互签名。
    fn commit_empty(dir: &std::path::Path) {
        run_git(
            dir,
            &[
                "-c",
                "user.name=mina-test",
                "-c",
                "user.email=mina-test@example.com",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "--allow-empty",
                "-m",
                "init",
            ],
        );
    }

    #[test]
    fn branch_for_path_returns_none_for_missing_dirs_and_non_repos() {
        let missing =
            std::env::temp_dir().join(format!("mina-branch-missing-{}", uuid::Uuid::new_v4()));
        assert_eq!(branch_for_path(&missing), None);
        let plain = git_sandbox();
        std::fs::create_dir_all(&plain).unwrap();
        assert_eq!(branch_for_path(&plain), None);
        let _ = std::fs::remove_dir_all(plain);
    }

    #[test]
    fn branch_for_path_hides_unborn_and_detached_heads() {
        let dir = git_sandbox();
        std::fs::create_dir_all(&dir).unwrap();
        // 空仓库（unborn HEAD）：rev-parse 退出 128。
        run_git(&dir, &["init", "-b", "main"]);
        assert_eq!(branch_for_path(&dir), None);
        commit_empty(&dir);
        assert_eq!(branch_for_path(&dir), Some("main".to_string()));
        // detached HEAD：rev-parse 打印 "HEAD"，不能当分支名显示。
        run_git(&dir, &["checkout", "--detach", "HEAD"]);
        assert_eq!(branch_for_path(&dir), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn branch_for_path_returns_the_current_branch_name() {
        let dir = git_sandbox();
        std::fs::create_dir_all(&dir).unwrap();
        run_git(&dir, &["init", "-b", "main"]);
        commit_empty(&dir);
        run_git(&dir, &["checkout", "-b", "feature/status-line"]);
        assert_eq!(
            branch_for_path(&dir),
            Some("feature/status-line".to_string())
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
