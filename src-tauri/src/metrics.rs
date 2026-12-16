// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};

use crate::logs::now_seconds;
use crate::paths::Paths;

const LIVE_WINDOW_SECONDS: f64 = 1.0;
const LIVE_MIN_ELAPSED_SECONDS: f64 = 0.35;
const LIVE_HOLD_SECONDS: f64 = 0.8;
const LIVE_STALE_SECONDS: f64 = 1.5;

/// One in-flight request as the engine's status endpoint sees it: phase,
/// prompt tokens owed, how many are already processed, and generated tokens.
/// Splash names these per request; other engines do not.
#[derive(Debug, Clone, Default)]
pub struct EngineRequestRow {
    pub phase: Option<String>,
    pub prompt_tokens: u64,
    pub prompt_processed: Option<u64>,
    pub generated_tokens: Option<u64>,
}

/// Estimate fractional token count for a streaming delta, matching the native
/// `TokenEstimator` weights so tiny SSE chunks still contribute smoothly.
pub fn estimate_fractional_tokens(text: &str) -> f64 {
    if text.is_empty() {
        return 0.0;
    }
    let mut weighted = 0.0;
    for ch in text.chars() {
        let code = ch as u32;
        let is_wide = matches!(
            code,
            0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF
        );
        weighted += if is_wide { 1.0 } else { 0.25 };
    }
    weighted
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestRecord {
    pub id: String,
    pub at: f64,
    pub model: String,
    pub engine: String,
    pub protocol: String,
    pub client: String,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub cached_tokens: u64,
    pub first_token_ms: Option<f64>,
    pub duration_ms: f64,
    pub decode_tps: Option<f64>,
    pub finish_reason: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RateSample {
    pub at: f64,
    pub tps: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveProgress {
    pub id: String,
    pub model: String,
    pub engine: String,
    pub protocol: String,
    /// The conversation this request belongs to, when it came from one. Lets
    /// the overview group in-flight work by session.
    pub thread_id: Option<String>,
    pub started_at: f64,
    pub engine_phase: Option<String>,
    pub tokens: u64,
    pub elapsed: f64,
    pub first_token_seconds: Option<f64>,
    pub tps: Option<f64>,
    /// Total prompt size this request must prefill: the engine's count when it
    /// reported one, an estimate otherwise. `None` until either exists, so a
    /// progress bar can say "unknown" instead of guessing.
    pub prompt_tokens: Option<u64>,
    /// True when `prompt_tokens` is a caller-side estimate, so the bar can be
    /// drawn as approximate rather than exact.
    pub prompt_estimated: bool,
    /// Prompt tokens already processed, only when the engine reports it.
    pub prompt_processed: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UsageDay {
    pub requests: u64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UsageSummary {
    pub days: BTreeMap<String, UsageDay>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricsSnapshot {
    pub recent: Vec<RequestRecord>,
    pub samples: Vec<RateSample>,
    pub active: Vec<ActiveProgress>,
    pub usage: UsageSummary,
    pub live_tps: f64,
}

struct Active {
    id: String,
    model: String,
    engine: String,
    protocol: String,
    client: String,
    thread_id: Option<String>,
    started: f64,
    first_token: Option<f64>,
    last_token: Option<f64>,
    tokens: u64,
    fractional_tokens: f64,
    arrivals: VecDeque<(f64, f64)>,
    /// Prompt size of this request: the engine's count when it reported one,
    /// the caller's estimate otherwise.
    prompt_tokens: Option<u64>,
    /// Prompt tokens already processed, from the engine's status endpoint.
    prompt_processed: Option<u64>,
    /// The prompt count came from the caller's estimate rather than the
    /// engine, so the overview can mark the bar as approximate.
    prompt_estimated: bool,
    /// Current phase reported by the engine status endpoint (`prefill`/`decode`).
    engine_phase: Option<String>,
    /// Output tokens generated so far as reported by the engine status endpoint.
    engine_generated_tokens: Option<u64>,
}

struct Inner {
    active: HashMap<String, Active>,
    recent: VecDeque<RequestRecord>,
    samples: VecDeque<RateSample>,
    usage: UsageSummary,
    smoothed_sample_tps: f64,
}

pub struct Meter {
    inner: Mutex<Inner>,
    usage_path: PathBuf,
}

impl Meter {
    pub fn new(paths: &Paths) -> Arc<Self> {
        let usage_path = paths.support.join("usage-summary.json");
        let usage = std::fs::read_to_string(&usage_path)
            .ok()
            .and_then(|text| serde_json::from_str::<UsageSummary>(&text).ok())
            .unwrap_or_default();
        Arc::new(Self {
            inner: Mutex::new(Inner {
                active: HashMap::new(),
                recent: VecDeque::new(),
                samples: VecDeque::new(),
                usage,
                smoothed_sample_tps: 0.0,
            }),
            usage_path,
        })
    }

    pub fn start(
        &self,
        engine: &str,
        model: &str,
        protocol: &str,
        client: &str,
        thread_id: Option<&str>,
    ) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        let now = now_seconds();
        self.inner.lock().active.insert(
            id.clone(),
            Active {
                id: id.clone(),
                model: model.to_string(),
                engine: engine.to_string(),
                protocol: protocol.to_string(),
                client: client.to_string(),
                thread_id: thread_id.map(str::to_string),
                started: now,
                first_token: None,
                last_token: None,
                tokens: 0,
                fractional_tokens: 0.0,
                arrivals: VecDeque::new(),
                prompt_tokens: None,
                prompt_processed: None,
                prompt_estimated: false,
                engine_phase: None,
                engine_generated_tokens: None,
            },
        );
        id
    }

    /// The prompt size of a request, so the prefill bar has a denominator
    /// before the engine counts its own. `engine_reported` marks the exact
    /// count from the engine's usage block; a caller's estimate is marked
    /// approximate and is overwritten by the first exact one.
    pub fn set_prompt_tokens(&self, id: &str, tokens: u64, engine_reported: bool) {
        if tokens == 0 {
            return;
        }
        let mut inner = self.inner.lock();
        if let Some(active) = inner.active.get_mut(id) {
            if engine_reported || active.prompt_tokens.is_none() {
                active.prompt_tokens = Some(tokens);
                active.prompt_estimated = !engine_reported;
            }
        }
    }

    /// Fold one engine-status request row into a still-active request of that
    /// engine. Delegates to `sync_engine_rows`.
    #[cfg(test)]
    pub fn sync_engine(&self, engine: &str, row: EngineRequestRow) {
        self.sync_engine_rows(engine, &[row]);
    }

    /// Fold engine-status request rows into still-active requests of that
    /// engine, paired by arrival order. Engines that name their in-flight
    /// requests (splash) report exact prompt totals, processed counts, phase,
    /// and generated token counts; the meter's estimates lose to those.
    pub fn sync_engine_rows(&self, engine: &str, rows: &[EngineRequestRow]) {
        if rows.is_empty() {
            return;
        }
        let mut inner = self.inner.lock();
        let mut active_ids: Vec<(f64, String)> = inner
            .active
            .values()
            .filter(|active| active.engine == engine)
            .map(|active| (active.started, active.id.clone()))
            .collect();
        active_ids.sort_by(|left, right| left.0.total_cmp(&right.0));
        for ((_, id), row) in active_ids.into_iter().zip(rows.iter()) {
            let Some(active) = inner.active.get_mut(&id) else {
                continue;
            };
            if row.prompt_tokens > 0 {
                active.prompt_tokens = Some(row.prompt_tokens);
                active.prompt_estimated = false;
            }
            if let Some(processed) = row.prompt_processed {
                active.prompt_processed = Some(
                    active
                        .prompt_tokens
                        .map(|total| processed.min(total))
                        .unwrap_or(processed),
                );
            }
            if row.phase.is_some() {
                active.engine_phase = row.phase.clone();
            }
            if row.generated_tokens.is_some() {
                active.engine_generated_tokens = row.generated_tokens;
            }
        }
    }

    pub fn first_token(&self, id: &str) {
        let mut inner = self.inner.lock();
        if let Some(active) = inner.active.get_mut(id) {
            if active.first_token.is_none() {
                active.first_token = Some(now_seconds());
            }
        }
    }

    pub fn add_text(&self, id: &str, text: &str) {
        let tokens = estimate_fractional_tokens(text);
        if tokens > 0.0 {
            self.add_fractional_tokens(id, tokens);
        }
    }

    pub fn add_fractional_tokens(&self, id: &str, tokens: f64) {
        if tokens <= 0.0 {
            return;
        }
        let now = now_seconds();
        let mut inner = self.inner.lock();
        if let Some(active) = inner.active.get_mut(id) {
            active.first_token.get_or_insert(now);
            active.last_token = Some(now);
            active.fractional_tokens += tokens;
            active.tokens = active.fractional_tokens.ceil() as u64;
            active.arrivals.push_back((now, tokens));
            let cutoff = now - 2.0;
            while let Some(&(at, _)) = active.arrivals.front() {
                if at < cutoff {
                    active.arrivals.pop_front();
                } else {
                    break;
                }
            }
        }
    }

    pub fn finish(
        &self,
        id: &str,
        prompt_tokens: u64,
        completion_tokens: u64,
        cached_tokens: u64,
        finish_reason: Option<String>,
        error: Option<String>,
    ) -> Option<RequestRecord> {
        let now = now_seconds();
        let mut inner = self.inner.lock();
        let active = inner.active.remove(id)?;
        let completion = if completion_tokens > 0 {
            completion_tokens
        } else {
            active.tokens
        };
        let decode_seconds = active
            .first_token
            .map(|first| (now - first).max(0.0))
            .unwrap_or((now - active.started).max(0.0));
        let decode_tps = if completion > 0 && decode_seconds > 0.05 {
            Some(completion as f64 / decode_seconds)
        } else {
            None
        };
        let record = RequestRecord {
            id: active.id.clone(),
            at: active.started,
            model: active.model.clone(),
            engine: active.engine.clone(),
            protocol: active.protocol.clone(),
            client: active.client.clone(),
            prompt_tokens,
            completion_tokens: completion,
            cached_tokens,
            first_token_ms: active
                .first_token
                .map(|first| (first - active.started).max(0.0) * 1000.0),
            duration_ms: (now - active.started).max(0.0) * 1000.0,
            decode_tps,
            finish_reason,
            error,
        };
        inner.recent.push_front(record.clone());
        while inner.recent.len() > 100 {
            inner.recent.pop_back();
        }
        if record.error.is_none() {
            let date = chrono::Local::now().format("%Y-%m-%d").to_string();
            let day = inner.usage.days.entry(date).or_default();
            day.requests += 1;
            day.prompt_tokens = day.prompt_tokens.saturating_add(record.prompt_tokens);
            day.completion_tokens = day
                .completion_tokens
                .saturating_add(record.completion_tokens);
        }
        let usage = inner.usage.clone();
        drop(inner);
        if let Err(error) = self.save_usage(&usage) {
            eprintln!("usage-summary.json 保存失败：{error}");
        }
        Some(record)
    }

    pub fn snapshot(&self) -> MetricsSnapshot {
        let now = now_seconds();
        let inner = self.inner.lock();
        let mut active: Vec<ActiveProgress> = inner
            .active
            .values()
            .map(|active| {
                let elapsed = (now - active.started).max(0.0);
                let tps = live_window_rate(active, now);
                let tokens = match active.engine_generated_tokens {
                    Some(n) if n > 0 => n,
                    _ if active.engine_phase.as_deref() == Some("prefill")
                        && active.first_token.is_none() =>
                    {
                        0
                    }
                    _ => active.tokens,
                };
                ActiveProgress {
                    id: active.id.clone(),
                    model: active.model.clone(),
                    engine: active.engine.clone(),
                    protocol: active.protocol.clone(),
                    thread_id: active.thread_id.clone(),
                    started_at: active.started,
                    engine_phase: active.engine_phase.clone(),
                    tokens,
                    elapsed,
                    first_token_seconds: active
                        .first_token
                        .map(|first| (first - active.started).max(0.0)),
                    tps,
                    prompt_tokens: active.prompt_tokens,
                    prompt_estimated: active.prompt_estimated,
                    prompt_processed: active.prompt_processed,
                }
            })
            .collect();
        active.sort_by(|left, right| left.started_at.total_cmp(&right.started_at));
        let live_tps = active.iter().filter_map(|item| item.tps).sum();
        MetricsSnapshot {
            recent: inner.recent.iter().cloned().collect(),
            samples: inner.samples.iter().cloned().collect(),
            active,
            usage: inner.usage.clone(),
            live_tps,
        }
    }

    fn live_summary(&self) -> (f64, usize) {
        let now = now_seconds();
        let inner = self.inner.lock();
        let active_count = inner.active.len();
        let live_tps: f64 = inner
            .active
            .values()
            .filter_map(|active| live_window_rate(active, now))
            .sum();
        (live_tps, active_count)
    }

    /// Wall-clock sampler for the overview's 60-second curve and live topbar
    /// decode rate notifications. Measures aggregate active requests; quiet
    /// periods decay to zero and stop emitting once idle.
    pub fn spawn_sampler(self: Arc<Self>, app: AppHandle) {
        tauri::async_runtime::spawn(async move {
            let mut last_active = false;
            loop {
                // Fast only while requests are in flight. An idle app does not
                // need five wakeups a second just to keep sampling zeros.
                let interval = if last_active { 200 } else { 1000 };
                tokio::time::sleep(std::time::Duration::from_millis(interval)).await;
                self.sample();
                let (live_tps, active_count) = self.live_summary();
                let is_active = live_tps > 0.05;
                if is_active || last_active {
                    let _ = app.emit(
                        "metrics://live",
                        json!({
                            "liveTps": if is_active { live_tps } else { 0.0 },
                            "active": active_count,
                        }),
                    );
                }
                last_active = is_active || active_count > 0;
            }
        });
    }

    fn sample(&self) {
        let now = now_seconds();
        let mut inner = self.inner.lock();
        let raw: f64 = inner
            .active
            .values()
            .filter_map(|active| live_window_rate(active, now))
            .sum();
        if raw > 0.05 {
            inner.smoothed_sample_tps = if inner.smoothed_sample_tps <= 0.05 {
                raw
            } else {
                inner.smoothed_sample_tps * 0.65 + raw * 0.35
            };
        } else {
            inner.smoothed_sample_tps *= 0.45;
            if inner.smoothed_sample_tps < 0.1 {
                inner.smoothed_sample_tps = 0.0;
            }
        }
        let tps = inner.smoothed_sample_tps;
        inner.samples.push_back(RateSample { at: now, tps });
        while let Some(front) = inner.samples.front() {
            if now - front.at > 60.0 {
                inner.samples.pop_front();
            } else {
                break;
            }
        }
        while inner.samples.len() > 260 {
            inner.samples.pop_front();
        }
    }

    fn save_usage(&self, usage: &UsageSummary) -> Result<(), String> {
        if let Some(parent) = self.usage_path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let text = serde_json::to_string_pretty(usage).map_err(|error| error.to_string())?;
        // A crash mid-write would leave a truncated file that `Meter::new`
        // silently resets to empty, so replace the file atomically. Requests
        // finish on their own threads, so each write gets its own temp file.
        let temporary = self
            .usage_path
            .with_extension(format!("{}.tmp", uuid::Uuid::new_v4().simple()));
        std::fs::write(&temporary, text).map_err(|error| error.to_string())?;
        std::fs::rename(&temporary, &self.usage_path).map_err(|error| error.to_string())
    }
}

/// Rough token count of a serialized prompt, for the prefill bar's
/// denominator before the engine reports its own. Wide (CJK) characters count
/// as one token, the rest as a quarter, mirroring `estimate_fractional_tokens`
/// so the two estimates never disagree about what a token is.
/// Image blocks and `data:image/` URLs count as a flat 256 tokens instead of
/// measuring raw base64 payloads.
#[cfg(test)]
pub fn estimate_message_tokens(serialized: &Value) -> u64 {
    if serialized.is_null() {
        return 0;
    }
    let weighted = estimate_prompt_value(serialized);
    (weighted.ceil() as u64).max(1)
}

/// Estimate prompt tokens from a full chat-completions request body by walking
/// `system`, `messages`, and `tools` while skipping plumbing keys (`model`,
/// `max_tokens`, `temperature`, `stream`, `stream_options`) and base64 image
/// blobs.
pub fn estimate_request_prompt_tokens(body: &Value) -> u64 {
    let weighted = if let Some(map) = body.as_object() {
        let mut sum = 0.0;
        for key in ["system", "messages", "tools"] {
            if let Some(value) = map.get(key) {
                sum += estimate_prompt_value(value);
            }
        }
        sum
    } else {
        estimate_prompt_value(body)
    };
    weighted.ceil() as u64
}

fn estimate_prompt_value(value: &Value) -> f64 {
    match value {
        Value::Null | Value::Bool(_) | Value::Number(_) => 0.0,
        Value::String(text) => {
            if text.starts_with("data:image/") {
                256.0
            } else {
                estimate_fractional_tokens(text)
            }
        }
        Value::Array(items) => items.iter().map(estimate_prompt_value).sum(),
        Value::Object(map) => {
            let block_type = map.get("type").and_then(Value::as_str);
            if matches!(block_type, Some("image_url") | Some("image"))
                || map.contains_key("image_url")
            {
                return 256.0;
            }
            if map.contains_key("role") {
                let mut sum = 4.0;
                for key in [
                    "content",
                    "text",
                    "thinking",
                    "reasoning",
                    "reasoning_content",
                    "name",
                    "description",
                    "arguments",
                    "parameters",
                    "input_schema",
                    "function",
                    "tool_calls",
                ] {
                    if let Some(field) = map.get(key) {
                        sum += estimate_prompt_value(field);
                    }
                }
                sum
            } else {
                map.values().map(estimate_prompt_value).sum()
            }
        }
    }
}

fn live_window_rate(active: &Active, now: f64) -> Option<f64> {
    let first = active.first_token?;
    let last = active.last_token?;
    if active.arrivals.is_empty() || now - first < 0.05 {
        return None;
    }
    let tail = (now - last).max(0.0);
    if tail >= LIVE_STALE_SECONDS {
        return None;
    }
    let cutoff = last - LIVE_WINDOW_SECONDS;
    let sum: f64 = active
        .arrivals
        .iter()
        .filter(|&&(at, _)| at > cutoff && at <= last)
        .map(|&(_, tokens)| tokens)
        .sum();
    if sum <= 0.0 {
        return None;
    }
    let span = (last - first)
        .max(0.0)
        .clamp(LIVE_MIN_ELAPSED_SECONDS, LIVE_WINDOW_SECONDS);
    let held = sum / span;
    if tail <= LIVE_HOLD_SECONDS {
        return Some(held);
    }
    let fade =
        ((LIVE_STALE_SECONDS - tail) / (LIVE_STALE_SECONDS - LIVE_HOLD_SECONDS)).clamp(0.0, 1.0);
    let decayed = held * fade;
    if decayed > 0.01 {
        Some(decayed)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_active(first: f64, points: &[(f64, f64)]) -> Active {
        let mut arrivals = VecDeque::new();
        let mut total = 0.0;
        let mut last = None;
        for &(at, tokens) in points {
            arrivals.push_back((at, tokens));
            total += tokens;
            last = Some(at);
        }
        Active {
            id: "turn-1".into(),
            model: "test-model".into(),
            engine: "splash".into(),
            protocol: "chat".into(),
            client: "MINA".into(),
            thread_id: None,
            started: first - 0.1,
            first_token: Some(first),
            last_token: last,
            tokens: total.ceil() as u64,
            fractional_tokens: total,
            arrivals,
            prompt_tokens: None,
            prompt_estimated: false,
            prompt_processed: None,
            engine_phase: None,
            engine_generated_tokens: None,
        }
    }

    #[test]
    fn fractional_tokens_weights_cjk_and_ascii() {
        assert!((estimate_fractional_tokens("") - 0.0).abs() < 1e-6);
        assert!((estimate_fractional_tokens("abcd") - 1.0).abs() < 1e-6);
        assert!((estimate_fractional_tokens("你好") - 2.0).abs() < 1e-6);
        assert!((estimate_fractional_tokens("a你") - 1.25).abs() < 1e-6);
    }

    #[test]
    fn live_window_rate_steady_hold_and_stale() {
        let points: Vec<(f64, f64)> = (0..=10).map(|i| (10.0 + i as f64 * 0.1, 5.0)).collect();
        let active = sample_active(10.0, &points);

        // Inside hold window (tail = 0.2s <= 0.8s): 10 chunks in (10.0, 11.0] = 50 tok / 1.0s
        let steady = live_window_rate(&active, 11.2).expect("steady rate");
        assert!((steady - 50.0).abs() < 1e-6);

        // Ramp-up clamp: very small span uses LIVE_MIN_ELAPSED_SECONDS = 0.35s
        let early = sample_active(10.0, &[(10.0, 3.5), (10.1, 3.5)]);
        let early_rate = live_window_rate(&early, 10.15).expect("early rate");
        assert!((early_rate - (7.0 / 0.35)).abs() < 1e-6);

        // Decaying tail at 1.15s (halfway between 0.8s and 1.5s)
        let fading = live_window_rate(&active, 12.15).expect("fading rate");
        assert!((fading - 25.0).abs() < 1e-4);

        // Stale pause >= 1.5s returns None
        assert!(live_window_rate(&active, 12.5).is_none());
    }

    #[test]
    fn prompt_estimate_counts_wide_characters_as_tokens() {
        // The estimator sees serialized JSON, so a CJK prompt carries both the
        // text and the envelope's quoting; what matters is that wide chars are
        // weighted and the result is a sane denominator, not an exact count.
        let body = json!({"messages": [{"role": "user", "content": "你好世界"}]});
        let estimate = estimate_message_tokens(&body);
        assert!(
            estimate >= 4,
            "four CJK characters must count as at least four tokens"
        );
        assert!(estimate < 60, "the envelope must not inflate the estimate");
        // An empty conversation still carries the envelope's own characters,
        // which the estimator counts — small, but never zero.
        assert!(estimate_message_tokens(&json!({"messages": []})) >= 1);
    }

    #[test]
    fn engine_sync_overrides_the_estimate_with_exact_counts() {
        let meter = Meter::new(&test_paths());
        let id = meter.start("splash", "test-model", "chat", "MINA", Some("thread-1"));
        meter.set_prompt_tokens(&id, 100, false);

        meter.sync_engine(
            "splash",
            EngineRequestRow {
                phase: Some("prefill".into()),
                prompt_tokens: 131_886,
                prompt_processed: Some(54_322),
                generated_tokens: Some(0),
            },
        );

        let snapshot = meter.snapshot();
        let row = snapshot
            .active
            .iter()
            .find(|row| row.id == id)
            .expect("active");
        assert_eq!(row.prompt_tokens, Some(131_886));
        assert!(!row.prompt_estimated);
        assert_eq!(row.prompt_processed, Some(54_322));
        assert_eq!(row.engine_phase.as_deref(), Some("prefill"));
        assert_eq!(row.tokens, 0);
        assert_eq!(row.thread_id.as_deref(), Some("thread-1"));
    }

    #[test]
    fn engine_sync_ignores_other_engines_and_empty_rows() {
        let meter = Meter::new(&test_paths());
        let id = meter.start("omlx", "test-model", "chat", "MINA", None);
        meter.set_prompt_tokens(&id, 100, false);

        meter.sync_engine(
            "splash",
            EngineRequestRow {
                phase: Some("decode".into()),
                prompt_tokens: 999,
                prompt_processed: Some(999),
                generated_tokens: Some(42),
            },
        );

        let snapshot = meter.snapshot();
        let row = snapshot
            .active
            .iter()
            .find(|row| row.id == id)
            .expect("active");
        assert_eq!(row.prompt_tokens, Some(100));
        assert!(row.prompt_estimated);
        assert_eq!(row.prompt_processed, None);
        assert_eq!(row.engine_phase, None);
        assert_eq!(row.tokens, 0);
    }

    #[test]
    fn sampler_stays_smooth_and_keeps_rate_when_one_concurrent_request_finishes() {
        let meter = Meter::new(&test_paths());
        let now = now_seconds();
        {
            let mut inner = meter.inner.lock();
            let points_a: Vec<(f64, f64)> =
                (0..=8).map(|i| (now - 0.8 + i as f64 * 0.1, 4.0)).collect();
            let points_b: Vec<(f64, f64)> =
                (0..=8).map(|i| (now - 0.8 + i as f64 * 0.1, 6.0)).collect();
            let mut a = sample_active(now - 0.8, &points_a);
            a.id = "turn-a".into();
            let mut b = sample_active(now - 0.8, &points_b);
            b.id = "turn-b".into();
            inner.active.insert(a.id.clone(), a);
            inner.active.insert(b.id.clone(), b);
        }

        meter.sample();
        let first_tps = meter.snapshot().samples.last().expect("sample 1").tps;
        assert!(
            first_tps > 50.0,
            "expected combined rate > 50, got {first_tps}"
        );

        // Finish request A while request B keeps streaming; the sampler must
        // stay smooth and positive rather than dropping to zero.
        let _ = meter.finish("turn-a", 10, 36, 0, Some("stop".into()), None);
        meter.sample();
        let second_tps = meter.snapshot().samples.last().expect("sample 2").tps;
        assert!(
            second_tps > 30.0 && second_tps < first_tps,
            "expected smooth positive transition after finish, got first={first_tps}, second={second_tps}"
        );
    }

    #[test]
    fn sync_engine_rows_pairs_multiple_requests_by_arrival_order() {
        let meter = Meter::new(&test_paths());
        let first_id = meter.start("splash", "test-model", "chat", "MINA", Some("thread-1"));
        let second_id = meter.start("splash", "test-model", "chat", "MINA", Some("thread-2"));
        {
            let mut inner = meter.inner.lock();
            if let Some(first) = inner.active.get_mut(&first_id) {
                first.started = 100.0;
            }
            if let Some(second) = inner.active.get_mut(&second_id) {
                second.started = 101.0;
            }
        }

        meter.sync_engine_rows(
            "splash",
            &[
                EngineRequestRow {
                    phase: Some("prefill".into()),
                    prompt_tokens: 1000,
                    prompt_processed: Some(0),
                    generated_tokens: Some(0),
                },
                EngineRequestRow {
                    phase: Some("decode".into()),
                    prompt_tokens: 2000,
                    prompt_processed: Some(2500),
                    generated_tokens: Some(33),
                },
            ],
        );

        let snapshot = meter.snapshot();
        assert_eq!(snapshot.active.len(), 2);
        assert_eq!(snapshot.active[0].id, first_id);
        assert_eq!(snapshot.active[1].id, second_id);

        let first = &snapshot.active[0];
        let second = &snapshot.active[1];
        assert_eq!(first.prompt_tokens, Some(1000));
        assert_eq!(first.prompt_processed, Some(0));
        assert_eq!(first.engine_phase.as_deref(), Some("prefill"));
        assert_eq!(first.tokens, 0);
        assert_eq!(second.prompt_tokens, Some(2000));
        assert_eq!(second.prompt_processed, Some(2000));
        assert_eq!(second.engine_phase.as_deref(), Some("decode"));
        assert_eq!(second.tokens, 33);
    }

    #[test]
    fn request_prompt_estimate_skips_base64_images_and_counts_tools() {
        let huge_image = format!("data:image/png;base64,{}", "A".repeat(120_000));
        let body = json!({
            "model": "qwen",
            "max_tokens": 4096,
            "temperature": 0.7,
            "stream": true,
            "messages": [
                {
                    "role": "user",
                    "content": [
                        {"type": "text", "text": "看图"},
                        {"type": "image_url", "image_url": {"url": huge_image}}
                    ]
                }
            ],
            "tools": [
                {
                    "type": "function",
                    "function": {
                        "name": "read_file",
                        "description": "Read a workspace file",
                        "parameters": {"type": "object", "properties": {"path": {"type": "string"}}}
                    }
                }
            ]
        });
        let estimate = estimate_request_prompt_tokens(&body);
        assert!(
            estimate >= 260,
            "expected image + text + tools, got {estimate}"
        );
        assert!(
            estimate < 600,
            "base64 payload must not inflate estimate, got {estimate}"
        );
    }

    fn test_paths() -> Paths {
        let dir =
            std::env::temp_dir().join(format!("flashcat-metrics-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        Paths {
            home: dir.clone(),
            support: dir.join("support"),
            logs: dir.join("logs"),
        }
    }

    #[test]
    fn usage_is_written_in_one_parsable_file() {
        let paths = test_paths();
        let meter = Meter::new(&paths);
        let id = meter.start("omlx", "m", "chat", "cli", None);
        meter
            .finish(&id, 10, 5, 0, Some("stop".into()), None)
            .unwrap();

        let path = paths.support.join("usage-summary.json");
        let text = std::fs::read_to_string(&path).unwrap();
        let usage: UsageSummary = serde_json::from_str(&text).unwrap();
        assert_eq!(usage.days.values().map(|day| day.requests).sum::<u64>(), 1);
        let leftover = std::fs::read_dir(&paths.support)
            .unwrap()
            .flatten()
            .any(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"));
        assert!(!leftover, "the temporary file should be renamed away");
        let _ = std::fs::remove_dir_all(&paths.home);
    }
}
