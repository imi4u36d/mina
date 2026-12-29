// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

use std::os::unix::fs::OpenOptionsExt;
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use tauri::Manager;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use crate::logs::now_seconds;
use crate::state::AppState;

const CONTROL_PREFERRED_PORT: u16 = 9100;

#[derive(Clone)]
struct ControlState {
    app: Arc<AppState>,
    token: String,
    port: u16,
}

pub fn spawn(state: Arc<AppState>) {
    let token = uuid::Uuid::new_v4().simple().to_string();
    let started_at = iso_now();
    let app_path = std::env::current_exe()
        .ok()
        .map(|exe| {
            let mut path = exe;
            for _ in 0..3 {
                path.pop();
            }
            path.display().to_string()
        })
        .filter(|path| path.ends_with(".app"));
    tauri::async_runtime::spawn(async move {
        let mut listener = None;
        let mut port = CONTROL_PREFERRED_PORT;
        for candidate in CONTROL_PREFERRED_PORT..CONTROL_PREFERRED_PORT + 20 {
            if let Ok(bound) = TcpListener::bind(("127.0.0.1", candidate)).await {
                port = candidate;
                listener = Some(bound);
                break;
            }
        }
        let Some(listener) = listener else {
            state.log_line("control", "warning", "控制接口没有可用端口");
            return;
        };
        let record = json!({
            "schemaVersion": 1,
            "pid": std::process::id(),
            "port": port,
            "token": token,
            "appVersion": env!("CARGO_PKG_VERSION"),
            "appPath": app_path,
            "startedAt": started_at,
        });
        write_runtime_file(&state.paths.control_file(), &record);
        state.log_line("control", "info", &format!("控制接口监听 127.0.0.1:{port}"));

        let control = ControlState {
            app: state.clone(),
            token: token.clone(),
            port,
        };
        let router = Router::new()
            .route("/v1/health", get(health))
            .route("/v1/status", get(status))
            .route("/v1/metrics", get(metrics_snapshot))
            .route("/v1/chat", get(chat_snapshot))
            .route("/v1/chat/send", post(chat_send))
            .route("/v1/chat/stop", post(chat_stop))
            .route("/v1/images/generate", post(image_generate))
            .route("/v1/videos/generate", post(video_generate))
            .route("/v1/hub/search", post(hub_search))
            .route("/v1/hub/repo", post(hub_repo))
            .route("/v1/packs", get(pack_index))
            .route("/v1/packs/tasks", get(pack_tasks))
            .route("/v1/packs/install", post(pack_install))
            .route("/v1/packs/remove", post(pack_remove))
            .route("/v1/packs/cancel", post(pack_cancel))
            .route("/v1/engines", get(engines))
            .route("/v1/engines/upstream", get(upstream_engines))
            .route("/v1/engines/reload", post(reload_engines))
            .route("/v1/engines/{id}/{action}", post(engine_action))
            .route("/v1/models", get(models))
            .route("/v1/models/use", post(use_model))
            .route("/v1/models/download", post(download_model))
            .route("/v1/models/delete", post(delete_model))
            .route("/v1/downloads", get(downloads))
            .route("/v1/downloads/{action}", post(download_action))
            .route("/v1/logs", get(logs))
            .route("/v1/config", get(config).post(set_config))
            .route("/v1/doctor", get(doctor))
            .route("/v1/gateway/{action}", post(gateway_action))
            .route("/v1/app/{action}", post(app_action))
            .with_state(control);
        let cancel = CancellationToken::new();
        let shutdown = cancel.clone();
        let _ = axum::serve(listener, router.into_make_service())
            .with_graceful_shutdown(async move { shutdown.cancelled().await })
            .await;
    });
}

fn write_runtime_file(path: &std::path::Path, value: &Value) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_string_pretty(value) {
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
        {
            use std::io::Write;
            let _ = file.write_all(text.as_bytes());
            let _ = file.flush();
        }
    }
}

fn authorized(state: &ControlState, headers: &HeaderMap) -> bool {
    let bearer = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .unwrap_or("");
    bearer == state.token
}

fn error(status: StatusCode, code: &str, message: &str) -> Response {
    json_response(
        status,
        json!({"ok": false, "error": {"code": code, "message": message}}),
    )
}

fn json_response(status: StatusCode, value: Value) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
        value.to_string(),
    )
        .into_response()
}

fn iso_now() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

