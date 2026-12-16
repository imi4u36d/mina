// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

use std::convert::Infallible;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::stream::{self, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use tower_http::cors::{Any, CorsLayer};

use crate::logs::now_seconds;
use crate::state::AppState;

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GatewayView {
    pub running: bool,
    pub port: u16,
    pub base_url: String,
    pub failure: Option<String>,
}

/// Identifies the current gateway task. A restart cancels the previous task,
/// but its graceful shutdown waits for in-flight streams (up to 900s), so the
/// old task must never write the state the new one already published.
static GENERATION: AtomicU64 = AtomicU64::new(0);

pub fn spawn(state: Arc<AppState>, preferred_port: u16) {
    let cancel = CancellationToken::new();
    // Bumped before the task starts so a stale task can tell it was replaced.
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    if let Some(previous) = state.gateway_cancel.lock().replace(cancel.clone()) {
        previous.cancel();
    }
    tauri::async_runtime::spawn(async move {
        let current = || GENERATION.load(Ordering::SeqCst) == generation;
        let preferred = preferred_port.max(1024);
        let mut port = preferred;
        let mut listener = None;
        for candidate in preferred..preferred.saturating_add(20) {
            match TcpListener::bind(("127.0.0.1", candidate)).await {
                Ok(bound) => {
                    port = candidate;
                    listener = Some(bound);
                    break;
                }
                Err(_) => continue,
            }
        }
        let Some(listener) = listener else {
            if current() {
                let mut view = state.gateway.write();
                view.running = false;
                view.failure = Some(format!("端口 {preferred_port} 附近没有可用端口"));
            }
            state.log_line(
                "gateway",
                "error",
                &format!("网关启动失败：端口 {preferred_port} 被占用"),
            );
            return;
        };
        {
            let mut view = state.gateway.write();
            if current() {
                view.running = true;
                view.port = port;
                view.base_url = format!("http://127.0.0.1:{port}/v1");
                view.failure = None;
            }
        }
        state.log_line("gateway", "info", &format!("网关监听 127.0.0.1:{port}"));
        let app = Router::new()
            .route("/", get(root))
            .route("/health", get(health))
            .route("/v1/models", get(models))
            .route("/v1/models/{id}", get(model))
            .route("/v1/chat/completions", post(openai_chat))
            .route("/v1/messages", post(anthropic_messages))
            .route("/v1/messages/count_tokens", post(count_tokens))
            .layer(DefaultBodyLimit::max(64 * 1024 * 1024))
            .layer(
                CorsLayer::new()
                    .allow_origin(Any)
                    .allow_methods(Any)
                    .allow_headers(Any),
            )
            .with_state(state.clone());
        let shutdown = cancel.clone();
        if let Err(error) = axum::serve(listener, app.into_make_service())
            .with_graceful_shutdown(async move { shutdown.cancelled().await })
            .await
        {
            state.log_line("gateway", "error", &format!("网关退出：{error}"));
            // Only the live instance may report itself stopped; a restart's
            // old task keeps draining here after the new one said running.
            if current() {
                let mut view = state.gateway.write();
                view.running = false;
                view.failure = Some(error.to_string());
            }
        } else if current() {
            let mut view = state.gateway.write();
            view.running = false;
        }
    });
}

async fn root() -> Response {
    json_response(
        StatusCode::OK,
        json!({
            "name": "MINA gateway",
            "version": env!("CARGO_PKG_VERSION"),
            "endpoints": [
                "GET /v1/models",
                "POST /v1/chat/completions",
                "POST /v1/messages",
                "POST /v1/messages/count_tokens"
            ]
        }),
    )
}

async fn health() -> Response {
    json_response(StatusCode::OK, json!({"ok": true}))
}

fn anthropic(headers: &HeaderMap) -> bool {
    headers.contains_key("x-api-key") || headers.contains_key("anthropic-version")
}

async fn models(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let rows = model_rows(&state);
    if anthropic(&headers) {
        let data: Vec<Value> = rows
            .iter()
            .map(|row| {
                json!({
                    "type": "model",
                    "id": row.id,
                    "display_name": row.id,
                    "created_at": "2026-01-01T00:00:00Z"
                })
            })
            .collect();
        let first = data
            .first()
            .and_then(|row| row.get("id"))
            .cloned()
            .unwrap_or(Value::Null);
        let last = data
            .last()
            .and_then(|row| row.get("id"))
            .cloned()
            .unwrap_or(Value::Null);
        return json_response(
            StatusCode::OK,
            json!({
                "data": data,
                "has_more": false,
                "first_id": first,
                "last_id": last
            }),
        );
    }
    let data: Vec<Value> = rows
        .iter()
        .map(|row| {
            json!({
                "id": row.id,
                "object": "model",
                "created": 1767225600,
                "owned_by": row.engine,
                "mina": {
                    "engine": row.engine,
                    "loaded": row.loaded,
                    "active": row.active
                }
            })
        })
        .collect();
    json_response(StatusCode::OK, json!({"object": "list", "data": data}))
}

#[derive(Debug, Clone)]
struct ModelEntry {
    id: String,
    engine: String,
    loaded: bool,
    active: bool,
}

fn model_rows(state: &Arc<AppState>) -> Vec<ModelEntry> {
    let active = state.config.read().active_id();
    let packs = state.packs.read();
    let mut rows: Vec<ModelEntry> = Vec::new();
    let mut engines: Vec<String> = packs.by_engine.keys().cloned().collect();
    if let Some(active) = active.as_ref() {
        engines.sort_by_key(|engine| if engine == active { 0 } else { 1 });
    }
    let runtime = state.runtime.snapshot();
    for engine in engines {
        let Some(pack) = packs.latest(&engine) else {
            continue;
        };
        let layout = pack.descriptor().model_layout;
        let loaded: Vec<String> = runtime
            .get(&engine)
            .map(|view| view.loaded_models.clone())
            .unwrap_or_default();
        for model in crate::models::installed_model_ids(&state.paths, &engine, layout) {
            if rows.iter().any(|row| row.id == model) {
                continue;
            }
            rows.push(ModelEntry {
                id: model.clone(),
                engine: engine.clone(),
                loaded: loaded.iter().any(|item| item == &model),
                active: active.as_deref() == Some(engine.as_str()),
            });
        }
    }
    rows
}

async fn model(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let rows = model_rows(&state);
    let decoded = percent_encoding::percent_decode_str(&id)
        .decode_utf8_lossy()
        .to_string();
    let Some(row) = rows.iter().find(|row| row.id == decoded) else {
        if anthropic(&headers) {
            return anthropic_error(StatusCode::NOT_FOUND, "not_found_error", "没有这个模型");
        }
        return json_response(
            StatusCode::NOT_FOUND,
            json!({"error": {"message": "没有这个模型", "type": "not_found_error"}}),
        );
    };
    if anthropic(&headers) {
        json_response(
            StatusCode::OK,
            json!({
                "type": "model",
                "id": row.id,
                "display_name": row.id,
                "created_at": "2026-01-01T00:00:00Z"
            }),
        )
    } else {
        json_response(
            StatusCode::OK,
            json!({
                "id": row.id,
                "object": "model",
                "created": 1767225600,
                "owned_by": row.engine
            }),
        )
    }
}

fn json_response(status: StatusCode, value: Value) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
        value.to_string(),
    )
        .into_response()
}