fn iso_at(seconds: f64) -> String {
    chrono::DateTime::from_timestamp(seconds as i64, 0)
        .map(|date| date.format("%Y-%m-%dT%H:%M:%SZ").to_string())
        .unwrap_or_else(iso_now)
}

async fn health() -> Response {
    json_response(StatusCode::OK, json!({"ok": true}))
}

fn engine_rows(state: &AppState) -> Vec<Value> {
    let packs = state.packs.read();
    let config = state.config.read();
    let active = config.active_id();
    let now = now_seconds();
    crate::engine::catalog_ids()
        .into_iter()
        .map(|id| {
            let pack = packs.latest(id);
            let entry = config.config(id);
            let view = state.runtime.preferred_view(id);
            let versions: Vec<String> = packs
                .by_engine
                .get(id)
                .map(|packs| packs.iter().map(|pack| pack.version.clone()).collect())
                .unwrap_or_default();
            let port = view.port.unwrap_or_else(|| {
                entry
                    .port
                    .filter(|port| *port > 0)
                    .unwrap_or_else(|| crate::engine::descriptor::descriptor(id).default_port)
            });
            json!({
                "id": id,
                "name": crate::engine::descriptor::descriptor(id).display_name,
                "version": pack.map(|pack| pack.version.clone()).unwrap_or_default(),
                "installedVersions": versions,
                "isActive": active.as_deref() == Some(id),
                "isInstalled": pack.is_some(),
                "state": view.state,
                "port": port,
                "model": view.model.clone().or(entry.last_model.clone()).unwrap_or_default(),
                "stage": view.phase.clone().unwrap_or_else(|| view.state.clone()),
                "uptimeSeconds": view.started_at.map(|start| (now - start).max(0.0) as i64),
                "pid": view.pid,
                "capabilities": crate::engine::descriptor::descriptor(id).capabilities,
                // Live runtime readings the overview page shows. The desktop
                // view and the terminal client read the same document, so a
                // field added for the app belongs here too.
                "runtime": {
                    "memoryBytes": view.memory_bytes,
                    "peakMemoryBytes": view.peak_memory_bytes,
                    "contextWindow": view.context_window,
                    "contextTokens": view.context_tokens,
                    "cacheHitRate": view.cache_hit_rate,
                    "activeRequests": view.active_requests,
                    "waitingRequests": view.waiting_requests,
                    "avgDecodeTps": view.avg_decode_tps,
                    "avgPrefillTps": view.avg_prefill_tps,
                    "throughput": view.throughput,
                },
            })
        })
        .collect()
}

fn status_document(state: &AppState, control_port: u16) -> Value {
    let rows = engine_rows(state);
    let active = rows
        .iter()
        .find(|row| {
            row.get("isActive")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        })
        .cloned();
    let gateway = state.gateway.read().clone();
    let system_memory = crate::models::system_memory_usage();
    let downloads: Vec<Value> = state
        .downloads
        .list()
        .into_iter()
        .map(|task| {
            json!({
                "engine": task.engine,
                "model": task.model,
                "status": task.state,
                "shared": task.shared,
                "source": task.source,
                "downloadedBytes": task.received,
                "totalBytes": task.total,
                "fraction": if task.total > 0 { Some(task.received as f64 / task.total as f64) } else { None },
            })
        })
        .collect();
    json!({
        "app": {
            "version": env!("CARGO_PKG_VERSION"),
            "build": Value::Null,
            "pid": std::process::id(),
            "startedAt": iso_at(state.started_at),
            "uptimeSeconds": (now_seconds() - state.started_at).max(0.0) as i64,
            "appPath": std::env::current_exe().ok().map(|path| path.display().to_string()),
            "controlPort": control_port,
        },
        "engine": active,
        "engines": rows,
        "systemMemory": system_memory,
        "gateway": {
            "enabled": true,
            "running": gateway.running,
            "port": gateway.port,
            "baseURL": gateway.base_url,
            "failure": gateway.failure,
        },
        "downloads": downloads,
    })
}

async fn status(State(state): State<ControlState>, headers: HeaderMap) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    json_response(StatusCode::OK, status_document(&state.app, state.port))
}

/// The overview page's request meter, for clients that render their own view
/// of it (the `mina top` terminal dashboard). Same document the Tauri
/// `metrics` command returns.
async fn metrics_snapshot(State(state): State<ControlState>, headers: HeaderMap) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    json_response(
        StatusCode::OK,
        serde_json::to_value(state.app.meter.snapshot()).unwrap_or(Value::Null),
    )
}

#[derive(Debug, Deserialize)]
struct HubSearchBody {
    #[serde(default)]
    query: String,
    #[serde(default)]
    sort: Option<String>,
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    page: Option<u32>,
    #[serde(default)]
    source: Option<String>,
}

async fn hub_search(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Json(body): Json<HubSearchBody>,
) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    let page = crate::hub::search(
        &state.app,
        &body.query,
        body.sort.as_deref().unwrap_or("downloads"),
        body.format.as_deref().unwrap_or(""),
        body.page.unwrap_or(0),
        body.source.as_deref().unwrap_or("huggingFace"),
    )
    .await;
    json_response(
        StatusCode::OK,
        serde_json::to_value(page).unwrap_or(Value::Null),
    )
}

#[derive(Debug, Deserialize)]
struct HubRepoBody {
    repo: String,
    #[serde(default)]
    source: Option<String>,
}

async fn hub_repo(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Json(body): Json<HubRepoBody>,
) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    let source = body
        .source
        .clone()
        .unwrap_or_else(|| state.app.settings.read().value.hub_source.clone());
    let repo = crate::hub::repo(&state.app, &body.repo, &source).await;
    json_response(
        StatusCode::OK,
        serde_json::to_value(repo).unwrap_or(Value::Null),
    )
}

#[derive(Debug, Deserialize)]
struct ImageBody {
    /// Accepted for compatibility with older clients; the image engine is an
    /// app-level capability now, so the chat engine no longer selects it.
    #[serde(default)]
    engine: Option<String>,
    model: String,
    prompt: String,
    /// 第一张当成底图重绘；与 Tauri 命令和画图模式同一条路径。
    #[serde(default)]
    images: Option<Vec<String>>,
    #[serde(default)]
    seed: Option<u64>,
}

async fn chat_snapshot(State(state): State<ControlState>, headers: HeaderMap) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    json_response(
        StatusCode::OK,
        serde_json::to_value(state.app.chat.snapshot()).unwrap_or(Value::Null),
    )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChatSendBody {
    engine: String,
    model: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    images: Option<Vec<String>>,
    #[serde(default)]
    workspace_id: Option<String>,
    #[serde(default)]
    voice_replies: Option<bool>,
}

async fn chat_send(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Json(body): Json<ChatSendBody>,
) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    match crate::commands::send_chat_impl(
        state.app.clone(),
        body.engine,
        body.model,
        body.text,
        body.images,
        None,
        body.workspace_id,
        None,
        body.voice_replies,
        None,
    )
    .await
    {
        Ok(receipt) => json_response(
            StatusCode::OK,
            serde_json::to_value(receipt).unwrap_or(Value::Null),
        ),
        Err(message) => error(StatusCode::BAD_REQUEST, "bad_request", &message),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChatStopBody {
    turn_id: String,
}

async fn chat_stop(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Json(body): Json<ChatStopBody>,
) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    json_response(
        StatusCode::OK,
        json!({"ok": state.app.chat.cancel(&body.turn_id)}),
    )
}

async fn image_generate(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Json(body): Json<ImageBody>,
) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    let _ = body.engine;
    let cancel = CancellationToken::new();
    let options = crate::images::GenerateOptions {
        model_hint: Some(&body.model),
        reference_paths: body
            .images
            .as_deref()
            .and_then(|rows| rows.first())
            .cloned()
            .into_iter()
            .collect(),
        reference_mode: crate::images::ReferenceMode::Variation,
        strength: None,
        seed: body.seed,
        size: "1024x1024",
    };
    match crate::images::generate_with_options(
        &state.app,
        &body.prompt,
        options,
        "control",
        "control",
        &cancel,
    )
    .await
    {
        Ok(image) => json_response(
            StatusCode::OK,
            serde_json::to_value(image).unwrap_or(Value::Null),
        ),
        Err(message) => error(StatusCode::BAD_GATEWAY, "failed", &message),
    }
}

#[derive(Debug, Deserialize)]
struct VideoBody {
    engine: String,
    model: String,
    prompt: String,
}