fn openai_error(status: StatusCode, message: &str) -> Response {
    json_response(
        status,
        json!({"error": {"message": message, "type": "upstream_error"}}),
    )
}

fn anthropic_error(status: StatusCode, kind: &str, message: &str) -> Response {
    json_response(
        status,
        json!({"type": "error", "error": {"type": kind, "message": message}}),
    )
}

fn sse_response(
    stream: impl futures_util::Stream<Item = Result<Bytes, Infallible>> + Send + 'static,
) -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream")
        .header(header::CACHE_CONTROL, "no-cache")
        .header("X-Accel-Buffering", "no")
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

struct Resolved {
    engine: String,
    model: String,
    port: u16,
}

async fn resolve_model(state: &Arc<AppState>, requested: Option<&str>) -> Result<Resolved, String> {
    let active = state.config.read().active_id();
    let packs = state.packs.read().clone();
    let mut engines: Vec<String> = packs.by_engine.keys().cloned().collect();
    if let Some(active) = active.as_ref() {
        engines.sort_by_key(|engine| if engine == active { 0 } else { 1 });
    }
    let mut candidates: Vec<(String, String)> = Vec::new();
    for engine in engines {
        let Some(pack) = packs.latest(&engine) else {
            continue;
        };
        let layout = pack.descriptor().model_layout;
        let ids = crate::models::installed_model_ids(&state.paths, &engine, layout);
        for id in ids {
            candidates.push((engine.clone(), id));
        }
    }
    if candidates.is_empty() {
        return Err("还没有下载任何模型".into());
    }
    let requested = requested
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let (engine, model) = match requested {
        None => candidates[0].clone(),
        Some(requested) => {
            let normalized = crate::paths::model_folder_name(&requested);
            let exact = candidates
                .iter()
                .find(|(_, id)| id == &requested || id == &normalized)
                .or_else(|| {
                    let lower = requested.to_ascii_lowercase();
                    candidates.iter().find(|(_, id)| {
                        id.to_ascii_lowercase() == lower
                            || id.to_ascii_lowercase().replace("--", "/") == lower
                    })
                })
                .cloned();
            match exact {
                Some(found) => found,
                None => {
                    return Err(format!("模型 {requested} 没有安装到任何引擎"));
                }
            }
        }
    };
    let view = state
        .runtime
        .prepare_model(state, &engine, &model)
        .await
        .map_err(|error| format!("{engine} 没有就绪：{error}"))?;
    let port = view.port.ok_or_else(|| "引擎没有可用端口".to_string())?;
    Ok(Resolved {
        engine,
        model,
        port,
    })
}

/// Feed the meter what the live prefill bar needs before the engine counts
/// anything: an estimated prompt denominator that skips plumbing keys and
/// base64 image payloads.
fn meter_inputs(state: &Arc<AppState>, meter: &str, body: &Value) {
    let prompt_estimate = crate::metrics::estimate_request_prompt_tokens(body);
    state.meter.set_prompt_tokens(meter, prompt_estimate, false);
}