async fn video_generate(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Json(body): Json<VideoBody>,
) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    let cancel = CancellationToken::new();
    match crate::videos::generate(
        &state.app,
        &body.engine,
        &body.model,
        &body.prompt,
        "control",
        "control",
        &cancel,
    )
    .await
    {
        Ok(video) => json_response(
            StatusCode::OK,
            json!({"path": video.path, "note": video.note}),
        ),
        Err(message) => error(StatusCode::BAD_GATEWAY, "failed", &message),
    }
}

async fn pack_index(State(state): State<ControlState>, headers: HeaderMap) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    json_response(
        StatusCode::OK,
        serde_json::to_value(crate::packs::PackInstaller::index(&state.app, false).await)
            .unwrap_or(Value::Null),
    )
}

async fn pack_tasks(State(state): State<ControlState>, headers: HeaderMap) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    json_response(
        StatusCode::OK,
        serde_json::to_value(state.app.packs_installer.tasks()).unwrap_or(Value::Null),
    )
}

#[derive(Debug, Deserialize)]
struct PackAction {
    engine: String,
    version: String,
}

async fn pack_install(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Json(body): Json<PackAction>,
) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    match state
        .app
        .packs_installer
        .start(&state.app, &body.engine, &body.version)
        .await
    {
        Ok(task) => json_response(
            StatusCode::OK,
            serde_json::to_value(task).unwrap_or(Value::Null),
        ),
        Err(message) => error(StatusCode::BAD_REQUEST, "bad_request", &message),
    }
}

async fn pack_remove(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Json(body): Json<PackAction>,
) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    match crate::packs::remove_pack(&state.app, &body.engine, &body.version) {
        Ok(()) => json_response(StatusCode::OK, json!({"ok": true, "message": "已卸载"})),
        Err(message) => error(StatusCode::BAD_REQUEST, "bad_request", &message),
    }
}

async fn pack_cancel(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    if let Some(id) = body.get("id").and_then(Value::as_str) {
        state.app.packs_installer.cancel(id);
    }
    json_response(StatusCode::OK, json!({"ok": true, "message": "已请求取消"}))
}

async fn engines(State(state): State<ControlState>, headers: HeaderMap) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    json_response(StatusCode::OK, json!(engine_rows(&state.app)))
}

async fn reload_engines(State(state): State<ControlState>, headers: HeaderMap) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    state.app.refresh_packs();
    status(State(state), headers).await
}

fn engine_row(state: &AppState, id: &str) -> Option<Value> {
    engine_rows(state)
        .into_iter()
        .find(|row| row.get("id").and_then(Value::as_str) == Some(id))
}

#[derive(Debug, Deserialize, Default)]
struct UpstreamQuery {
    #[serde(default)]
    force: Option<bool>,
}

async fn upstream_engines(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Query(query): Query<UpstreamQuery>,
) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    let rows = state
        .app
        .upstream
        .check_all(&state.app, query.force.unwrap_or(false))
        .await;
    state.app.emit("upstream://changed", rows.clone());
    json_response(
        StatusCode::OK,
        serde_json::to_value(rows).unwrap_or(Value::Null),
    )
}

async fn engine_action(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Path((id, action)): Path<(String, String)>,
) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    if crate::engine::catalog_ids()
        .iter()
        .all(|known| *known != id)
    {
        return error(StatusCode::NOT_FOUND, "not_found", "没有这个引擎");
    }
    let result = match action.as_str() {
        "start" => {
            let model = state.app.config.read().config(&id).last_model;
            state
                .app
                .runtime
                .start(&state.app, &id, model)
                .await
                .map(|_| ())
        }
        "stop" => state.app.runtime.stop(&state.app, &id).await,
        "restart" => {
            let model = state.app.config.read().config(&id).last_model;
            state
                .app
                .runtime
                .restart(&state.app, &id, model)
                .await
                .map(|_| ())
        }
        "use" => state.app.config.write().set_active(&id).map(|_| ()),
        _ => return error(StatusCode::NOT_FOUND, "not_found", "没有这个动作"),
    };
    match result {
        Ok(()) => match engine_row(&state.app, &id) {
            Some(row) => json_response(StatusCode::OK, row),
            None => error(StatusCode::NOT_FOUND, "not_found", "没有这个引擎"),
        },
        Err(message) => error(StatusCode::CONFLICT, "conflict", &message),
    }
}

async fn models(State(state): State<ControlState>, headers: HeaderMap) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    let runtime = state.app.runtime.snapshot();
    let mut rows: Vec<Value> = Vec::new();
    for engine in crate::engine::catalog_ids() {
        let layout = crate::models::pack_layout(&state.app.paths, engine);
        let loaded_model = runtime.get(engine).and_then(|view| view.model.clone());
        for model in crate::models::installed_models(&state.app.paths, engine, layout) {
            rows.push(json!({
                "id": model.id,
                "engine": engine,
                "path": model.path,
                "bytes": model.bytes,
                "installed": true,
                "loaded": loaded_model.as_deref() == Some(model.id.as_str()),
                "loading": false,
                "hidden": false,
                "helper": model.id.to_ascii_lowercase().contains("dflash"),
                "recommended": false,
                "source": if model.shared { "shared" } else { "local" },
            }));
        }
        for recommendation in state.app.recommendations_for(engine) {
            if rows.iter().any(|row| {
                row.get("id").and_then(Value::as_str) == Some(recommendation.id.as_str())
                    && row.get("engine").and_then(Value::as_str) == Some(engine)
            }) {
                continue;
            }
            rows.push(json!({
                "id": recommendation.id,
                "engine": engine,
                "path": Value::Null,
                "bytes": Value::Null,
                "installed": false,
                "loaded": false,
                "loading": false,
                "hidden": false,
                "helper": false,
                "recommended": true,
                "source": "catalog",
            }));
        }
    }
    json_response(StatusCode::OK, json!(rows))
}

#[derive(Debug, Deserialize)]
struct ModelUse {
    model: String,
    #[serde(default)]
    engine: Option<String>,
}

async fn use_model(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Json(body): Json<ModelUse>,
) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    let engine = match body.engine {
        Some(engine) => engine,
        None => {
            let active = state.app.config.read().active_id();
            match crate::models::resolve_engine(&state.app.paths, &body.model, active.as_deref()) {
                Some((engine, _)) => engine,
                None => {
                    return error(StatusCode::NOT_FOUND, "not_found", "这个模型没有安装");
                }
            }
        }
    };
    match state
        .app
        .runtime
        .prepare_model(&state.app, &engine, &body.model)
        .await
    {
        Ok(_) => status(State(state), headers).await,
        Err(message) => error(StatusCode::CONFLICT, "conflict", &message),
    }
}

#[derive(Debug, Deserialize)]
struct ModelDownload {
    model: String,
    #[serde(default)]
    engine: Option<String>,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    engines: Option<Vec<String>>,
    #[serde(default)]
    companion: Option<String>,
    #[serde(default)]
    source: Option<String>,
    /// Re-check an installed copy and transfer only changed files instead of
    /// answering "already downloaded".
    #[serde(default)]
    update: bool,
}

async fn download_model(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Json(body): Json<ModelDownload>,
) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    let repo = body.model.clone();
    let source = body.source.clone().unwrap_or_else(|| {
        crate::hub::default_download_source(&state.app.settings.read().value.hub_source).to_string()
    });
    let base = crate::paths::repository_base(&repo);
    let variant = repo
        .split_once(':')
        .map(|(_, variant)| variant.to_string())
        .filter(|variant| !variant.is_empty());
    let engine = body
        .engine
        .or_else(|| body.engines.as_ref().and_then(|rows| rows.first().cloned()))
        .or_else(|| {
            if repo.to_ascii_lowercase().contains("gguf") {
                Some("splash".into())
            } else if repo.to_ascii_lowercase().contains("mtplx") {
                Some("mtplx".into())
            } else {
                state.app.config.read().active_id()
            }
        })
        .unwrap_or_else(|| "omlx".into());
    // Same default as the native control server: an explicit engines array
    // means shared; an empty one falls back to the resolved lead engine.
    let mode = body.mode.clone().unwrap_or_else(|| {
        if body.engines.is_some() {
            "shared".into()
        } else {
            "engine".into()
        }
    });
    let started = if mode == "shared" {
        let mut targets = body.engines.clone().unwrap_or_default();
        if targets.is_empty() {
            targets.push(engine.clone());
        }
        if !body.update && crate::sharing::is_shared(&state.app.paths, base) {
            return error(
                StatusCode::CONFLICT,
                "conflict",
                &format!("「{base}」已经在本机的共享目录里，不用重复下载"),
            );
        }
        state.app.downloads.start_shared_with_source(
            &state.app,
            &targets,
            base,
            variant,
            body.companion.clone(),
            &source,
            body.update,
        )
    } else {
        state.app.downloads.start_with_source(
            &state.app,
            &engine,
            base,
            variant,
            body.companion.clone(),
            &source,
            body.update,
        )
    };
    match started {
        Ok(task) => json_response(
            StatusCode::OK,
            json!({
                "engine": task.engine,
                "mode": if task.shared.is_some() { "shared" } else { "engine" },
                "shared": task.shared,
                "source": task.source,
                "model": task.model,
                "status": task.state,
                "downloadedBytes": task.received,
                "totalBytes": task.total,
                "fraction": Value::Null,
            }),
        ),
        Err(message) => error(StatusCode::BAD_REQUEST, "bad_request", &message),
    }
}