async fn openai_chat(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(mut body): Json<Value>,
) -> Response {
    let requested = body
        .get("model")
        .and_then(Value::as_str)
        .map(str::to_string);
    let resolved = match resolve_model(&state, requested.as_deref()).await {
        Ok(resolved) => resolved,
        Err(error) => return openai_error(StatusCode::NOT_FOUND, &error),
    };
    body["model"] = json!(resolved.model);
    let stream = body.get("stream").and_then(Value::as_bool).unwrap_or(false);
    let client = headers
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("api")
        .to_string();
    let meter = state
        .meter
        .start(&resolved.engine, &resolved.model, "openai", &client, None);
    // Streaming requests get the engine's usage block even when the client did
    // not ask for it: without it the record has no prompt or completion
    // counts, and the overview's context column stays empty for external
    // OpenAI clients. `stream_options` is standard OpenAI behaviour, and the
    // extra usage chunk is one `data` line clients ignore.
    if stream {
        body["stream_options"] = json!({"include_usage": true});
    }
    meter_inputs(&state, &meter, &body);
    let upstream = state
        .http
        .post(format!(
            "http://127.0.0.1:{}/v1/chat/completions",
            resolved.port
        ))
        .json(&body)
        .timeout(Duration::from_secs(900))
        .send()
        .await;
    let response = match upstream {
        Ok(response) => response,
        Err(error) => {
            state
                .meter
                .finish(&meter, 0, 0, 0, None, Some(error.to_string()));
            return openai_error(
                StatusCode::SERVICE_UNAVAILABLE,
                &format!("上游不可用：{error}"),
            );
        }
    };
    let status = response.status();
    if !status.is_success() {
        let text = response.text().await.unwrap_or_default();
        state
            .meter
            .finish(&meter, 0, 0, 0, None, Some(text.clone()));
        return json_response(
            StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY),
            serde_json::from_str(&text).unwrap_or_else(|_| json!({"error": {"message": text}})),
        );
    }
    if !stream {
        let value: Value = match response.json().await {
            Ok(value) => value,
            Err(error) => {
                state
                    .meter
                    .finish(&meter, 0, 0, 0, None, Some(error.to_string()));
                return openai_error(StatusCode::BAD_GATEWAY, &format!("上游响应无效：{error}"));
            }
        };
        let usage = value.get("usage").cloned().unwrap_or(Value::Null);
        state.meter.finish(
            &meter,
            usage
                .get("prompt_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            usage
                .get("completion_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            usage
                .get("prompt_tokens_details")
                .and_then(|details| details.get("cached_tokens"))
                .and_then(Value::as_u64)
                .unwrap_or(0),
            value
                .get("choices")
                .and_then(Value::as_array)
                .and_then(|rows| rows.first())
                .and_then(|row| row.get("finish_reason"))
                .and_then(Value::as_str)
                .map(str::to_string),
            None,
        );
        return json_response(StatusCode::OK, value);
    }

    let meter_state = MeterWalk {
        meter,
        meter_store: state.meter.clone(),
        first_token: None,
        content_tokens: 0,
        usage: UsageWalk::default(),
        finished: false,
    };
    let stream = tee_stream(response.bytes_stream(), meter_state, false);
    sse_response(stream)
}

#[derive(Default, Clone, Copy)]
struct UsageWalk {
    prompt: u64,
    completion: u64,
    cached: u64,
}

struct MeterWalk {
    meter: String,
    meter_store: Arc<crate::metrics::Meter>,
    first_token: Option<f64>,
    content_tokens: u64,
    usage: UsageWalk,
    finished: bool,
}

impl MeterWalk {
    fn observe(&mut self, value: &Value) {
        if let Some(usage) = value.get("usage").filter(|usage| !usage.is_null()) {
            self.usage = UsageWalk {
                prompt: usage
                    .get("prompt_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                completion: usage
                    .get("completion_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                cached: usage
                    .get("prompt_tokens_details")
                    .and_then(|details| details.get("cached_tokens"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
            };
            if self.usage.prompt > 0 {
                self.meter_store
                    .set_prompt_tokens(&self.meter, self.usage.prompt, true);
            }
        }
        if let Some(choices) = value.get("choices").and_then(Value::as_array) {
            for choice in choices {
                if let Some(delta) = choice.get("delta") {
                    let piece = delta.get("content").and_then(Value::as_str).unwrap_or("");
                    let reasoning = delta
                        .get("reasoning_content")
                        .or_else(|| delta.get("reasoning"))
                        .or_else(|| delta.get("thinking"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let mut tool_chars = 0usize;
                    let mut tool_fragments: Vec<&str> = Vec::new();
                    if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
                        for call in calls {
                            if let Some(function) = call.get("function") {
                                if let Some(name) = function.get("name").and_then(Value::as_str) {
                                    if !name.is_empty() {
                                        tool_chars += name.chars().count();
                                        tool_fragments.push(name);
                                    }
                                }
                                if let Some(args) =
                                    function.get("arguments").and_then(Value::as_str)
                                {
                                    if !args.is_empty() {
                                        tool_chars += args.chars().count();
                                        tool_fragments.push(args);
                                    }
                                }
                            }
                        }
                    }
                    if (!piece.is_empty() || !reasoning.is_empty() || !tool_fragments.is_empty())
                        && self.first_token.is_none()
                    {
                        self.first_token = Some(now_seconds());
                        self.meter_store.first_token(&self.meter);
                    }
                    let char_total = piece.chars().count() + reasoning.chars().count() + tool_chars;
                    let tokens = if char_total == 0 {
                        0
                    } else {
                        (char_total as u64).div_ceil(3).max(1)
                    };
                    self.content_tokens = self.content_tokens.saturating_add(tokens);
                    self.meter_store.add_text(&self.meter, piece);
                    self.meter_store.add_text(&self.meter, reasoning);
                    for fragment in tool_fragments {
                        self.meter_store.add_text(&self.meter, fragment);
                    }
                }
            }
        }
    }

    fn finish(&mut self, reason: Option<String>, error: Option<String>) {
        if self.finished {
            return;
        }
        self.finished = true;
        let completion = if self.usage.completion > 0 {
            self.usage.completion
        } else {
            self.content_tokens
        };
        self.meter_store.finish(
            &self.meter,
            self.usage.prompt,
            completion,
            self.usage.cached,
            reason,
            error,
        );
    }
}

impl Drop for MeterWalk {
    fn drop(&mut self) {
        if !self.finished {
            self.finish(None, Some("disconnected".into()));
        }
    }
}

/// Forward the upstream SSE bytes unchanged while feeding the meter. The
/// Anthropic path uses the same walker but consumes the parsed envelopes.
fn tee_stream(
    upstream: impl futures_util::Stream<Item = reqwest::Result<Bytes>> + Send + 'static,
    walk: MeterWalk,
    anthropic: bool,
) -> impl futures_util::Stream<Item = Result<Bytes, Infallible>> + Send + 'static {
    let buffer: Vec<u8> = Vec::new();
    let pending_reason: Option<String> = None;
    stream::unfold(
        (Box::pin(upstream), buffer, walk, anthropic, pending_reason),
        |(mut upstream, mut buffer, mut walk, anthropic, mut pending_reason)| async move {
            match upstream.next().await {
                Some(Ok(bytes)) => {
                    // Chunk boundaries are arbitrary: buffer bytes and decode
                    // only whole lines, or a split CJK/emoji character becomes
                    // U+FFFD and its line fails to parse.
                    buffer.extend_from_slice(&bytes);
                    let mut done = false;
                    while let Some(index) = buffer.iter().position(|byte| *byte == b'\n') {
                        let line = String::from_utf8_lossy(&buffer[..index])
                            .trim_end_matches('\r')
                            .to_string();
                        buffer.drain(..=index);
                        let Some(payload) = line.strip_prefix("data:") else {
                            continue;
                        };
                        let payload = payload.trim();
                        if payload == "[DONE]" {
                            done = true;
                            continue;
                        }
                        if payload.is_empty() {
                            continue;
                        }
                        if let Ok(value) = serde_json::from_str::<Value>(payload) {
                            walk.observe(&value);
                            if let Some(found) = value
                                .get("choices")
                                .and_then(Value::as_array)
                                .and_then(|rows| rows.first())
                                .and_then(|row| row.get("finish_reason"))
                                .and_then(Value::as_str)
                            {
                                pending_reason = Some(found.to_string());
                            }
                        }
                    }
                    if done {
                        walk.finish(pending_reason.take(), None);
                    }
                    let _ = anthropic;
                    Some((
                        Ok(bytes),
                        (upstream, buffer, walk, anthropic, pending_reason),
                    ))
                }
                Some(Err(error)) => {
                    walk.finish(pending_reason.take(), Some(error.to_string()));
                    None
                }
                None => {
                    let tail = String::from_utf8_lossy(&buffer);
                    if let Some(payload) = tail.trim().strip_prefix("data:") {
                        let payload = payload.trim();
                        if !payload.is_empty() && payload != "[DONE]" {
                            if let Ok(value) = serde_json::from_str::<Value>(payload) {
                                walk.observe(&value);
                                if let Some(found) = value
                                    .get("choices")
                                    .and_then(Value::as_array)
                                    .and_then(|rows| rows.first())
                                    .and_then(|row| row.get("finish_reason"))
                                    .and_then(Value::as_str)
                                {
                                    pending_reason = Some(found.to_string());
                                }
                            }
                        }
                    }
                    walk.finish(pending_reason.take(), None);
                    None
                }
            }
        },
    )
}

// MARK: - Anthropic dialect

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
struct AnthropicRequest {
    model: String,
    max_tokens: u64,
    system: Option<Value>,
    messages: Vec<Value>,
    stream: bool,
    temperature: Option<f64>,
    top_p: Option<f64>,
    stop_sequences: Option<Vec<String>>,
    tools: Option<Vec<Value>>,
    tool_choice: Option<Value>,
    thinking: Option<Value>,
}

async fn anthropic_messages(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(raw): Json<Value>,
) -> Response {
    let request: AnthropicRequest = match serde_json::from_value(raw) {
        Ok(request) => request,
        Err(error) => {
            return anthropic_error(
                StatusCode::BAD_REQUEST,
                "invalid_request_error",
                &format!("请求体无效：{error}"),
            )
        }
    };
    if request.model.trim().is_empty() {
        return anthropic_error(
            StatusCode::BAD_REQUEST,
            "invalid_request_error",
            "model 不能为空",
        );
    }
    let resolved = match resolve_model(&state, Some(&request.model)).await {
        Ok(resolved) => resolved,
        Err(error) => return anthropic_error(StatusCode::NOT_FOUND, "not_found_error", &error),
    };
    let (body, tool_names) = anthropic_to_openai(&request, &resolved.model);
    let client = headers
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("anthropic-client")
        .to_string();
    let meter = state.meter.start(
        &resolved.engine,
        &resolved.model,
        "anthropic",
        &client,
        None,
    );
    meter_inputs(&state, &meter, &body);
    let upstream = state
        .http
        .post(format!(
            "http://127.0.0.1:{}/v1/chat/completions",
            resolved.port
        ))
        .json(&body)
        .timeout(Duration::from_secs(900))
        .send()
        .await;
    let response = match upstream {
        Ok(response) => response,
        Err(error) => {
            state
                .meter
                .finish(&meter, 0, 0, 0, None, Some(error.to_string()));
            return anthropic_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "overloaded_error",
                &format!("上游不可用：{error}"),
            );
        }
    };
    if !response.status().is_success() {
        let text = response.text().await.unwrap_or_default();
        state
            .meter
            .finish(&meter, 0, 0, 0, None, Some(text.clone()));
        let status = StatusCode::from_u16(502).unwrap_or(StatusCode::BAD_GATEWAY);
        return anthropic_error(status, "api_error", &text);
    }
    let message_id = format!("msg_{}", uuid::Uuid::new_v4().simple());
    if !request.stream {
        let value: Value = match response.json().await {
            Ok(value) => value,
            Err(error) => {
                state
                    .meter
                    .finish(&meter, 0, 0, 0, None, Some(error.to_string()));
                return anthropic_error(
                    StatusCode::BAD_GATEWAY,
                    "api_error",
                    &format!("上游响应无效：{error}"),
                );
            }
        };
        let usage = value.get("usage").cloned().unwrap_or(Value::Null);
        let prompt = usage
            .get("prompt_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let completion = usage
            .get("completion_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        state.meter.finish(
            &meter,
            prompt,
            completion,
            usage
                .get("prompt_tokens_details")
                .and_then(|details| details.get("cached_tokens"))
                .and_then(Value::as_u64)
                .unwrap_or(0),
            value
                .get("choices")
                .and_then(Value::as_array)
                .and_then(|rows| rows.first())
                .and_then(|row| row.get("finish_reason"))
                .and_then(Value::as_str)
                .map(str::to_string),
            None,
        );
        let mapped = openai_to_anthropic(&value, &request.model, &message_id, &tool_names);
        return json_response(StatusCode::OK, mapped);
    }

    let walk = MeterWalk {
        meter,
        meter_store: state.meter.clone(),
        first_token: None,
        content_tokens: 0,
        usage: UsageWalk::default(),
        finished: false,
    };
    let converter = AnthropicStream::new(
        message_id,
        request.model.clone(),
        tool_names,
        walk,
        request.thinking.is_some(),
    );
    let stream = stream::unfold(
        (
            Box::pin(response.bytes_stream()),
            Vec::<u8>::new(),
            converter,
        ),
        |(mut upstream, mut buffer, mut converter)| async move {
            loop {
                match upstream.next().await {
                    Some(Ok(bytes)) => {
                        // Chunk boundaries are arbitrary: buffer bytes and
                        // decode only whole lines, or a split CJK/emoji
                        // character becomes U+FFFD and its line fails to
                        // parse, leaving a hole in the client-visible stream.
                        buffer.extend_from_slice(&bytes);
                        let mut out: Vec<u8> = Vec::new();
                        while let Some(index) = buffer.iter().position(|byte| *byte == b'\n') {
                            let line = String::from_utf8_lossy(&buffer[..index])
                                .trim_end_matches('\r')
                                .to_string();
                            buffer.drain(..=index);
                            let Some(payload) = line.strip_prefix("data:") else {
                                continue;
                            };
                            let payload = payload.trim();
                            if payload.is_empty() {
                                continue;
                            }
                            if payload == "[DONE]" {
                                continue;
                            }
                            if let Ok(value) = serde_json::from_str::<Value>(payload) {
                                converter.feed(&value, &mut out);
                            }
                        }
                        if out.is_empty() {
                            continue;
                        }
                        return Some((Ok(Bytes::from(out)), (upstream, buffer, converter)));
                    }
                    Some(Err(error)) => {
                        converter.fail(&error.to_string());
                        return Some((
                            Ok(Bytes::from(converter.finish_bytes())),
                            (upstream, buffer, converter),
                        ));
                    }
                    None => {
                        let mut out = converter.finish_bytes();
                        if out.is_empty() {
                            return None;
                        }
                        return Some((
                            Ok(Bytes::from(std::mem::take(&mut out))),
                            (upstream, buffer, converter),
                        ));
                    }
                }
            }
        },
    );
    sse_response(stream)
}

fn anthropic_to_openai(request: &AnthropicRequest, model: &str) -> (Value, Vec<String>) {
    let mut system_text = String::new();
    if let Some(system) = request.system.as_ref() {
        match system {
            Value::String(text) => system_text = text.clone(),
            Value::Array(blocks) => {
                for block in blocks {
                    if let Some(text) = block.get("text").and_then(Value::as_str) {
                        if !system_text.is_empty() {
                            system_text.push_str("\n\n");
                        }
                        system_text.push_str(text);
                    }
                }
            }
            _ => {}
        }
    }
    let mut messages: Vec<Value> = Vec::new();
    if !system_text.is_empty() {
        messages.push(json!({"role": "system", "content": system_text}));
    }
    for message in &request.messages {
        let role = message
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or("user");
        let content = message.get("content").cloned().unwrap_or(Value::Null);
        match content {
            Value::String(text) => messages.push(json!({"role": role, "content": text})),
            Value::Array(blocks) => {
                let mut texts: Vec<String> = Vec::new();
                let mut parts: Vec<Value> = Vec::new();
                let mut tool_calls: Vec<Value> = Vec::new();
                let mut tool_results: Vec<Value> = Vec::new();
                for block in &blocks {
                    match block.get("type").and_then(Value::as_str).unwrap_or("") {
                        "text" => {
                            if let Some(text) = block.get("text").and_then(Value::as_str) {
                                texts.push(text.to_string());
                                parts.push(json!({"type": "text", "text": text}));
                            }
                        }
                        "image" => {
                            if let Some(source) = block.get("source") {
                                if source.get("type").and_then(Value::as_str) == Some("base64") {
                                    let media = source
                                        .get("media_type")
                                        .and_then(Value::as_str)
                                        .unwrap_or("image/png");
                                    let data =
                                        source.get("data").and_then(Value::as_str).unwrap_or("");
                                    parts.push(json!({
                                        "type": "image_url",
                                        "image_url": {"url": format!("data:{media};base64,{data}")}
                                    }));
                                }
                            }
                        }
                        "tool_use" => {
                            let id = block
                                .get("id")
                                .and_then(Value::as_str)
                                .unwrap_or("call")
                                .to_string();
                            let name = block
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let input = block.get("input").cloned().unwrap_or(json!({}));
                            tool_calls.push(json!({
                                "id": id,
                                "type": "function",
                                "function": {"name": name, "arguments": input.to_string()}
                            }));
                        }
                        "tool_result" => {
                            let id = block
                                .get("tool_use_id")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let content = block
                                .get("content")
                                .map(|value| match value {
                                    Value::String(text) => text.clone(),
                                    other => other.to_string(),
                                })
                                .unwrap_or_default();
                            tool_results.push(json!({
                                "role": "tool",
                                "tool_call_id": id,
                                "content": content
                            }));
                        }
                        _ => {}
                    }
                }
                if role == "assistant" && !tool_calls.is_empty() {
                    let mut row = json!({"role": "assistant", "tool_calls": tool_calls});
                    if !texts.is_empty() {
                        row["content"] = json!(texts.join("\n"));
                    }
                    messages.push(row);
                } else if !parts.is_empty() {
                    messages.push(json!({"role": role, "content": parts}));
                } else if !texts.is_empty() {
                    messages.push(json!({"role": role, "content": texts.join("\n")}));
                }
                messages.extend(tool_results);
            }
            _ => {}
        }
    }
    let mut body = json!({
        "model": model,
        "messages": messages,
        "stream": request.stream,
        "temperature": request.temperature.unwrap_or(0.7),
        "top_p": request.top_p.unwrap_or(0.95),
        "max_tokens": request.max_tokens,
    });
    if request.stream {
        body["stream_options"] = json!({"include_usage": true});
    }
    let mut names = Vec::new();
    if let Some(tools) = request.tools.as_ref() {
        let converted: Vec<Value> = tools
            .iter()
            .filter_map(|tool| {
                let name = tool.get("name").and_then(Value::as_str)?;
                names.push(name.to_string());
                Some(json!({
                    "type": "function",
                    "function": {
                        "name": name,
                        "description": tool.get("description").and_then(Value::as_str).unwrap_or(""),
                        "parameters": tool.get("input_schema").cloned().unwrap_or(json!({"type": "object", "properties": {}}))
                    }
                }))
            })
            .collect();
        if !converted.is_empty() {
            body["tools"] = json!(converted);
            body["tool_choice"] = match request
                .tool_choice
                .as_ref()
                .and_then(|choice| choice.get("type"))
                .and_then(Value::as_str)
            {
                Some("any") => json!("required"),
                Some("tool") => {
                    let name = request
                        .tool_choice
                        .as_ref()
                        .and_then(|choice| choice.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    json!({"type": "function", "function": {"name": name}})
                }
                _ => json!("auto"),
            };
        }
    }
    if let Some(stops) = request
        .stop_sequences
        .as_ref()
        .filter(|stops| !stops.is_empty())
    {
        body["stop"] = json!(stops);
    }
    if let Some(thinking) = request.thinking.as_ref() {
        if thinking.get("type").and_then(Value::as_str) == Some("enabled") {
            body["reasoning_effort"] = json!("medium");
        }
    }
    (body, names)
}

fn openai_to_anthropic(value: &Value, model: &str, message_id: &str, tools: &[String]) -> Value {
    let choice = value
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|rows| rows.first())
        .cloned()
        .unwrap_or(Value::Null);
    let message = choice.get("message").cloned().unwrap_or(Value::Null);
    let mut content: Vec<Value> = Vec::new();
    if let Some(reasoning) = message
        .get("reasoning_content")
        .or_else(|| message.get("reasoning"))
        .and_then(Value::as_str)
    {
        if !reasoning.is_empty() {
            content.push(json!({"type": "thinking", "thinking": reasoning}));
        }
    }
    if let Some(text) = message.get("content").and_then(Value::as_str) {
        if !text.is_empty() {
            content.push(json!({"type": "text", "text": text}));
        }
    }
    if let Some(calls) = message.get("tool_calls").and_then(Value::as_array) {
        for call in calls {
            let id = call.get("id").and_then(Value::as_str).unwrap_or("call");
            let function = call.get("function").cloned().unwrap_or(Value::Null);
            let name = function.get("name").and_then(Value::as_str).unwrap_or("");
            let arguments = function
                .get("arguments")
                .and_then(Value::as_str)
                .unwrap_or("{}");
            let input = serde_json::from_str::<Value>(arguments).unwrap_or(json!({}));
            content.push(json!({"type": "tool_use", "id": id, "name": name, "input": input}));
        }
    }
    if content.is_empty() {
        content.push(json!({"type": "text", "text": ""}));
    }
    let usage = value.get("usage").cloned().unwrap_or(Value::Null);
    let stop_reason = match choice.get("finish_reason").and_then(Value::as_str) {
        Some("length") => "max_tokens",
        Some("tool_calls") => "tool_use",
        Some("stop") => "end_turn",
        _ => {
            if content
                .iter()
                .any(|block| block.get("type").and_then(Value::as_str) == Some("tool_use"))
            {
                "tool_use"
            } else {
                "end_turn"
            }
        }
    };
    let _ = tools;
    json!({
        "id": message_id,
        "type": "message",
        "role": "assistant",
        "model": model,
        "content": content,
        "stop_reason": stop_reason,
        "stop_sequence": null,
        "usage": {
            "input_tokens": usage.get("prompt_tokens").and_then(Value::as_u64).unwrap_or(0),
            "output_tokens": usage.get("completion_tokens").and_then(Value::as_u64).unwrap_or(0)
        }
    })
}

struct AnthropicStream {
    id: String,
    model: String,
    tools: Vec<String>,
    walk: MeterWalk,
    started: bool,
    finished: bool,
    index: i64,
    current: Option<BlockKind>,
    thinking_enabled: bool,
    tool_indices: std::collections::BTreeMap<u64, i64>,
    stop_reason: Option<String>,
    output_tokens: u64,
    input_tokens: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockKind {
    Text,
    Thinking,
    Tool,
}

impl AnthropicStream {
    fn new(
        id: String,
        model: String,
        tools: Vec<String>,
        walk: MeterWalk,
        thinking_enabled: bool,
    ) -> Self {
        Self {
            id,
            model,
            tools,
            walk,
            started: false,
            finished: false,
            index: -1,
            current: None,
            thinking_enabled,
            tool_indices: Default::default(),
            stop_reason: None,
            output_tokens: 0,
            input_tokens: 0,
        }
    }

    fn event(out: &mut Vec<u8>, name: &str, data: Value) {
        out.extend_from_slice(format!("event: {name}\ndata: {data}\n\n").as_bytes());
    }

    fn start(&mut self, out: &mut Vec<u8>) {
        if self.started {
            return;
        }
        self.started = true;
        let message = json!({
            "id": self.id,
            "type": "message",
            "role": "assistant",
            "model": self.model,
            "content": [],
            "stop_reason": null,
            "stop_sequence": null,
            "usage": {"input_tokens": 0, "output_tokens": 0}
        });
        Self::event(
            out,
            "message_start",
            json!({"type": "message_start", "message": message}),
        );
    }

    fn ensure_block(&mut self, kind: BlockKind, out: &mut Vec<u8>) {
        if self.current == Some(kind) {
            return;
        }
        if self.current.is_some() {
            Self::event(
                out,
                "content_block_stop",
                json!({"type": "content_block_stop", "index": self.index}),
            );
        }
        self.index += 1;
        self.current = Some(kind);
        let block = match kind {
            BlockKind::Text => json!({"type": "text", "text": ""}),
            BlockKind::Thinking => json!({"type": "thinking", "thinking": ""}),
            BlockKind::Tool => json!({"type": "tool_use", "id": "", "name": "", "input": {}}),
        };
        Self::event(
            out,
            "content_block_start",
            json!({"type": "content_block_start", "index": self.index, "content_block": block}),
        );
    }

    fn feed(&mut self, value: &Value, out: &mut Vec<u8>) {
        self.start(out);
        self.walk.observe(value);
        if let Some(usage) = value.get("usage").filter(|usage| !usage.is_null()) {
            self.input_tokens = usage
                .get("prompt_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(self.input_tokens);
            self.output_tokens = usage
                .get("completion_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(self.output_tokens);
        }
        let Some(choices) = value.get("choices").and_then(Value::as_array) else {
            return;
        };
        let Some(choice) = choices.first() else {
            return;
        };
        if let Some(delta) = choice.get("delta") {
            let reasoning = delta
                .get("reasoning_content")
                .or_else(|| delta.get("reasoning"))
                .or_else(|| delta.get("thinking"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if !reasoning.is_empty() && self.thinking_enabled {
                self.ensure_block(BlockKind::Thinking, out);
                Self::event(
                    out,
                    "content_block_delta",
                    json!({
                        "type": "content_block_delta",
                        "index": self.index,
                        "delta": {"type": "thinking_delta", "thinking": reasoning}
                    }),
                );
            }
            let text = delta.get("content").and_then(Value::as_str).unwrap_or("");
            if !text.is_empty() {
                self.ensure_block(BlockKind::Text, out);
                Self::event(
                    out,
                    "content_block_delta",
                    json!({
                        "type": "content_block_delta",
                        "index": self.index,
                        "delta": {"type": "text_delta", "text": text}
                    }),
                );
            }
            if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
                for call in calls {
                    let call_index = call.get("index").and_then(Value::as_u64).unwrap_or(0);
                    let id = call.get("id").and_then(Value::as_str).unwrap_or("");
                    let function = call.get("function").cloned().unwrap_or(Value::Null);
                    let name = function.get("name").and_then(Value::as_str).unwrap_or("");
                    let arguments = function
                        .get("arguments")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if !self.tool_indices.contains_key(&call_index) {
                        if self.current.is_some() {
                            Self::event(
                                out,
                                "content_block_stop",
                                json!({"type": "content_block_stop", "index": self.index}),
                            );
                        }
                        self.index += 1;
                        self.tool_indices.insert(call_index, self.index);
                        Self::event(
                            out,
                            "content_block_start",
                            json!({
                                "type": "content_block_start",
                                "index": self.index,
                                "content_block": {
                                    "type": "tool_use",
                                    "id": if id.is_empty() { format!("toolu_{}", self.index) } else { id.to_string() },
                                    "name": name,
                                    "input": {}
                                }
                            }),
                        );
                        self.current = Some(BlockKind::Tool);
                    }
                    let block_index = *self.tool_indices.get(&call_index).unwrap_or(&self.index);
                    if !arguments.is_empty() {
                        Self::event(
                            out,
                            "content_block_delta",
                            json!({
                                "type": "content_block_delta",
                                "index": block_index,
                                "delta": {"type": "input_json_delta", "partial_json": arguments}
                            }),
                        );
                    }
                }
            }
        }
        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
            self.stop_reason = Some(
                match reason {
                    "length" => "max_tokens",
                    "tool_calls" => "tool_use",
                    "stop" => "end_turn",
                    other => other,
                }
                .to_string(),
            );
        }
        let _ = &self.tools;
    }

    fn finish_bytes(&mut self) -> Vec<u8> {
        if self.finished {
            return Vec::new();
        }
        self.finished = true;
        let mut out = Vec::new();
        self.start(&mut out);
        if self.current.is_some() {
            Self::event(
                &mut out,
                "content_block_stop",
                json!({"type": "content_block_stop", "index": self.index}),
            );
        }
        let stop_reason = self.stop_reason.clone().unwrap_or_else(|| {
            if self.tool_indices.is_empty() {
                "end_turn".into()
            } else {
                "tool_use".into()
            }
        });
        Self::event(
            &mut out,
            "message_delta",
            json!({
                "type": "message_delta",
                "delta": {"stop_reason": stop_reason, "stop_sequence": null},
                "usage": {"output_tokens": self.output_tokens.max(self.walk.content_tokens)}
            }),
        );
        Self::event(&mut out, "message_stop", json!({"type": "message_stop"}));
        self.walk.finish(Some(stop_reason), None);
        out
    }

    fn fail(&mut self, message: &str) {
        self.walk.finish(None, Some(message.to_string()));
    }
}

async fn count_tokens(Json(body): Json<Value>) -> Response {
    let text = body.to_string();
    let estimate = (text.chars().count() as u64).div_ceil(4).max(1);
    json_response(StatusCode::OK, json!({"input_tokens": estimate}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anthropic_request_becomes_openai_messages() {
        let raw = json!({
            "model": "fake-model",
            "max_tokens": 32,
            "system": "be terse",
            "messages": [
                {"role": "user", "content": [
                    {"type": "text", "text": "look"},
                    {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AAA"}}
                ]}
            ],
            "tools": [{"name": "fs.read", "description": "read", "input_schema": {"type": "object"}}]
        });
        let request: AnthropicRequest = serde_json::from_value(raw).unwrap();
        let (body, names) = anthropic_to_openai(&request, "fake-model");
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][0]["content"], "be terse");
        let parts = body["messages"][1]["content"].as_array().unwrap();
        assert_eq!(parts[0]["type"], "text");
        assert_eq!(parts[1]["type"], "image_url");
        assert_eq!(names, vec!["fs.read"]);
        assert_eq!(body["tools"][0]["function"]["name"], "fs.read");
        assert_eq!(body["max_tokens"], 32);
    }

    #[test]
    fn openai_tool_call_becomes_anthropic_tool_use() {
        let openai = json!({
            "choices": [{
                "finish_reason": "tool_calls",
                "message": {
                    "content": null,
                    "tool_calls": [{
                        "id": "call_1",
                        "function": {"name": "fs.read", "arguments": "{\"path\":\"a.txt\"}"}
                    }]
                }
            }],
            "usage": {"prompt_tokens": 5, "completion_tokens": 7}
        });
        let mapped = openai_to_anthropic(&openai, "fake-model", "msg_test", &[]);
        assert_eq!(mapped["stop_reason"], "tool_use");
        let block = &mapped["content"][0];
        assert_eq!(block["type"], "tool_use");
        assert_eq!(block["name"], "fs.read");
        assert_eq!(block["input"]["path"], "a.txt");
        assert_eq!(mapped["usage"]["input_tokens"], 5);
        assert_eq!(mapped["usage"]["output_tokens"], 7);
    }

    #[tokio::test]
    async fn tee_stream_waits_for_trailing_usage_chunk_after_finish_reason() {
        let dir =
            std::env::temp_dir().join(format!("flashcat-gateway-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let paths = crate::paths::Paths {
            home: dir.clone(),
            support: dir.join("support"),
            logs: dir.join("logs"),
        };
        let meter_store = crate::metrics::Meter::new(&paths);
        let meter_id = meter_store.start("splash", "test-model", "openai", "test", None);
        let walk = MeterWalk {
            meter: meter_id.clone(),
            meter_store: meter_store.clone(),
            first_token: None,
            content_tokens: 0,
            usage: UsageWalk::default(),
            finished: false,
        };
        let chunks: Vec<reqwest::Result<Bytes>> = vec![
            Ok(Bytes::from(
                "data: {\"choices\":[{\"delta\":{\"content\":\"你好\"}}]}\n\n",
            )),
            Ok(Bytes::from(
                "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
            )),
            Ok(Bytes::from(
                "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":321,\"completion_tokens\":45,\"prompt_tokens_details\":{\"cached_tokens\":100}}}\n\n",
            )),
            Ok(Bytes::from("data: [DONE]\n\n")),
        ];
        let mut out = Box::pin(tee_stream(stream::iter(chunks), walk, false));
        while let Some(item) = out.next().await {
            assert!(item.is_ok());
        }
        let snap = meter_store.snapshot();
        assert!(snap.active.is_empty());
        let record = snap.recent.first().expect("recorded request");
        assert_eq!(record.prompt_tokens, 321);
        assert_eq!(record.completion_tokens, 45);
        assert_eq!(record.cached_tokens, 100);
        assert_eq!(record.finish_reason.as_deref(), Some("stop"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn meter_walk_observes_tool_call_deltas_as_first_token_and_tokens() {
        let dir =
            std::env::temp_dir().join(format!("flashcat-gateway-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let paths = crate::paths::Paths {
            home: dir.clone(),
            support: dir.join("support"),
            logs: dir.join("logs"),
        };
        let meter_store = crate::metrics::Meter::new(&paths);
        let meter_id = meter_store.start("splash", "test-model", "openai", "test", None);
        let mut walk = MeterWalk {
            meter: meter_id.clone(),
            meter_store: meter_store.clone(),
            first_token: None,
            content_tokens: 0,
            usage: UsageWalk::default(),
            finished: false,
        };
        walk.observe(&json!({
            "choices": [{
                "delta": {
                    "tool_calls": [{
                        "index": 0,
                        "function": {"name": "read_file", "arguments": "{\"path\":\"src/main.rs\"}"}
                    }]
                }
            }]
        }));
        assert!(walk.first_token.is_some());
        assert!(walk.content_tokens > 0);
        let snap = meter_store.snapshot();
        assert_eq!(snap.active.len(), 1);
        assert!(snap.active[0].first_token_seconds.is_some());
        assert!(snap.active[0].tokens > 0);
        walk.finish(Some("tool_calls".into()), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