#[derive(Debug, Deserialize)]
struct ModelDelete {
    model: String,
    #[serde(default)]
    engine: Option<String>,
    #[serde(default)]
    shared: Option<bool>,
}

async fn delete_model(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Json(body): Json<ModelDelete>,
) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    if body.shared == Some(true) || crate::sharing::is_shared(&state.app.paths, &body.model) {
        return match crate::sharing::delete_shared(&state.app, &body.model) {
            Ok(()) => status(State(state), headers).await,
            Err(message) => error(StatusCode::BAD_REQUEST, "bad_request", &message),
        };
    }
    let active = state.app.config.read().active_id();
    let engine = body.engine.clone().or_else(|| {
        crate::models::resolve_engine(&state.app.paths, &body.model, active.as_deref())
            .map(|(engine, _)| engine)
    });
    let Some(engine) = engine else {
        return error(StatusCode::NOT_FOUND, "not_found", "这个模型没有安装");
    };
    let paths = state.app.paths.clone();
    let model = body.model.clone();
    let removed = tauri::async_runtime::spawn_blocking(move || {
        crate::models::remove_model(&paths, &engine, &model)
    })
    .await;
    match removed {
        Ok(Ok(())) => status(State(state), headers).await,
        Ok(Err(message)) => error(StatusCode::BAD_REQUEST, "bad_request", &message),
        Err(join_error) => error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            &join_error.to_string(),
        ),
    }
}

async fn download_action(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Path(action): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    let engine = body.get("engine").and_then(Value::as_str).unwrap_or("");
    let model = body.get("model").and_then(Value::as_str).unwrap_or("");
    let id = state
        .app
        .downloads
        .list()
        .into_iter()
        .find(|task| task.engine == engine && (task.model == model || task.repo == model))
        .map(|task| task.id);
    let Some(id) = id else {
        return error(StatusCode::NOT_FOUND, "not_found", "没有这个下载任务");
    };
    match action.as_str() {
        "pause" => state.app.downloads.pause(&id),
        "cancel" => state.app.downloads.cancel(&id),
        "resume" => {
            let task = state
                .app
                .downloads
                .list()
                .into_iter()
                .find(|task| task.id == id);
            if let Some(task) = task {
                match task.shared.as_ref() {
                    Some(engines) => {
                        let _ = state.app.downloads.start_shared_with_source(
                            &state.app,
                            engines,
                            &task.repo,
                            task.variant.clone(),
                            task.companion.clone(),
                            task.source.as_deref().unwrap_or("huggingFace"),
                            task.updating,
                        );
                    }
                    None => {
                        let _ = state.app.downloads.start_with_source(
                            &state.app,
                            &task.engine,
                            &task.repo,
                            task.variant.clone(),
                            task.companion.clone(),
                            task.source.as_deref().unwrap_or("huggingFace"),
                            task.updating,
                        );
                    }
                }
            }
        }
        _ => return error(StatusCode::NOT_FOUND, "not_found", "没有这个动作"),
    }
    json_response(
        StatusCode::OK,
        json!({"ok": true, "message": "已更新下载任务"}),
    )
}

async fn downloads(State(state): State<ControlState>, headers: HeaderMap) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    let rows: Vec<Value> = state
        .app
        .downloads
        .list()
        .into_iter()
        .map(|task| {
            json!({
                "engine": task.engine,
                "model": task.model,
                "status": task.state,
                "shared": task.shared,
                "source": task.source,
                "downloadedBytes": task.received,
                "totalBytes": task.total,
                "fraction": if task.total > 0 { Some(task.received as f64 / task.total as f64) } else { None },
            })
        })
        .collect();
    json_response(StatusCode::OK, json!(rows))
}

#[derive(Debug, Deserialize, Default)]
struct LogQuery {
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    engine: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

async fn logs(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Query(query): Query<LogQuery>,
) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    let source = query.source.unwrap_or_else(|| "engine".into());
    let engine = query.engine.unwrap_or_else(|| "splash".into());
    let path = match source.as_str() {
        "gateway" => state.app.paths.logs.join("gateway.log"),
        "control" => state.app.paths.logs.join("control.log"),
        "app" => state.app.paths.logs.join("desktop.log"),
        _ => state.app.paths.log_file(&engine),
    };
    let limit = query.limit.unwrap_or(200);
    let lines: Vec<Value> = state
        .app
        .logs
        .read()
        .lines
        .iter()
        .filter(|line| {
            if source == "engine" {
                line.source == engine
            } else {
                line.source == source
            }
        })
        .rev()
        .take(limit)
        .map(|line| {
            json!({
                "date": iso_at(line.at),
                "level": line.level,
                "text": line.text,
                "engine": if source == "engine" { Some(engine.clone()) } else { None },
            })
        })
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    json_response(
        StatusCode::OK,
        json!({
            "source": source,
            "path": path.display().to_string(),
            "lines": lines,
        }),
    )
}

fn config_entries(settings: &crate::settings::Settings) -> Vec<Value> {
    vec![
        json!({"kind": "int", "key": "gatewayPort", "title": "网关端口", "value": settings.gateway_port.to_string(), "mutable": true}),
        json!({"kind": "double", "key": "temperature", "title": "温度", "value": settings.temperature.to_string(), "mutable": true}),
        json!({"kind": "double", "key": "topP", "title": "Top P", "value": settings.top_p.to_string(), "mutable": true}),
        json!({"kind": "int", "key": "topK", "title": "Top K", "value": settings.top_k.to_string(), "mutable": true}),
        json!({"kind": "double", "key": "minP", "title": "Min P", "value": settings.min_p.to_string(), "mutable": true}),
        json!({"kind": "double", "key": "presencePenalty", "title": "存在惩罚", "value": settings.presence_penalty.to_string(), "mutable": true}),
        json!({"kind": "double", "key": "repetitionPenalty", "title": "重复惩罚", "value": settings.repetition_penalty.to_string(), "mutable": true}),
        json!({"kind": "int", "key": "maxTokens", "title": "最大输出", "value": settings.max_tokens.to_string(), "mutable": true}),
        json!({"kind": "enum", "key": "thinkingMode", "title": "思考模式", "value": settings.thinking_mode, "mutable": true}),
        json!({"kind": "enum", "key": "reasoningEffort", "title": "推理等级", "value": settings.reasoning_effort, "mutable": true}),
        json!({"kind": "string", "key": "systemPrompt", "title": "系统提示", "value": settings.system_prompt, "mutable": true}),
        json!({"kind": "string", "key": "hfEndpoint", "title": "Hugging Face 端点", "value": settings.hf_endpoint, "mutable": true}),
        json!({"kind": "enum", "key": "appearance", "title": "外观", "value": settings.appearance, "mutable": true}),
        json!({"kind": "bool", "key": "autoStartEngine", "title": "自动启动引擎", "value": settings.auto_start_engine.to_string(), "mutable": true}),
    ]
}

async fn config(State(state): State<ControlState>, headers: HeaderMap) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    json_response(
        StatusCode::OK,
        json!({"entries": config_entries(&state.app.settings.read().value)}),
    )
}

#[derive(Debug, Deserialize)]
struct ConfigSet {
    key: String,
    value: String,
}

async fn set_config(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Json(body): Json<ConfigSet>,
) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    let mut store = state.app.settings.write();
    let mut next = store.value.clone();
    let result: Result<(), String> = match body.key.as_str() {
        "gatewayPort" => body
            .value
            .parse::<u16>()
            .map(|port| next.gateway_port = port)
            .map_err(|error| error.to_string()),
        "temperature" => body
            .value
            .parse::<f64>()
            .map(|value| next.temperature = value)
            .map_err(|error| error.to_string()),
        "topP" => body
            .value
            .parse::<f64>()
            .map(|value| next.top_p = value)
            .map_err(|error| error.to_string()),
        "topK" => body
            .value
            .parse::<i64>()
            .map(|value| next.top_k = value)
            .map_err(|error| error.to_string()),
        "minP" => body
            .value
            .parse::<f64>()
            .map(|value| next.min_p = value)
            .map_err(|error| error.to_string()),
        "presencePenalty" => body
            .value
            .parse::<f64>()
            .map(|value| next.presence_penalty = value)
            .map_err(|error| error.to_string()),
        "repetitionPenalty" => body
            .value
            .parse::<f64>()
            .map(|value| next.repetition_penalty = value)
            .map_err(|error| error.to_string()),
        "maxTokens" => body
            .value
            .parse::<i64>()
            .map(|value| next.max_tokens = value)
            .map_err(|error| error.to_string()),
        "thinkingMode" => {
            next.thinking_mode = body.value.clone();
            Ok(())
        }
        "reasoningEffort" => {
            next.reasoning_effort = body.value.clone();
            Ok(())
        }
        "systemPrompt" => {
            next.system_prompt = body.value.clone();
            Ok(())
        }
        "hfEndpoint" => {
            next.hf_endpoint = body.value.clone();
            Ok(())
        }
        "appearance" => {
            next.appearance = body.value.clone();
            Ok(())
        }
        "autoStartEngine" => {
            next.auto_start_engine = body.value == "true" || body.value == "1";
            Ok(())
        }
        other => Err(format!("未知设置项：{other}")),
    };
    match result.and_then(|_| store.update(next).map(|_| ())) {
        // Reuse the guard we already hold: `config_entries` no longer takes the
        // settings lock, so this branch cannot re-enter the write lock.
        Ok(()) => json_response(
            StatusCode::OK,
            json!({"entries": config_entries(&store.value)}),
        ),
        Err(message) => error(StatusCode::BAD_REQUEST, "bad_request", &message),
    }
}

async fn doctor(State(state): State<ControlState>, headers: HeaderMap) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    let packs = state.app.packs.read();
    let installed = packs.all().count();
    let gateway = state.app.gateway.read().clone();
    let models: usize = crate::engine::catalog_ids()
        .into_iter()
        .map(|engine| {
            crate::models::installed_models(
                &state.app.paths,
                engine,
                crate::models::pack_layout(&state.app.paths, engine),
            )
            .len()
        })
        .sum();
    let checks = vec![
        json!({"status": "ok", "id": "support", "title": "支持目录", "detail": state.app.paths.support.display().to_string()}),
        json!({"status": if installed > 0 {"ok"} else {"warn"}, "id": "packs", "title": "已装引擎", "detail": format!("{installed} 个运行时 pack")}),
        json!({"status": if models > 0 {"ok"} else {"warn"}, "id": "models", "title": "本地模型", "detail": format!("{models} 个权重目录")}),
        json!({"status": if gateway.running {"ok"} else {"fail"}, "id": "gateway", "title": "API 网关", "detail": if gateway.running { gateway.base_url.clone() } else { gateway.failure.clone().unwrap_or_else(|| "未运行".into()) }}),
    ];
    json_response(
        StatusCode::OK,
        json!({"generatedAt": iso_now(), "checks": checks}),
    )
}

async fn gateway_action(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Path(action): Path<String>,
) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    match action.as_str() {
        "start" => {
            let port = state.app.settings.read().value.gateway_port;
            crate::gateway::spawn(state.app.clone(), port);
            json_response(StatusCode::OK, json!({"ok": true, "message": "网关已启动"}))
        }
        "stop" => {
            if let Some(cancel) = state.app.gateway_cancel.lock().take() {
                cancel.cancel();
            }
            json_response(StatusCode::OK, json!({"ok": true, "message": "网关已停止"}))
        }
        _ => error(StatusCode::NOT_FOUND, "not_found", "没有这个动作"),
    }
}

async fn app_action(
    State(state): State<ControlState>,
    headers: HeaderMap,
    Path(action): Path<String>,
) -> Response {
    if !authorized(&state, &headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized", "控制令牌无效");
    }
    match action.as_str() {
        "open" => {
            if let Some(window) = state.app.app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.set_focus();
            }
            json_response(StatusCode::OK, json!({"ok": true, "message": "窗口已显示"}))
        }
        "quit" => {
            let app = state.app.clone();
            tauri::async_runtime::spawn(async move {
                app.runtime.kill_all_now(&app);
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                app.app.exit(0);
            });
            json_response(StatusCode::OK, json!({"ok": true, "message": "正在退出"}))
        }
        _ => error(StatusCode::NOT_FOUND, "not_found", "没有这个动作"),
    }
}
