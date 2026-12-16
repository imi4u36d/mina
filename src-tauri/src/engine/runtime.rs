// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::Mutex as AsyncMutex;

use crate::engine::descriptor::EngineDescriptor;
use crate::engine::manifest::{Manifest, TemplateContext, Tuning};
use crate::engine::store::{self, InstalledPack};
use crate::logs::now_seconds;
use crate::state::AppState;

/// How often the poller may re-probe an engine's status JSON for live rates.
/// The poller itself runs every second; this keeps the request cheap when a
/// page repaints faster than the engine reports anything new.
const LIVE_PROBE_INTERVAL: Duration = Duration::from_millis(450);

/// How far back a decode rate looks. A single status interval is too short:
/// speculative decoding emits a variable number of tokens per step (1–16 in
/// Splash), so one interval inherits that step's acceptance noise and swings
/// from tens to hundreds of tok/s. Two seconds span several steps while still
/// following a real speed change within a couple of seconds.
const DECODE_RATE_WINDOW_SECONDS: f64 = 2.0;
/// Below this span there is not enough history to divide by; the field stays
/// absent and the UI holds its previous reading instead of showing a spike.
const DECODE_RATE_MIN_SPAN_SECONDS: f64 = 0.6;

/// What the engine is doing to the requests it is serving right now, as one
/// snapshot rather than as the running total the rest of the view carries. The
/// overview needs it to say how much work is still ahead of a request and how
/// long that will take; a lifetime average cannot answer that.
#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct EngineThroughput {
    /// Sustained tokens per second over the engine's trailing window, summed
    /// over concurrent requests. Splash reports a per-step batch rate whose
    /// value swings with speculative decoding, so this is differenced from its
    /// cumulative `generated_tokens` counters instead. Absent while nothing is
    /// decoding.
    pub live_decode_tps: Option<f64>,
    /// True when `live_decode_tps` was measured as a rate over time, not just
    /// the last request's final rate. The top bar only trusts the value when
    /// this is set; otherwise it keeps the meter's own live estimate.
    pub live_decode_measured: bool,
    /// Tokens per second of the batch being prefilled this instant. `None`
    /// outside an active prefill, so the LIVE badge never labels a finished
    /// measurement.
    pub live_prefill_tps: Option<f64>,
    /// The engine's most recently measured prefill rate, whether or not a
    /// prefill is running right now. Lets the overview keep the last number on
    /// screen (without the LIVE badge) instead of falling back to "—" the
    /// moment decode starts.
    pub last_prefill_tps: Option<f64>,
    /// Prompt tokens still unprocessed across every queued request: the work
    /// the engine owes before the next token comes out.
    pub pending_prefill_tokens: u64,
    /// Output tokens a request still owes. `None` when the engine does not
    /// report a cap, so no wait can be estimated.
    pub pending_output_tokens: Option<u64>,
    /// Requests the engine holds back, as distinct from the ones it serves.
    pub waiting_requests: u64,
    pub taken_at: f64,
}

/// The last throughput snapshot per slot, so a page that repaints twice in one
/// second does not send the engine two status probes. Kept outside the runtime
/// map: the map is locked by the poller's own writes and a probe must not hold
/// it across an await.
#[derive(Default)]
struct LiveCache {
    stamp: Mutex<HashMap<String, (Instant, EngineThroughput)>>,
}

impl LiveCache {
    /// The snapshot taken less than `LIVE_PROBE_INTERVAL` ago, if there is one.
    fn fresh(&self, slot: &str) -> Option<EngineThroughput> {
        let map = self.stamp.lock();
        let (taken, cached) = map.get(slot)?;
        (taken.elapsed() < LIVE_PROBE_INTERVAL).then(|| cached.clone())
    }

    fn store(&self, slot: &str, throughput: EngineThroughput) {
        let mut map = self.stamp.lock();
        map.insert(slot.to_string(), (Instant::now(), throughput));
    }
}

/// Turns the engine's cumulative per-request `generated_tokens` counters into a
/// sustained decode rate. Splash's `current_decode_batch.tokens_per_second`
/// describes only the most recently completed step, so with speculative
/// decoding it reports 1–16 tokens divided by one step's wall time and jumps
/// between roughly 50 and 700 tok/s while the real sustained rate is steady.
/// Differencing the counters over a trailing window measures what the user
/// hears: tokens per second over time.
#[derive(Default)]
struct DecodeRateHistory {
    /// Engine request ids decoding at the last observation. A changed set
    /// moves the summed counter for reasons unrelated to speed, so the window
    /// restarts instead of reading a join as negative throughput.
    ids: Vec<u64>,
    /// `(taken at, sum of generated_tokens across those ids)`.
    samples: VecDeque<(f64, u64)>,
}

#[derive(Default)]
struct DecodeRateTracker {
    slots: Mutex<HashMap<String, DecodeRateHistory>>,
}

impl DecodeRateTracker {
    /// `rows` are `(engine request id, generated tokens so far)` for the
    /// requests decoding right now. Empty clears the slot, which is how a
    /// finished request or a prefill phase drops the rate instead of carrying
    /// the previous request's history into the next one.
    fn observe(&self, slot: &str, at: f64, rows: &[(u64, u64)]) -> Option<f64> {
        let mut slots = self.slots.lock();
        if rows.is_empty() {
            slots.remove(slot);
            return None;
        }
        let mut ids: Vec<u64> = rows.iter().map(|(id, _)| *id).collect();
        ids.sort_unstable();
        ids.dedup();
        let total: u64 = rows.iter().map(|(_, generated)| *generated).sum();
        let history = slots.entry(slot.to_string()).or_default();
        if history.ids != ids {
            history.ids = ids;
            history.samples.clear();
        } else if history
            .samples
            .back()
            .is_some_and(|&(_, last)| total < last)
        {
            // The engine restarted mid-stream and its counters reset; don't
            // turn that drop into a negative rate.
            history.samples.clear();
        }
        history.samples.push_back((at, total));
        while history.samples.len() > 1
            && history
                .samples
                .front()
                .is_some_and(|&(sample_at, _)| sample_at < at - DECODE_RATE_WINDOW_SECONDS - 1.0)
        {
            history.samples.pop_front();
        }
        let &(last_at, last_total) = history.samples.back()?;
        // Base the rate on the newest sample at least one full window old; an
        // older base would smear in speeds from before the window, a newer one
        // would divide by less than the intended span. Before enough history
        // exists, fall back to the oldest sample and require a sane span.
        let target = last_at - DECODE_RATE_WINDOW_SECONDS;
        let (base_at, base_total) = history
            .samples
            .iter()
            .rev()
            .find(|(sample_at, _)| *sample_at <= target)
            .copied()
            .or_else(|| history.samples.front().copied())?;
        let span = last_at - base_at;
        if span < DECODE_RATE_MIN_SPAN_SECONDS {
            return None;
        }
        let delta = last_total.saturating_sub(base_total);
        if delta == 0 {
            return None;
        }
        Some(delta as f64 / span)
    }
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct EngineRuntimeView {
    pub state: String,
    pub phase: Option<String>,
    pub pid: Option<u32>,
    pub port: Option<u16>,
    pub model: Option<String>,
    pub started_at: Option<f64>,
    pub error: Option<String>,
    pub version: Option<String>,
    /// True for a background helper slot such as the image runtime. It shares
    /// the engine's pack and models but owns a separate process and port.
    pub auxiliary: bool,
    pub loaded_models: Vec<String>,
    pub active_requests: Option<u64>,
    pub waiting_requests: Option<u64>,
    pub memory_bytes: Option<u64>,
    pub peak_memory_bytes: Option<u64>,
    pub context_window: Option<u64>,
    /// Tokens the loaded model holds in context right now, prompt plus
    /// completion. Absent when no engine reports it.
    pub context_tokens: Option<u64>,
    pub avg_decode_tps: Option<f64>,
    pub avg_prefill_tps: Option<f64>,
    pub chip: Option<String>,
    pub unified_memory_bytes: Option<u64>,
    pub draft_acceptance: Option<f64>,
    pub cache_hit_rate: Option<f64>,
    pub throughput: Option<EngineThroughput>,
}

impl EngineRuntimeView {
    pub fn stopped() -> Self {
        Self {
            state: "stopped".into(),
            ..Self::default()
        }
    }

    pub fn is_running(&self) -> bool {
        matches!(
            self.state.as_str(),
            "starting" | "loading" | "ready" | "unreachable"
        )
    }
}

struct Runtime {
    generation: u64,
    pack_root: PathBuf,
    manifest: Manifest,
    view: EngineRuntimeView,
}

/// Written next to the logs on every successful launch. `pid` alone was enough
/// for a graceful stop, but a restarted app needs the port and model too if it
/// wants to attach to an engine that outlived its parent.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PidRecord {
    pid: u32,
    #[serde(default)]
    port: Option<u16>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    pack: Option<String>,
}

fn read_pid_record(paths: &crate::paths::Paths, slot: &str) -> Option<PidRecord> {
    let text = std::fs::read_to_string(paths.pid_file(slot)).ok()?;
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if text.starts_with('{') {
        return serde_json::from_str(text).ok();
    }
    // Older builds wrote a bare pid; keep adopting those after an upgrade.
    text.parse::<u32>()
        .ok()
        .filter(|pid| *pid > 0)
        .map(|pid| PidRecord {
            pid,
            port: None,
            model: None,
            pack: None,
        })
}

fn write_pid_record(paths: &crate::paths::Paths, slot: &str, record: &PidRecord) {
    if let Ok(text) = serde_json::to_string(record) {
        let _ = std::fs::write(paths.pid_file(slot), format!("{text}\n"));
    }
}

/// Background helper instances share an engine's pack but must not share its
/// process. The slot is also the key for logs, pid files and cached ports.
const AUXILIARY_SUFFIXES: &[&str] = &["#image", "#tts"];

/// The drawing helper. Kept as a named function because image callers and the
/// engine card predate the second helper slot.
pub fn auxiliary_slot(engine: &str) -> String {
    format!("{engine}#image")
}

/// The speech helper. It owns its own process/port so spoken replies never
/// unload the foreground chat model.
pub fn tts_slot(engine: &str) -> String {
    format!("{engine}#tts")
}

/// Foreground + every background helper slot for one engine.
pub fn helper_slots(engine: &str) -> Vec<String> {
    vec![engine.to_string(), auxiliary_slot(engine), tts_slot(engine)]
}

fn is_auxiliary_slot(slot: &str) -> bool {
    AUXILIARY_SUFFIXES
        .iter()
        .any(|suffix| slot.ends_with(suffix))
}

fn engine_of_slot(slot: &str) -> &str {
    for suffix in AUXILIARY_SUFFIXES {
        if let Some(engine) = slot.strip_suffix(suffix) {
            return engine;
        }
    }
    slot
}

fn helper_label(slot: &str) -> &'static str {
    if is_tts_slot(slot) {
        " · 语音能力"
    } else {
        " · 图像能力"
    }
}

fn is_tts_slot(slot: &str) -> bool {
    slot.ends_with("#tts")
}

#[derive(Default)]
pub struct RuntimeManager {
    inner: Mutex<HashMap<String, Runtime>>,
    prepare: AsyncMutex<()>,
    generation: Mutex<u64>,
    live: LiveCache,
    decode_rates: DecodeRateTracker,
}

impl RuntimeManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Engines run in their own process group, so they outlive a MINA that
    /// was killed instead of quit. Without this the next launch silently starts
    /// a second copy on the next free port while the old one keeps its weights
    /// in memory. Adopt the healthy leftover that still matches the installed
    /// pack; stop every other process that came from our packs.
    pub fn reconcile(self: &Arc<Self>, state: &Arc<AppState>) {
        let installed: Vec<InstalledPack> = state.packs.read().all().cloned().collect();
        let mut latest: HashMap<String, InstalledPack> = HashMap::new();
        for id in crate::engine::descriptor::catalog_ids() {
            if let Some(pack) = state.packs.read().latest(id) {
                latest.insert(id.to_string(), pack.clone());
            }
        }
        let engines_root = state.paths.engines_dir();

        let mut records: HashMap<String, PidRecord> = HashMap::new();
        for id in crate::engine::descriptor::catalog_ids() {
            for slot in helper_slots(id) {
                match read_pid_record(&state.paths, &slot) {
                    Some(record) => {
                        records.insert(slot, record);
                    }
                    None => {
                        let _ = std::fs::remove_file(state.paths.pid_file(&slot));
                    }
                }
            }
        }
        if records.is_empty() && installed.is_empty() {
            return;
        }

        let preferred = {
            let config = state.config.read();
            config.active_id().or_else(|| config.default_id())
        };
        let mut slots: Vec<String> = records.keys().cloned().collect();
        slots.sort_by_key(|slot| {
            (
                is_auxiliary_slot(slot),
                if Some(slot.clone()) == preferred {
                    0
                } else {
                    1
                },
            )
        });

        let mut adopted: HashMap<u32, String> = HashMap::new();
        let mut adopted_foreground = false;
        for slot in &slots {
            let engine = engine_of_slot(slot);
            let record = &records[slot];
            let pid = record.pid;
            if !process_alive(pid) {
                let _ = std::fs::remove_file(state.paths.pid_file(slot));
                continue;
            }
            let auxiliary = is_auxiliary_slot(slot);
            // Foreground engines are exclusive: adopt the active one, let the
            // sweep below stop anything else.
            if !auxiliary && adopted_foreground {
                continue;
            }
            let Some(pack) = latest.get(engine) else {
                continue;
            };
            let Some(owner) = pack_for_process(pid, &installed, &engines_root) else {
                // The pid now belongs to an unrelated process; keep it and
                // forget the stale pointer.
                let _ = std::fs::remove_file(state.paths.pid_file(slot));
                continue;
            };
            if owner != pack.root {
                continue;
            }
            let Some(port) = listening_port_of(pid) else {
                continue;
            };
            let status = probe_status(port, pack.manifest.health_path());
            let ready = status == Some(pack.manifest.health_ready_status());
            let loading = status.is_some() && status == pack.manifest.health_loading_status();
            if !ready && !loading {
                continue;
            }

            let generation = self.next_generation();
            let view = EngineRuntimeView {
                state: if ready { "ready" } else { "loading" }.into(),
                phase: if ready {
                    None
                } else {
                    Some("加载模型".into())
                },
                pid: Some(pid),
                port: Some(port),
                model: record
                    .model
                    .clone()
                    .or_else(|| state.config.read().config(slot).last_model.clone()),
                started_at: Some(now_seconds()),
                version: Some(pack.version.clone()),
                auxiliary,
                ..EngineRuntimeView::default()
            };
            {
                let mut map = self.inner.lock();
                map.insert(
                    slot.clone(),
                    Runtime {
                        generation,
                        pack_root: pack.root.clone(),
                        manifest: pack.manifest.clone(),
                        view: view.clone(),
                    },
                );
            }
            write_pid_record(
                &state.paths,
                slot,
                &PidRecord {
                    pid,
                    port: Some(port),
                    model: view.model.clone(),
                    pack: Some(pack.version.clone()),
                },
            );
            let mut activated = false;
            {
                let mut config = state.config.write();
                let mut entry = config.config(slot);
                entry.last_model = view.model.clone();
                entry.enabled = true;
                entry.port = Some(port);
                let _ = config.set(slot, &entry);
                if !auxiliary {
                    activated = config.set_active(engine).is_ok();
                }
            }
            state.log_line(
                engine,
                "info",
                &format!("接管仍在运行的上次引擎 · pid={pid} · port={port}"),
            );
            if activated {
                self.emit_active(state, engine);
            }
            self.emit_view(state, slot, view);
            self.spawn_poller(state.clone(), engine.to_string(), slot.clone(), generation);
            adopted.insert(pid, slot.clone());
            if !auxiliary {
                adopted_foreground = true;
            }
        }

        // Anything else that came from our engine packs is a leftover from a
        // parent that never stopped it, including copies with no pid file.
        let mut leftovers: HashMap<u32, String> = HashMap::new();
        let mut system = sysinfo::System::new();
        system.refresh_processes_specifics(
            sysinfo::ProcessesToUpdate::All,
            true,
            sysinfo::ProcessRefreshKind::nothing()
                .with_exe(sysinfo::UpdateKind::OnlyIfNotSet)
                .with_cwd(sysinfo::UpdateKind::OnlyIfNotSet),
        );
        let parents: HashMap<u32, u32> = system
            .processes()
            .iter()
            .filter_map(|(pid, process)| Some((pid.as_u32(), process.parent()?.as_u32())))
            .collect();
        for (pid, process) in system.processes() {
            let pid = pid.as_u32();
            // Workers of an adopted engine also run from the pack; they must
            // not be mistaken for a second server.
            if adopted.contains_key(&pid) || descends_from(pid, &adopted, &parents) {
                continue;
            }
            let engine = [process.exe(), process.cwd()]
                .into_iter()
                .flatten()
                .find_map(|path| {
                    installed_pack_for(path, &installed)
                        .map(|pack| pack.id.clone())
                        .or_else(|| engine_id_from_path(&engines_root, path))
                });
            if let Some(engine) = engine {
                leftovers.insert(pid, engine);
            }
        }
        for (slot, record) in &records {
            if adopted.contains_key(&record.pid) || leftovers.contains_key(&record.pid) {
                continue;
            }
            if !process_alive(record.pid) {
                continue;
            }
            // A recorded pid that is still alive but did not match sysinfo
            // (older packs removed from disk, permission quirks) still has to
            // be identified by its working directory before we touch it.
            if pack_for_process(record.pid, &installed, &engines_root).is_some() {
                leftovers.insert(record.pid, engine_of_slot(slot).to_string());
            }
        }
        if !leftovers.is_empty() {
            let mut rows: Vec<(u32, String)> = leftovers.into_iter().collect();
            rows.sort_by_key(|(pid, _)| *pid);
            for (pid, engine) in &rows {
                state.log_line(
                    engine,
                    "warning",
                    &format!("停止上次遗留的引擎进程 pid={pid}"),
                );
                kill_group(*pid, false);
            }
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            let mut alive: Vec<u32> = rows.iter().map(|(pid, _)| *pid).collect();
            while !alive.is_empty() && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(120));
                alive.retain(|pid| process_alive(*pid));
            }
            for pid in &alive {
                kill_group(*pid, true);
            }
        }
        for (slot, record) in &records {
            if !adopted.contains_key(&record.pid) {
                let _ = std::fs::remove_file(state.paths.pid_file(slot));
            }
        }
    }

    pub fn snapshot(&self) -> BTreeMap<String, EngineRuntimeView> {
        self.inner
            .lock()
            .iter()
            .map(|(id, runtime)| (id.clone(), runtime.view.clone()))
            .collect()
    }

    pub fn view(&self, id: &str) -> Option<EngineRuntimeView> {
        self.inner
            .lock()
            .get(id)
            .map(|runtime| runtime.view.clone())
    }

    /// The background image runtime for an engine, if it was started.
    pub fn auxiliary_view(&self, engine: &str) -> Option<EngineRuntimeView> {
        self.view(&auxiliary_slot(engine))
    }

    /// The background speech runtime for an engine, if it was started.
    pub fn tts_view(&self, engine: &str) -> Option<EngineRuntimeView> {
        self.view(&tts_slot(engine))
    }

    /// The view worth showing for an engine: a running foreground process
    /// first, then a running image helper, then whichever slot was recorded
    /// last. The speech helper is deliberately excluded: its model is not a
    /// chat weight, and surfacing it would make the composer fall back to the
    /// TTS checkpoint when no chat model is selected.
    pub fn preferred_view(&self, engine: &str) -> EngineRuntimeView {
        let foreground = self.view(engine);
        let image = self.auxiliary_view(engine);
        foreground
            .as_ref()
            .filter(|view| view.is_running())
            .cloned()
            .or_else(|| image.as_ref().filter(|view| view.is_running()).cloned())
            .or(foreground)
            .or(image)
            .unwrap_or_else(EngineRuntimeView::stopped)
    }

    /// Refresh the instant-by-instant reading of one engine outside the
    /// poller's own second. A page that repaints while a request is streaming
    /// asks for this; the answer is cached for `LIVE_PROBE_INTERVAL` so a
    /// repaint storm costs one status request, not one per repaint.
    pub async fn live_throughput(
        self: &Arc<Self>,
        state: &Arc<AppState>,
        engine: &str,
    ) -> Option<EngineThroughput> {
        let (manifest, port) = {
            let map = self.inner.lock();
            let runtime = map.get(engine)?;
            (runtime.manifest.clone(), runtime.view.port?)
        };
        if let Some(cached) = self.live.fresh(engine) {
            return Some(cached);
        }
        let mut paths: Vec<String> = manifest
            .telemetry
            .iter()
            .filter(|source| matches!(source.role.as_str(), "status" | "metrics" | "props"))
            .map(|source| source.path.clone())
            .collect();
        paths.extend(manifest.status.iter().cloned());
        let path = paths.first()?;
        let response = state
            .http
            .get(format!("http://127.0.0.1:{port}{path}"))
            .timeout(Duration::from_millis(700))
            .send()
            .await
            .ok()?;
        if !response.status().is_success() {
            return None;
        }
        let status = response.json::<Value>().await.ok()?;
        let mut view = EngineRuntimeView::default();
        ingest_throughput(engine, &manifest.id, &mut view, &status, &self.decode_rates);
        let rows = engine_request_rows(&manifest.id, &status);
        if !rows.is_empty() {
            state.meter.sync_engine_rows(&manifest.id, &rows);
        }
        let throughput = view.throughput?;
        self.live.store(engine, throughput.clone());
        Some(throughput)
    }

    /// Whether any process for this engine is serving, foreground or helper.
    pub fn engine_running(&self, engine: &str) -> bool {
        self.view(engine)
            .map(|view| view.is_running())
            .unwrap_or(false)
            || self
                .auxiliary_view(engine)
                .map(|view| view.is_running())
                .unwrap_or(false)
            || self
                .tts_view(engine)
                .map(|view| view.is_running())
                .unwrap_or(false)
    }

    /// Emit a status event under the engine id whenever the helper is the only
    /// live instance, so the engine card reflects reality without knowing the
    /// internal slot name. When a foreground runtime exists its view wins.
    fn emit_view(&self, state: &AppState, slot: &str, view: EngineRuntimeView) {
        // Speech is an internal capability helper. Publishing it under the
        // engine id would replace the engine's chat model in the UI with the
        // TTS checkpoint; the voice bubble already proves the helper is alive.
        if is_tts_slot(slot) {
            return;
        }
        let engine = engine_of_slot(slot);
        let id = if is_auxiliary_slot(slot)
            && self
                .view(engine)
                .map(|foreground| !foreground.is_running())
                .unwrap_or(true)
        {
            engine
        } else {
            slot
        };
        state.emit("engine://status", json!({"engineId": id, "runtime": view}));
    }

    /// The frontend mirrors the active engine (toolbar label, chat target) from
    /// its own snapshot. Every successful `config.set_active` must be announced
    /// or the UI keeps pointing at the previous engine until the next refresh.
    fn emit_active(&self, state: &AppState, engine: &str) {
        state.emit("engine://active", json!({"engineId": engine}));
    }

    /// Stop every managed process right now, from exit paths that cannot await
    /// (tray quit, ⌘Q, SIGTERM — the red close button only hides the window).
    /// Engines live in their own process group and otherwise survive their
    /// parent, so this also waits for them to go away and clears their pid
    /// files instead of leaving the next launch a duplicate.
    pub fn kill_all_now(&self, state: &AppState) {
        let rows: Vec<(String, u32, Option<u16>, PathBuf)> = self
            .inner
            .lock()
            .iter()
            .filter_map(|(slot, runtime)| {
                Some((
                    slot.clone(),
                    runtime.view.pid?,
                    runtime.view.port,
                    runtime.pack_root.clone(),
                ))
            })
            .collect();
        if rows.is_empty() {
            return;
        }
        for (_, pid, port, root) in &rows {
            kill_group(*pid, false);
            if let Some(port) = port {
                for listener in port_listeners(*port) {
                    if process_belongs_to(listener, root) {
                        unsafe {
                            libc::kill(listener as i32, libc::SIGTERM);
                        }
                    }
                }
            }
        }
        let deadline = std::time::Instant::now() + Duration::from_millis(2500);
        let mut alive: Vec<u32> = rows.iter().map(|(_, pid, _, _)| *pid).collect();
        while !alive.is_empty() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
            alive.retain(|pid| process_alive(*pid));
        }
        for pid in &alive {
            kill_group(*pid, true);
        }
        for (slot, _, _, _) in &rows {
            let _ = std::fs::remove_file(state.paths.pid_file(slot));
        }
        self.inner.lock().clear();
    }

    fn next_generation(&self) -> u64 {
        let mut generation = self.generation.lock();
        *generation += 1;
        *generation
    }

    fn update_view(
        &self,
        id: &str,
        generation: u64,
        update: impl FnOnce(&mut Runtime),
    ) -> Option<EngineRuntimeView> {
        let mut map = self.inner.lock();
        let runtime = map.get_mut(id)?;
        if runtime.generation != generation {
            return None;
        }
        update(runtime);
        Some(runtime.view.clone())
    }

    pub async fn start(
        self: &Arc<Self>,
        state: &Arc<AppState>,
        id: &str,
        requested_model: Option<String>,
    ) -> Result<EngineRuntimeView, String> {
        let _guard = self.prepare.lock().await;
        self.start_locked(state, id, id, requested_model, false)
            .await
    }

    /// Background helper instances use `start_locked(..., auxiliary = true)`
    /// through `prepare_image_model`; there is no toolbar entry for them.
    async fn start_locked(
        self: &Arc<Self>,
        state: &Arc<AppState>,
        engine: &str,
        slot: &str,
        requested_model: Option<String>,
        auxiliary: bool,
    ) -> Result<EngineRuntimeView, String> {
        let pack = {
            let packs = state.packs.read();
            packs
                .latest(engine)
                .cloned()
                .ok_or_else(|| format!("{engine} 还没有安装运行时 pack"))?
        };
        let descriptor = pack.descriptor();
        if !descriptor.enabled_in(&pack) {
            return Err(format!(
                "{} 需要的 macOS {} 在这个系统上不可用",
                descriptor.display_name, descriptor.min_macos
            ));
        }

        if !auxiliary {
            let others: Vec<String> = self
                .inner
                .lock()
                .iter()
                .filter(|(key, runtime)| {
                    key.as_str() != slot && !is_auxiliary_slot(key) && runtime.view.is_running()
                })
                .map(|(key, _)| key.clone())
                .collect();
            for other in others {
                self.stop_slot_locked(state, &other).await?;
            }
        }

        let config = state.config.read().config(slot);
        let existing = self.view(slot);
        if let Some(view) = existing.as_ref() {
            if view.is_running() {
                let same_model = match (&requested_model, &view.model) {
                    (None, _) => true,
                    (Some(wanted), Some(current)) => wanted == current,
                    (Some(_), None) => false,
                };
                if same_model {
                    return Ok(view.clone());
                }
                self.stop_slot_locked(state, slot).await?;
            }
        }

        let model = requested_model
            .filter(|value| !value.trim().is_empty())
            .or_else(|| config.last_model.clone())
            .or_else(|| {
                let layout = pack.descriptor().model_layout;
                crate::models::installed_model_ids(&state.paths, engine, layout)
                    .into_iter()
                    .next()
            });
        if model.is_none() && descriptor.requires_model() {
            return Err(format!(
                "{} 需要一个模型：先下载或选择一个权重",
                descriptor.display_name
            ));
        }

        let port = allocate_port(state, slot, &descriptor)?;
        let cache_dir = state.paths.support.join("prefix-cache").join(slot);
        let _ = std::fs::create_dir_all(&cache_dir);
        let models_dir = state.paths.models_dir(engine);
        let _ = std::fs::create_dir_all(&models_dir);

        let plan = build_launch_plan(state, &pack, &descriptor, model.as_deref(), port, slot)?;
        // An engine refuses a conflicting flag pair at argparse time and exits,
        // which surfaces only as "引擎进程已退出". Name the conflict first.
        if let Some(conflict) = crate::engine::manifest::check_arguments(&pack.id, &plan.args) {
            state.log_line(&pack.id, "error", &format!("启动参数冲突：{conflict}"));
            return Err(conflict);
        }
        state.log_line(
            engine,
            "info",
            &format!(
                "启动 {} {} · profile={} · port={} · model={}{}",
                descriptor.display_name,
                pack.version,
                plan.profile,
                port,
                model.as_deref().unwrap_or("-"),
                if auxiliary { helper_label(slot) } else { "" }
            ),
        );

        let mut command = Command::new(&plan.program);
        command
            .args(&plan.args)
            .current_dir(&plan.working_directory)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .process_group(0);
        for (key, value) in &plan.environment {
            command.env(key, value);
        }
        let mut child = command
            .spawn()
            .map_err(|error| format!("启动 {} 失败：{error}", descriptor.display_name))?;
        let pid = child.id().ok_or_else(|| "引擎没有返回 pid".to_string())?;
        let generation = self.next_generation();
        let started = now_seconds();
        let view = EngineRuntimeView {
            state: "starting".into(),
            phase: Some("启动引擎".into()),
            pid: Some(pid),
            port: Some(port),
            model: model.clone(),
            started_at: Some(started),
            version: Some(pack.version.clone()),
            auxiliary,
            ..EngineRuntimeView::default()
        };
        {
            let mut map = self.inner.lock();
            map.insert(
                slot.to_string(),
                Runtime {
                    generation,
                    pack_root: pack.root.clone(),
                    manifest: pack.manifest.clone(),
                    view: view.clone(),
                },
            );
        }
        write_pid_record(
            &state.paths,
            slot,
            &PidRecord {
                pid,
                port: Some(port),
                model: model.clone(),
                pack: Some(pack.version.clone()),
            },
        );
        self.emit_view(state, slot, view);

        if let Some(stdout) = child.stdout.take() {
            spawn_log_pump(state.clone(), engine.to_string(), stdout);
        }
        if let Some(stderr) = child.stderr.take() {
            spawn_log_pump(state.clone(), engine.to_string(), stderr);
        }
        spawn_reaper(
            state.clone(),
            Arc::clone(self),
            engine.to_string(),
            slot.to_string(),
            generation,
            pid,
            child,
        );

        let ready = self
            .wait_until_ready(state, slot, generation, &descriptor)
            .await;
        match ready {
            Ok(()) => {
                let mut activated = false;
                {
                    let mut config = state.config.write();
                    let mut entry = config.config(slot);
                    entry.last_model = model.clone();
                    entry.enabled = true;
                    entry.port = Some(port);
                    let _ = config.set(slot, &entry);
                    if !auxiliary {
                        activated = config.set_active(engine).is_ok();
                    }
                }
                state.log_line(engine, "info", "引擎就绪");
                if let Some(view) = self.view(slot) {
                    self.emit_view(state, slot, view);
                }
                if activated {
                    self.emit_active(state, engine);
                }
                self.spawn_poller(
                    state.clone(),
                    engine.to_string(),
                    slot.to_string(),
                    generation,
                );
                Ok(self.view(slot).unwrap_or_default())
            }
            Err(error) => {
                let _ = self.stop_slot_locked(state, slot).await;
                // `stop_slot_locked` drops the slot and reports it stopped, so a
                // failure written before it would never reach the map or the UI.
                // Record it afterwards, when the processes are gone: the card
                // then keeps the reason across the next snapshot instead of
                // looking like a deliberate stop.
                let failed = EngineRuntimeView {
                    state: "failed".into(),
                    phase: None,
                    error: Some(error.clone()),
                    model: model.clone(),
                    version: Some(pack.version.clone()),
                    auxiliary,
                    ..EngineRuntimeView::default()
                };
                {
                    let mut map = self.inner.lock();
                    map.insert(
                        slot.to_string(),
                        Runtime {
                            generation,
                            pack_root: pack.root.clone(),
                            manifest: pack.manifest.clone(),
                            view: failed.clone(),
                        },
                    );
                }
                self.emit_view(state, slot, failed);
                Err(error)
            }
        }
    }

    async fn wait_until_ready(
        &self,
        state: &Arc<AppState>,
        id: &str,
        generation: u64,
        descriptor: &EngineDescriptor,
    ) -> Result<(), String> {
        let deadline = tokio::time::Instant::now()
            + Duration::from_secs_f64(descriptor.startup_timeout.max(30.0));
        let manifest = {
            let map = self.inner.lock();
            map.get(id)
                .map(|runtime| runtime.manifest.clone())
                .ok_or_else(|| "引擎状态已失效".to_string())?
        };
        let port = self
            .view(id)
            .and_then(|view| view.port)
            .ok_or_else(|| "引擎端口已失效".to_string())?;
        let health_url = format!("http://127.0.0.1:{port}{}", manifest.health_path());
        let client = &state.http;
        let mut loading = false;
        loop {
            if !self.contains(id, generation) {
                return Err("启动已取消".into());
            }
            let Some(view) = self.view(id) else {
                return Err("启动已取消".into());
            };
            // A launcher may exit 0 after handing its port to the real server;
            // the reaper then clears the pid while the engine keeps serving. A
            // listening port therefore outranks a missing pid: keep polling the
            // health endpoint while it answers, and only a closed port means the
            // launch is dead (the deadline still bounds everything else).
            let alive = match view.pid {
                Some(pid) => process_alive(pid) || port_listening(port),
                None => port_listening(port),
            };
            if !alive {
                let tail = state.log_tail(engine_of_slot(id), 12);
                let detail = tail
                    .last()
                    .map(|line| line.text.clone())
                    .unwrap_or_else(|| "没有更多日志".into());
                return Err(format!("引擎进程已退出：{detail}"));
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(format!(
                    "{} 在 {} 秒内没有就绪",
                    descriptor.display_name, descriptor.startup_timeout as u64
                ));
            }
            match client
                .get(&health_url)
                .timeout(Duration::from_secs(2))
                .send()
                .await
            {
                Ok(response) => {
                    let status = response.status().as_u16();
                    if status == manifest.health_ready_status() as u16 {
                        let updated = self.update_view(id, generation, |runtime| {
                            runtime.view.state = "ready".into();
                            runtime.view.phase = None;
                            runtime.view.error = None;
                        });
                        if let Some(view) = updated {
                            self.emit_view(state, id, view);
                        }
                        return Ok(());
                    }
                    if manifest.health_loading_status() == Some(status as i32) {
                        if !loading {
                            loading = true;
                            let updated = self.update_view(id, generation, |runtime| {
                                runtime.view.state = "loading".into();
                                runtime.view.phase = Some("加载模型".into());
                            });
                            if let Some(view) = updated {
                                self.emit_view(state, id, view);
                            }
                        }
                    } else if status >= 500 && !loading {
                        let updated = self.update_view(id, generation, |runtime| {
                            runtime.view.state = "loading".into();
                            runtime.view.phase = Some("预热".into());
                        });
                        if let Some(view) = updated {
                            self.emit_view(state, id, view);
                        }
                    }
                }
                Err(_) => {
                    if !loading {
                        // Still compiling / binding; keep the visible phase honest.
                        let _ = self.update_view(id, generation, |runtime| {
                            if runtime.view.phase.is_none() {
                                runtime.view.phase = Some("启动引擎".into());
                            }
                        });
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    fn contains(&self, id: &str, generation: u64) -> bool {
        self.inner
            .lock()
            .get(id)
            .map(|runtime| runtime.generation == generation)
            .unwrap_or(false)
    }

    pub async fn stop(self: &Arc<Self>, state: &Arc<AppState>, id: &str) -> Result<(), String> {
        let _guard = self.prepare.lock().await;
        self.stop_engine_locked(state, id).await
    }

    /// Explicit user stop: stop the foreground engine and its helper slots.
    async fn stop_engine_locked(
        self: &Arc<Self>,
        state: &Arc<AppState>,
        id: &str,
    ) -> Result<(), String> {
        self.stop_slot_locked(state, id).await?;
        for slot in [auxiliary_slot(id), tts_slot(id)] {
            if slot != id {
                self.stop_slot_locked(state, &slot).await?;
            }
        }
        Ok(())
    }

    async fn stop_slot_locked(
        self: &Arc<Self>,
        state: &Arc<AppState>,
        slot: &str,
    ) -> Result<(), String> {
        let Some(runtime) = self.inner.lock().remove(slot) else {
            return Ok(());
        };
        let engine = engine_of_slot(slot);
        let pid = runtime.view.pid;
        let port = runtime.view.port;
        let root = runtime.pack_root.clone();
        if let Some(pid) = pid {
            state.log_line(engine, "info", &format!("停止引擎 pid={pid}"));
            kill_group(pid, false);
            let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
            while process_alive(pid) && tokio::time::Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
            if process_alive(pid) {
                state.log_line(engine, "warning", "进程没有按时退出，发送 SIGKILL");
                kill_group(pid, true);
            }
        }
        // Splash's launcher re-execs into a server with a fresh process group.
        // The recorded pid can therefore be gone while the engine still owns
        // its port; close that listener too before reporting the engine stopped.
        if let Some(port) = port {
            let mut rounds = 0;
            loop {
                let listeners: Vec<u32> = port_listeners(port)
                    .into_iter()
                    .filter(|pid| process_belongs_to(*pid, &root))
                    .collect();
                if listeners.is_empty() {
                    break;
                }
                for listener in &listeners {
                    unsafe {
                        libc::kill(
                            *listener as i32,
                            if rounds >= 2 {
                                libc::SIGKILL
                            } else {
                                libc::SIGTERM
                            },
                        );
                    }
                }
                rounds += 1;
                if rounds > 4 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(350)).await;
            }
        }
        let _ = std::fs::remove_file(state.paths.pid_file(slot));
        let mut stopped = EngineRuntimeView::stopped();
        stopped.version = runtime.view.version.clone();
        stopped.model = runtime.view.model.clone();
        stopped.auxiliary = runtime.view.auxiliary;
        self.emit_view(state, slot, stopped);
        Ok(())
    }

    pub async fn restart(
        self: &Arc<Self>,
        state: &Arc<AppState>,
        id: &str,
        model: Option<String>,
    ) -> Result<EngineRuntimeView, String> {
        let _guard = self.prepare.lock().await;
        self.stop_engine_locked(state, id).await?;
        let model = model.or_else(|| state.config.read().config(id).last_model.clone());
        self.start_locked(state, id, id, model, false).await
    }

    /// Switch the weights a running engine serves. Hot engines unload/load in
    /// process; restart engines stop before they launch the new weights, which is
    /// what keeps two sets of Metal buffers from sharing the same unified memory.
    pub async fn prepare_model(
        self: &Arc<Self>,
        state: &Arc<AppState>,
        id: &str,
        model: &str,
    ) -> Result<EngineRuntimeView, String> {
        let _guard = self.prepare.lock().await;
        self.prepare_model_locked(state, id, id, model).await
    }

    /// Make sure the image runtime can serve `model`, without touching the
    /// foreground engine. A foreground runtime that already serves the same
    /// image model is reused so the manual 画图 path does not spawn a duplicate.
    pub async fn prepare_image_model(
        self: &Arc<Self>,
        state: &Arc<AppState>,
        engine: &str,
        model: &str,
    ) -> Result<EngineRuntimeView, String> {
        let _guard = self.prepare.lock().await;
        if let Some(view) = self.view(engine) {
            if view.is_running() && view.state == "ready" && view.model.as_deref() == Some(model) {
                return Ok(view);
            }
        }
        let slot = auxiliary_slot(engine);
        self.prepare_model_locked(state, engine, &slot, model).await
    }

    /// Make sure the speech runtime can serve `model`, without touching the
    /// foreground engine or the drawing helper. Spoken replies therefore never
    /// unload the chat weights.
    pub async fn prepare_tts_model(
        self: &Arc<Self>,
        state: &Arc<AppState>,
        engine: &str,
        model: &str,
    ) -> Result<EngineRuntimeView, String> {
        let _guard = self.prepare.lock().await;
        let slot = tts_slot(engine);
        self.prepare_model_locked(state, engine, &slot, model).await
    }

    async fn prepare_model_locked(
        self: &Arc<Self>,
        state: &Arc<AppState>,
        engine: &str,
        slot: &str,
        model: &str,
    ) -> Result<EngineRuntimeView, String> {
        let auxiliary = is_auxiliary_slot(slot);
        let Some(pack) = ({
            let packs = state.packs.read();
            packs.latest(engine).cloned()
        }) else {
            return Err(format!("{engine} 还没有安装运行时"));
        };
        let descriptor = pack.descriptor();
        let current = self.view(slot);
        let running = current
            .as_ref()
            .map(|view| view.is_running())
            .unwrap_or(false);

        if !running {
            return self
                .start_locked(state, engine, slot, Some(model.to_string()), auxiliary)
                .await;
        }
        if current.as_ref().and_then(|view| view.model.as_deref()) == Some(model)
            && current
                .as_ref()
                .map(|view| view.state == "ready")
                .unwrap_or(false)
        {
            return Ok(current.unwrap());
        }

        if descriptor.is_hot() {
            let port = current
                .as_ref()
                .and_then(|view| view.port)
                .ok_or_else(|| "引擎没有端口".to_string())?;
            let old = current.as_ref().and_then(|view| view.model.clone());
            if let Some(old) = old.as_deref() {
                if old != model {
                    if let Some(action) = pack
                        .manifest
                        .model_control
                        .as_ref()
                        .and_then(|control| control.unload.as_ref())
                    {
                        let _ = call_model_action(&state.http, port, action, old).await;
                    }
                }
            }
            if let Some(action) = pack
                .manifest
                .model_control
                .as_ref()
                .and_then(|control| control.load.as_ref())
            {
                call_model_action(&state.http, port, action, model)
                    .await
                    .map_err(|error| format!("加载 {model} 失败：{error}"))?;
            }
            let generation = self
                .inner
                .lock()
                .get(slot)
                .map(|runtime| runtime.generation)
                .unwrap_or_default();
            let _ = self.update_view(slot, generation, |runtime| {
                runtime.view.model = Some(model.to_string());
                runtime.view.state = "loading".into();
                runtime.view.phase = Some("切换模型".into());
            });
            if let Some(view) = self.view(slot) {
                self.emit_view(state, slot, view);
            }
            // Wait for the engine to report the new weights as resident, or for
            // health to settle after a 503 loading window.
            let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
            let mut settled = 0u32;
            loop {
                if tokio::time::Instant::now() >= deadline {
                    return Err(format!("{model} 在 120 秒内没有加载完成"));
                }
                if let Some(view) = self.view(slot) {
                    if view.state == "ready" {
                        // Some engines' /v1/models does not carry a `loaded`
                        // flag at all. In that case a ready health probe after
                        // the load call is the only observable signal; require
                        // two consecutive polls so a stale 200 cannot pass.
                        if view.loaded_models.iter().any(|item| item == model) {
                            break;
                        }
                        if view.loaded_models.is_empty() {
                            settled += 1;
                            if settled >= 2 {
                                break;
                            }
                        }
                    } else {
                        settled = 0;
                    }
                }
                tokio::time::sleep(Duration::from_millis(600)).await;
                self.poll_once(state, engine, slot).await;
            }
            let mut activated = false;
            {
                let mut config = state.config.write();
                let mut entry = config.config(slot);
                entry.last_model = Some(model.to_string());
                let _ = config.set(slot, &entry);
                if !auxiliary {
                    activated = config.set_active(engine).is_ok();
                }
            }
            if let Some(view) = self.view(slot) {
                let mut view = view;
                view.state = "ready".into();
                view.phase = None;
                view.model = Some(model.to_string());
                self.emit_view(state, slot, view.clone());
                if activated {
                    self.emit_active(state, engine);
                }
                return Ok(view);
            }
            return Ok(EngineRuntimeView::stopped());
        }

        self.stop_slot_locked(state, slot).await?;
        self.start_locked(state, engine, slot, Some(model.to_string()), auxiliary)
            .await
    }

    pub async fn activate(
        self: &Arc<Self>,
        state: &Arc<AppState>,
        id: &str,
        model: Option<String>,
    ) -> Result<EngineRuntimeView, String> {
        let _guard = self.prepare.lock().await;
        let running: Vec<String> = self
            .inner
            .lock()
            .iter()
            .filter(|(slot, _)| slot.as_str() != id && !is_auxiliary_slot(slot))
            .filter(|(_, runtime)| runtime.view.is_running())
            .map(|(slot, _)| slot.clone())
            .collect();
        for engine in running {
            self.stop_slot_locked(state, &engine).await?;
        }
        let activated = {
            let mut config = state.config.write();
            config.set_active(id).is_ok()
        };
        if activated {
            self.emit_active(state, id);
        }
        self.start_locked(state, id, id, model, false).await
    }

    fn spawn_poller(
        self: &Arc<Self>,
        state: Arc<AppState>,
        engine: String,
        slot: String,
        generation: u64,
    ) {
        let manager = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                if !manager.contains(&slot, generation) {
                    break;
                }
                if !manager.poll_once(&state, &engine, &slot).await {
                    break;
                }
            }
        });
    }

    async fn poll_once(self: &Arc<Self>, state: &Arc<AppState>, engine: &str, slot: &str) -> bool {
        let (manifest, port, generation, model) = {
            let map = self.inner.lock();
            let Some(runtime) = map.get(slot) else {
                return false;
            };
            (
                runtime.manifest.clone(),
                runtime.view.port.unwrap_or_default(),
                runtime.generation,
                runtime.view.model.clone(),
            )
        };
        if port == 0 {
            return false;
        }
        let base = format!("http://127.0.0.1:{port}");
        let health = state
            .http
            .get(format!("{base}{}", manifest.health_path()))
            .timeout(Duration::from_secs(2))
            .send()
            .await;
        let healthy = health
            .as_ref()
            .map(|response| response.status().as_u16() == manifest.health_ready_status() as u16)
            .unwrap_or(false);
        let loading = health
            .as_ref()
            .map(|response| {
                manifest.health_loading_status() == Some(response.status().as_u16() as i32)
            })
            .unwrap_or(false);
        // An adopted engine has no child handle, so no reaper reports its exit.
        // After a launcher handoff the recorded pid is gone too; the port is then
        // the only proof of life. The poller is the only observer that can drop
        // its view, so it must not give up on a missing pid alone.
        if !healthy && !loading {
            let pid = self.view(slot).and_then(|view| view.pid);
            let alive = match pid {
                Some(pid) => process_alive(pid) || port_listening(port),
                None => port_listening(port),
            };
            if !alive {
                let stopped = self.update_view(slot, generation, |runtime| {
                    runtime.view.state = "stopped".into();
                    runtime.view.phase = None;
                    runtime.view.pid = None;
                    runtime.view.error = None;
                });
                if let Some(view) = stopped {
                    self.emit_view(state, slot, view);
                }
                let _ = std::fs::remove_file(state.paths.pid_file(slot));
                return false;
            }
        }

        let models = state
            .http
            .get(format!("{base}{}", manifest.models_path()))
            .timeout(Duration::from_secs(2))
            .send()
            .await
            .ok();
        let models_json = match models {
            Some(response) if response.status().is_success() => response.json::<Value>().await.ok(),
            _ => None,
        };

        let mut status_json = None;
        for source in &manifest.telemetry {
            if source.role == "status" || source.role == "metrics" || source.role == "props" {
                if let Ok(response) = state
                    .http
                    .get(format!("{base}{}", source.path))
                    .timeout(Duration::from_secs(2))
                    .send()
                    .await
                {
                    if response.status().is_success() {
                        status_json = response.json::<Value>().await.ok();
                        if status_json.is_some() {
                            break;
                        }
                    }
                }
            }
        }
        if status_json.is_none() {
            for path in &manifest.status {
                if let Ok(response) = state
                    .http
                    .get(format!("{base}{path}"))
                    .timeout(Duration::from_secs(2))
                    .send()
                    .await
                {
                    if response.status().is_success() {
                        status_json = response.json::<Value>().await.ok();
                        if status_json.is_some() {
                            break;
                        }
                    }
                }
            }
        }

        let updated = self.update_view(slot, generation, |runtime| {
            if healthy || loading {
                runtime.view.state = if healthy { "ready" } else { "loading" }.into();
                runtime.view.phase = if healthy {
                    None
                } else {
                    Some("加载模型".into())
                };
                runtime.view.error = None;
            }
            if let Some(models) = models_json.as_ref() {
                let mut ids = Vec::new();
                let mut loaded = Vec::new();
                if let Some(rows) = models.get("data").and_then(Value::as_array) {
                    for row in rows {
                        if let Some(id) = row.get("id").and_then(Value::as_str) {
                            ids.push(id.to_string());
                            let is_loaded =
                                row.get("loaded").and_then(Value::as_bool).unwrap_or(false);
                            if is_loaded {
                                loaded.push(id.to_string());
                            }
                        }
                    }
                    if runtime.view.context_window.is_none() {
                        let matched = model
                            .as_deref()
                            .and_then(|target| {
                                rows.iter().find(|row| {
                                    row.get("id").and_then(Value::as_str) == Some(target)
                                })
                            })
                            .or_else(|| {
                                rows.iter().find(|row| {
                                    row.get("loaded").and_then(Value::as_bool).unwrap_or(false)
                                })
                            })
                            .or_else(|| rows.first());
                        if let Some(row) = matched {
                            runtime.view.context_window =
                                u64_at(row, &["context_length", "max_model_len"]);
                        }
                    }
                }
                if !ids.is_empty() {
                    runtime.view.loaded_models = ids;
                }
                if let Some(model) = model.as_ref() {
                    if !loaded.is_empty() && loaded.iter().any(|item| item == model) {
                        runtime.view.state = "ready".into();
                    }
                }
            }
            if let Some(status) = status_json.as_ref() {
                ingest_status(&runtime.manifest.id, &mut runtime.view, status, engine);
                ingest_throughput(
                    slot,
                    &runtime.manifest.id,
                    &mut runtime.view,
                    status,
                    &self.decode_rates,
                );
                let rows = engine_request_rows(&runtime.manifest.id, status);
                if !rows.is_empty() {
                    state.meter.sync_engine_rows(&runtime.manifest.id, &rows);
                }
            }
        });
        if let Some(view) = updated {
            if !view.auxiliary {
                if let Some(tp) = view.throughput.clone() {
                    self.live.store(engine, tp);
                }
            }
            self.emit_view(state, slot, view);
        }

        // Keep polling while either the child is alive or the engine still
        // answers on its port; after a handoff only the port is left.
        match self.view(slot).and_then(|view| view.pid) {
            Some(pid) => process_alive(pid) || port_listening(port),
            None => port_listening(port),
        }
    }
}

impl EngineDescriptor {
    fn enabled_in(&self, _pack: &InstalledPack) -> bool {
        // The pack's minimum OS is enforced by macOS itself when the engine
        // starts; the manifest is still browsable on an older system so the
        // model catalog stays visible.
        true
    }
}

fn spawn_log_pump<R>(state: Arc<AppState>, id: String, stream: R)
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    tauri::async_runtime::spawn(async move {
        let mut lines = BufReader::new(stream).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            state.log_line_engine(&id, &line);
        }
    });
}

fn spawn_reaper(
    state: Arc<AppState>,
    manager: Arc<RuntimeManager>,
    engine: String,
    slot: String,
    generation: u64,
    pid: u32,
    mut child: tokio::process::Child,
) {
    tauri::async_runtime::spawn(async move {
        let status = child.wait().await;
        let code = status
            .as_ref()
            .map(|status| status.code().unwrap_or(-1))
            .unwrap_or(-1);
        // A launcher that hands the port to a child and exits must not make the
        // UI drop a live engine. Only report a stop when nothing answers on the
        // engine's port any more.
        let port = manager
            .inner
            .lock()
            .get(&slot)
            .and_then(|runtime| runtime.view.port);
        if code == 0 {
            if let Some(port) = port {
                if port_listening(port) {
                    if let Some(runtime) = manager.inner.lock().get_mut(&slot) {
                        if runtime.generation == generation {
                            runtime.view.pid = None;
                        }
                    }
                    return;
                }
            }
        }
        let mut map = manager.inner.lock();
        let Some(runtime) = map.get_mut(&slot) else {
            return;
        };
        if runtime.generation != generation || runtime.view.pid != Some(pid) {
            return;
        }
        runtime.view.state = if code == 0 { "stopped" } else { "failed" }.into();
        runtime.view.phase = None;
        runtime.view.pid = None;
        runtime.view.error = if code == 0 {
            None
        } else {
            Some(format!("引擎进程退出，退出码 {code}"))
        };
        let view = runtime.view.clone();
        drop(map);
        state.log_line(
            &engine,
            if code == 0 { "info" } else { "error" },
            &format!("引擎进程退出，退出码 {code}"),
        );
        manager.emit_view(&state, &slot, view);
    });
}

fn ingest_status(engine: &str, view: &mut EngineRuntimeView, status: &Value, _id: &str) {
    match engine {
        "omlx" => {
            view.version = string(status, &["version"]).or(view.version.take());
            view.memory_bytes = u64_at(status, &["model_memory_used"]).or(view.memory_bytes);
            view.active_requests = u64_at(status, &["active_requests"]);
            view.waiting_requests = u64_at(status, &["waiting_requests"]);
            view.avg_decode_tps = f64_at(status, &["avg_generation_tps"]);
            view.avg_prefill_tps = f64_at(status, &["avg_prefill_tps"]);
            view.cache_hit_rate = f64_at(status, &["cache_hit_rate", "prefix_cache_hit_rate"])
                .map(|v| v.clamp(0.0, 1.0));
            if let Some(models) = status.get("loaded_models").and_then(Value::as_array) {
                let loaded: Vec<String> = models
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect();
                if !loaded.is_empty() {
                    view.loaded_models = loaded;
                }
            }
            if let Some(model) = string(status, &["default_model"]) {
                if view.model.is_none() {
                    view.model = Some(model);
                }
            }
        }
        "mtplx" => {
            view.active_requests =
                u64_at(status, &["active_requests", "scheduler.active_requests"]);
            view.context_window = u64_at(status, &["context_window"]);
            view.memory_bytes = u64_at(
                status,
                &["mem.phys_footprint_bytes", "mem.active_memory_bytes"],
            );
            view.peak_memory_bytes = u64_at(status, &["mem.peak_memory_bytes"]);
            view.chip = string(status, &["machine.chip"]);
            view.unified_memory_bytes = u64_at(status, &["machine.unified_memory_bytes"]);
            if let Some(model) = string(status, &["model_id"]) {
                if view.model.is_none() {
                    view.model = Some(model);
                }
            }
            if let Some(latest) = status.get("latest").filter(|value| !value.is_null()) {
                view.avg_decode_tps = f64_at(latest, &["display_decode_tok_s", "decode_tok_s"]);
                view.avg_prefill_tps = f64_at(latest, &["prefill_tok_s"]);
                let drafted = f64_at(latest, &["drafted_tokens"]).unwrap_or_default();
                let accepted = f64_at(latest, &["accepted_drafts"]).unwrap_or_default();
                if drafted > 0.0 {
                    view.draft_acceptance = Some(accepted / drafted);
                }
            }
        }
        "splash" => {
            // Splash keeps its memory and its throughput under its own names,
            // and counts requests as a list rather than as a number.
            view.memory_bytes = u64_at(
                status,
                &["memory_actual.current_bytes", "memory.used_bytes"],
            );
            view.peak_memory_bytes =
                u64_at(status, &["memory_actual.peak_bytes", "memory.peak_bytes"]);
            view.context_window = u64_at(
                status,
                &[
                    "maximum_context_tokens",
                    "capabilities.max_context_tokens",
                    "context_window",
                ],
            );
            view.active_requests = count_active(status);
            view.waiting_requests = u64_at(status, &["admission.waiting", "scheduler.queued"]);
            view.avg_decode_tps = f64_at(
                status,
                &[
                    "metrics.decode_tokens_per_second",
                    "decode_tokens_per_second",
                ],
            );
            view.avg_prefill_tps = f64_at(
                status,
                &[
                    "metrics.prefill_tokens_per_second",
                    "prefill_tokens_per_second",
                ],
            );
            view.cache_hit_rate = f64_at(status, &["cache.token_hit_rate", "cache.hit_rate"])
                .map(|v| v.clamp(0.0, 1.0));
            // Context the engine holds right now across active requests.
            // `kv.pages_active` ramps from 0 during prefill, sums concurrent
            // requests, and drops to 0 on completion, so active request
            // `prompt_tokens + generated_tokens` is used instead and cleared
            // to `None` when idle.
            let active_ctx = status
                .get("active_requests")
                .and_then(Value::as_array)
                .and_then(|rows| {
                    rows.iter()
                        .map(|row| {
                            let prompt = u64_at(row, &["prompt_tokens"]).unwrap_or(0);
                            let generated = u64_at(row, &["generated_tokens"]).unwrap_or(0);
                            prompt.saturating_add(generated)
                        })
                        .filter(|total| *total > 0)
                        .max()
                });
            view.context_tokens = active_ctx;
            if let Some(model) = string(status, &["model", "model_id"]) {
                if view.model.is_none() {
                    view.model = Some(model);
                }
            }
        }
        "mlx-serve" => {
            view.active_requests = u64_at(status, &["active_requests"]);
            view.memory_bytes = u64_at(status, &["memory_used_bytes", "memory.active_bytes"]);
            view.peak_memory_bytes = u64_at(status, &["peak_memory_bytes"]);
            view.avg_decode_tps = f64_at(status, &["decode_tokens_per_second"]);
            view.avg_prefill_tps = f64_at(status, &["prefill_tokens_per_second"]);
        }
        _ => {
            view.avg_decode_tps = f64_at(status, &["decode_tokens_per_second"]);
            view.avg_prefill_tps = f64_at(status, &["prefill_tokens_per_second"]);
        }
    }
}

/// Splash reports the requests it is serving as a list of rows, one per
/// request, so its size is the count of that list rather than a scalar. Engines
/// that do count for themselves keep their scalar.
fn count_active(status: &Value) -> Option<u64> {
    if let Some(rows) = status.get("active_requests").and_then(Value::as_array) {
        return Some(rows.len() as u64);
    }
    u64_at(status, &["active_requests", "requests.active"])
}

/// In-flight requests as the engine's status names them, for the meter's
/// per-session progress. Splash is the only engine that lists its active
/// requests with prompt totals and processed counts; every other engine
/// reports only running totals and stays without a per-request reading.
fn engine_request_rows(engine: &str, status: &Value) -> Vec<crate::metrics::EngineRequestRow> {
    match engine {
        "splash" => status
            .get("active_requests")
            .and_then(Value::as_array)
            .map(|rows| {
                let mut ordered: Vec<&Value> = rows.iter().collect();
                ordered.sort_by_key(|row| u64_at(row, &["id"]).unwrap_or(u64::MAX));
                ordered
                    .into_iter()
                    .map(|row| crate::metrics::EngineRequestRow {
                        phase: row.get("phase").and_then(Value::as_str).map(str::to_string),
                        prompt_tokens: u64_at(row, &["prompt_tokens"]).unwrap_or(0),
                        prompt_processed: u64_at(row, &["prompt_processed"]),
                        generated_tokens: u64_at(row, &["generated_tokens"]),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn ingest_throughput(
    slot: &str,
    engine: &str,
    view: &mut EngineRuntimeView,
    status: &Value,
    rates: &DecodeRateTracker,
) {
    match engine {
        "splash" => {
            let rows = status.get("active_requests").and_then(Value::as_array);
            let rows = match rows {
                Some(rows) => rows,
                None => return,
            };
            let mut has_prefill = false;
            let mut pending_prefill = 0u64;
            let mut pending_output = 0u64;
            let mut all_capped = !rows.is_empty();
            let mut decode_rows: Vec<(u64, u64)> = Vec::new();
            for row in rows {
                let prompt = u64_at(row, &["prompt_tokens"]).unwrap_or(0);
                let processed = u64_at(row, &["prompt_processed"]).unwrap_or(0);
                pending_prefill = pending_prefill.saturating_add(prompt.saturating_sub(processed));
                let generated = u64_at(row, &["generated_tokens"]).unwrap_or(0);
                match u64_at(row, &["max_new_tokens"]) {
                    Some(cap) => {
                        pending_output =
                            pending_output.saturating_add(cap.saturating_sub(generated));
                    }
                    None => all_capped = false,
                }
                if row.get("phase").and_then(Value::as_str) == Some("decode") {
                    // `current_decode_batch.tokens_per_second` is the last
                    // completed step, not a rate over time: with speculative
                    // decoding a step emits 1–16 tokens, so that field swings
                    // between roughly 50 and 700 tok/s. Keep the counters and
                    // difference them instead.
                    if let (Some(id), Some(generated)) =
                        (u64_at(row, &["id"]), u64_at(row, &["generated_tokens"]))
                    {
                        decode_rows.push((id, generated));
                    }
                } else {
                    has_prefill = true;
                }
            }
            let taken_at = now_seconds();
            // Recording an empty set clears the slot: a finished decode or a
            // prefill phase must not carry this request's history forward.
            let live_decode = rates.observe(slot, taken_at, &decode_rows);
            // `current_prefill_batch` is the most recently completed prefill
            // batch, so it keeps answering "how fast was prefill" after the
            // request moves on to decode. Only the LIVE reading is gated by
            // the phase; the last one stays available for the card.
            let last_prefill = f64_at(status, &["metrics.current_prefill_batch.tokens_per_second"])
                .filter(|rate| *rate > 0.0);
            let live_prefill = if has_prefill { last_prefill } else { None };
            view.throughput = Some(EngineThroughput {
                live_decode_tps: live_decode,
                live_decode_measured: true,
                live_prefill_tps: live_prefill,
                last_prefill_tps: last_prefill,
                pending_prefill_tokens: pending_prefill,
                pending_output_tokens: all_capped.then_some(pending_output),
                waiting_requests: u64_at(status, &["admission.waiting", "scheduler.queued"])
                    .unwrap_or(0),
                taken_at,
            });
        }
        "mtplx" => {
            let explicit_active = u64_at(status, &["active_requests", "scheduler.active_requests"]);
            let waiting = u64_at(status, &["waiting_requests", "scheduler.queued"]);
            if explicit_active == Some(0) && waiting.unwrap_or(0) == 0 {
                view.throughput = None;
                return;
            }
            let latest = status.get("latest").filter(|value| !value.is_null());
            let live_decode =
                latest.and_then(|row| f64_at(row, &["decode_tok_s"]).filter(|value| *value > 0.0));
            let live_prefill =
                latest.and_then(|row| f64_at(row, &["prefill_tok_s"]).filter(|v| *v > 0.0));
            if live_decode.is_none() && live_prefill.is_none() && waiting.is_none() {
                return;
            }
            view.throughput = Some(EngineThroughput {
                live_decode_tps: live_decode,
                // `latest.decode_tok_s` is the last completed request's final
                // rate, not a window over this instant.
                live_decode_measured: false,
                live_prefill_tps: live_prefill,
                last_prefill_tps: live_prefill,
                pending_prefill_tokens: 0,
                pending_output_tokens: None,
                waiting_requests: waiting.unwrap_or(0),
                taken_at: now_seconds(),
            });
        }
        _ => {}
    }
}

fn lookup<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    let mut current = value;
    for part in path.split('.') {
        current = current.get(part)?;
    }
    Some(current)
}

fn u64_at(value: &Value, paths: &[&str]) -> Option<u64> {
    paths.iter().find_map(|path| {
        lookup(value, path).and_then(|value| {
            value
                .as_u64()
                .or_else(|| {
                    value
                        .as_i64()
                        .filter(|number| *number >= 0)
                        .map(|number| number as u64)
                })
                .or_else(|| {
                    value
                        .as_f64()
                        .filter(|number| *number >= 0.0)
                        .map(|number| number as u64)
                })
        })
    })
}

fn f64_at(value: &Value, paths: &[&str]) -> Option<f64> {
    paths
        .iter()
        .find_map(|path| lookup(value, path).and_then(Value::as_f64))
}

fn string(value: &Value, paths: &[&str]) -> Option<String> {
    paths.iter().find_map(|path| {
        lookup(value, path)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    })
}

pub fn build_launch_plan(
    state: &Arc<AppState>,
    pack: &InstalledPack,
    descriptor: &EngineDescriptor,
    model: Option<&str>,
    port: u16,
    cache_key: &str,
) -> Result<crate::engine::manifest::LaunchPlan, String> {
    let manifest = &pack.manifest;
    if manifest.arch != "arm64" {
        return Err(format!("这个 pack 需要 {} 架构", manifest.arch));
    }
    let selected = model.unwrap_or("");
    let splash = descriptor.adapter == crate::engine::descriptor::Adapter::Splash;
    let config = state.config.read().config(&pack.id);
    let tuning = Tuning::effective(&pack.id, config.tuning.as_ref());
    let draft_choice = crate::models::draft_choice(config.draft_assignments.as_ref(), selected);
    let assembly = if splash && !selected.is_empty() {
        crate::models::resolved_assembly(&state.paths, selected)
    } else {
        None
    };
    let assembly_files = assembly
        .as_ref()
        .and_then(|assembly| crate::models::splash_launch_files(&assembly.join("target")));
    // Selecting "off" or another draft for an installed assembly means serving
    // its prepared target directory directly: `--assembly` always carries the
    // draft baked into the assembly. "Auto" keeps the fast `--assembly` path.
    let assembly_explicit = assembly.is_some()
        && assembly_files.is_some()
        && (draft_choice != crate::models::DraftChoice::Auto || tuning.dflash == Some(false));
    let use_assembly = assembly.is_some() && !assembly_explicit;
    // Shared weights are not a prepared assembly: Splash reads them in place
    // with `--target`, but still needs the local profile so the launcher does
    // not treat the id as something to download again.
    let shared = if splash && assembly.is_none() && !selected.is_empty() {
        crate::sharing::shared_model(&state.paths, selected)
            .filter(|_| crate::sharing::visible(&state.paths, selected, "splash"))
    } else {
        None
    };
    let model_path = if selected.is_empty() {
        PathBuf::new()
    } else if let Some(shared) = shared.as_ref() {
        shared.path.clone()
    } else if let Some(assembly) = assembly.as_ref() {
        if assembly_explicit {
            assembly.join("target")
        } else {
            store::model_path(&state.paths, &pack.id, descriptor.model_layout, selected)
        }
    } else {
        store::model_path(&state.paths, &pack.id, descriptor.model_layout, selected)
    };
    // A plain local model is served by the same local profile as a shared one;
    // `--target` hands Splash the file instead of a Hub id.
    let splash_files = if splash && !use_assembly && !selected.is_empty() {
        if assembly_explicit {
            assembly_files.clone()
        } else {
            crate::models::splash_launch_files(&model_path)
        }
    } else {
        None
    };
    if splash
        && assembly.is_some()
        && assembly_files.is_none()
        && (draft_choice != crate::models::DraftChoice::Auto || tuning.dflash == Some(false))
    {
        state.log_line(
            &pack.id,
            "warning",
            "装配里找不到 target 目录，草稿绑定无法生效，继续按装配启动",
        );
    }
    let (profile_name, profile) = if use_assembly || splash_files.is_some() {
        manifest
            .profile("local")
            .map(|profile| ("local".to_string(), profile))
            .or_else(|| manifest.launch_profile(descriptor.adapter))
    } else {
        manifest.launch_profile(descriptor.adapter)
    }
    .ok_or_else(|| "manifest 里没有可用的 launchProfiles".to_string())?;
    let model_id = if selected.is_empty() {
        String::new()
    } else {
        crate::models::model_argument(descriptor, manifest, selected, &model_path)
    };
    let models_dir = state.paths.models_dir(&pack.id);
    let _ = std::fs::create_dir_all(&models_dir);
    let context = TemplateContext {
        root: &pack.root,
        port,
        models: &models_dir,
        model: &model_id,
        model_id: selected,
        model_path: &model_path,
        support: &state.paths.support,
        home: &state.paths.home,
    };
    let program = PathBuf::from(context.expand(&manifest.entrypoint));
    let program = if program.is_absolute() {
        program
    } else {
        pack.root.join(program)
    };
    let working = context.expand(if manifest.working_directory.is_empty() {
        "."
    } else {
        &manifest.working_directory
    });
    let working_directory = if Path::new(&working).is_absolute() {
        PathBuf::from(working)
    } else {
        pack.root.join(working)
    };
    let mut args: Vec<String> = profile.args.iter().map(|arg| context.expand(arg)).collect();
    if use_assembly {
        if let Some(assembly) = assembly.as_ref() {
            args.extend(["--assembly".into(), assembly.display().to_string()]);
        }
    }
    if let Some(files) = splash_files.as_ref() {
        let (extra, warning) = crate::models::splash_launch_arguments(
            &state.paths,
            &pack.id,
            descriptor.model_layout,
            selected,
            files,
            &draft_choice,
            tuning.draft_model.as_deref(),
            tuning.dflash != Some(false),
            tuning.language_only == Some(true),
        );
        if let Some(warning) = warning {
            state.log_line(&pack.id, "warning", &warning);
        }
        args.extend(extra);
    }
    // Helper processes get their own prefix cache directory; two engines
    // sharing one cache would stomp on each other's session files.
    let cache_dir = state.paths.support.join("prefix-cache").join(cache_key);
    let _ = std::fs::create_dir_all(&cache_dir);
    args.extend(tuning.arguments(&pack.id, &cache_dir));
    // Per-model settings for the engines with no settings API of their own.
    // oMLX keeps these in its own store, so `arguments` returns nothing for it.
    if !selected.is_empty() {
        let stored = crate::engine::model_settings::read(
            config.model_settings.as_ref().unwrap_or(&BTreeMap::new()),
            selected,
        );
        args.extend(crate::engine::model_settings::arguments(&pack.id, &stored));
    }
    let mut environment = BTreeMap::new();
    for (key, value) in &profile.environment {
        environment.insert(key.clone(), context.expand(value));
    }
    if let Some(warmup) = manifest.warmup.as_ref() {
        if let Some(cache) = warmup.cache_dir.as_ref() {
            let cache = context.expand(cache);
            let _ = std::fs::create_dir_all(&cache);
            for item in &warmup.precompiled {
                let source = pack.root.join(item);
                let name = source.file_name().map(|value| value.to_os_string());
                if let (true, Some(name)) = (source.exists(), name) {
                    let destination = Path::new(&cache).join(name);
                    if !destination.exists() {
                        let _ = std::fs::copy(&source, &destination);
                    }
                }
            }
        }
    }
    Ok(crate::engine::manifest::LaunchPlan {
        profile: profile_name,
        program,
        working_directory,
        args,
        environment,
    })
}

async fn call_model_action(
    client: &reqwest::Client,
    port: u16,
    action: &crate::engine::manifest::ManifestAction,
    model: &str,
) -> Result<(), String> {
    let path = action.path.replace(
        "{model}",
        &percent_encoding::utf8_percent_encode(model, percent_encoding::NON_ALPHANUMERIC)
            .to_string(),
    );
    let url = format!("http://127.0.0.1:{port}{path}");
    let mut request = match action.method().to_ascii_uppercase().as_str() {
        "GET" => client.get(url),
        "PUT" => client.put(url),
        "DELETE" => client.delete(url),
        _ => client.post(url),
    };
    if let Some(body) = action.body.as_ref() {
        request = request.json(&expand_body(body, model));
    }
    let response = request
        .timeout(Duration::from_secs(120))
        .send()
        .await
        .map_err(|error| error.to_string())?;
    if !response.status().is_success() {
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        return Err(format!(
            "HTTP {}：{}",
            status.as_u16(),
            text.chars().take(300).collect::<String>()
        ));
    }
    Ok(())
}

fn expand_body(body: &Value, model: &str) -> Value {
    match body {
        Value::String(text) => Value::String(text.replace("{model}", model)),
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| expand_body(item, model)).collect())
        }
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, value)| (key.clone(), expand_body(value, model)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn allocate_port(
    state: &Arc<AppState>,
    id: &str,
    descriptor: &EngineDescriptor,
) -> Result<u16, String> {
    let preferred = if is_tts_slot(id) {
        // The speech helper must not occupy the engine's advertised chat port
        // when the foreground is down. Keep an explicitly customized port, but
        // move the default to the far end of the engine's range.
        let stored = state.config.read().config(id).port;
        match stored {
            Some(port) if port != descriptor.default_port => port,
            _ => descriptor.default_port.saturating_add(10),
        }
    } else {
        state.config.read().port(id, descriptor)
    };
    let size = descriptor.port_range_size.max(1);
    let mut candidates: Vec<u16> = (0..size)
        .map(|offset| preferred.saturating_add(offset as u16))
        .filter(|port| *port >= 1024)
        .collect();
    candidates.push(0);
    for port in candidates {
        if port == 0 {
            if let Ok(listener) = std::net::TcpListener::bind(("127.0.0.1", 0)) {
                if let Ok(address) = listener.local_addr() {
                    return Ok(address.port());
                }
            }
            continue;
        }
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return Ok(port);
        }
    }
    Err("没有可用的本机端口".into())
}

fn port_listening(port: u16) -> bool {
    std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_millis(250),
    )
    .is_ok()
}

fn port_listeners(port: u16) -> Vec<u32> {
    let Ok(output) = std::process::Command::new("/usr/sbin/lsof")
        .args(["-nP", "-ti", &format!("tcp:{port}")])
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.trim().parse::<u32>().ok())
        .collect()
}

/// Processes that call `setproctitle` (oMLX renames itself to `omlx-server`)
/// lose the argv that used to carry the pack path, so identify them by the
/// executable and working directory instead. The argv check stays as a fallback
/// for launchers that keep their command line.
fn process_belongs_to(pid: u32, root: &Path) -> bool {
    if process_dirs(pid).iter().any(|path| path.starts_with(root)) {
        return true;
    }
    let Ok(output) = std::process::Command::new("/bin/ps")
        .args(["-o", "command=", "-p", &pid.to_string()])
        .output()
    else {
        return false;
    };
    let command = String::from_utf8_lossy(&output.stdout);
    command.contains(&root.display().to_string()) || command.contains("MINA/engines")
}

/// Executable and working-directory paths of a process, as lsof sees them.
fn process_dirs(pid: u32) -> Vec<PathBuf> {
    let Ok(output) = std::process::Command::new("/usr/sbin/lsof")
        .args(["-nP", "-a", "-p", &pid.to_string(), "-d", "cwd,txt", "-Fn"])
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.strip_prefix('n').map(PathBuf::from))
        .collect()
}

/// The pack a process runs from, resolved through its paths. A pack that was
/// uninstalled while its engine kept running still resolves, so reconciliation
/// can stop that process instead of leaving it behind.
fn pack_for_process(pid: u32, installed: &[InstalledPack], engines_root: &Path) -> Option<PathBuf> {
    let dirs = process_dirs(pid);
    for dir in &dirs {
        if let Some(pack) = installed_pack_for(dir, installed) {
            return Some(pack.root.clone());
        }
    }
    dirs.iter().find_map(|dir| {
        let relative = dir.strip_prefix(engines_root).ok()?;
        let mut components = relative.components();
        let id = components.next()?.as_os_str().to_str()?;
        let version = components.next()?.as_os_str().to_str()?;
        crate::engine::descriptor::catalog_ids()
            .contains(&id)
            .then(|| engines_root.join(id).join(version))
    })
}

fn installed_pack_for<'a>(
    path: &Path,
    installed: &'a [InstalledPack],
) -> Option<&'a InstalledPack> {
    installed
        .iter()
        .filter(|pack| path.starts_with(&pack.root))
        .max_by_key(|pack| pack.root.components().count())
}

fn engine_id_from_path(engines_root: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(engines_root).ok()?;
    let id = relative.components().next()?.as_os_str().to_str()?;
    crate::engine::descriptor::catalog_ids()
        .contains(&id)
        .then(|| id.to_string())
}

/// Whether `pid` descends from one of `roots`, following the parent chain from
/// sysinfo. The depth cap keeps a stale parent table from looping.
fn descends_from(pid: u32, roots: &HashMap<u32, String>, parents: &HashMap<u32, u32>) -> bool {
    let mut current = pid;
    for _ in 0..64 {
        let Some(parent) = parents.get(&current).copied() else {
            return false;
        };
        if parent == 0 || parent == current {
            return false;
        }
        if roots.contains_key(&parent) {
            return true;
        }
        current = parent;
    }
    false
}

/// TCP port the process is listening on, if it is the one bound to it.
fn listening_port_of(pid: u32) -> Option<u16> {
    let output = std::process::Command::new("/usr/sbin/lsof")
        .args([
            "-nP",
            "-a",
            "-p",
            &pid.to_string(),
            "-iTCP",
            "-sTCP:LISTEN",
            "-Fn",
        ])
        .output()
        .ok()?;
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.strip_prefix('n'))
        .filter_map(|address| address.rsplit(':').next())
        .filter_map(|port| port.parse::<u16>().ok())
        .find(|port| *port > 0)
}

/// A minimal loopback HTTP status probe: adoption must not attach to an engine
/// that is already shutting down, and the async client is not available during
/// startup reconciliation.
fn probe_status(port: u16, path: &str) -> Option<i32> {
    let address = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream =
        std::net::TcpStream::connect_timeout(&address, Duration::from_millis(600)).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_millis(900)))
        .ok()?;
    stream
        .set_write_timeout(Some(Duration::from_millis(600)))
        .ok()?;
    let request =
        format!("GET {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).ok()?;
    let mut buffer = [0u8; 128];
    let read = stream.read(&mut buffer).ok()?;
    let head = String::from_utf8_lossy(&buffer[..read]);
    head.split_whitespace().nth(1)?.parse::<i32>().ok()
}

fn process_alive(pid: u32) -> bool {
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

pub fn kill_process_group(pid: u32) {
    if pid > 0 {
        kill_group(pid, true);
    }
}

fn kill_group(pid: u32, hard: bool) {
    let signal = if hard { libc::SIGKILL } else { libc::SIGTERM };
    unsafe {
        // The child is spawned as its own process group (`process_group(0)`), so
        // a negative pid reaches Python's workers too.
        if libc::kill(-(pid as i32), signal) != 0 {
            libc::kill(pid as i32, signal);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runtime(state: &str, model: &str, auxiliary: bool) -> Runtime {
        Runtime {
            generation: 1,
            pack_root: PathBuf::new(),
            manifest: Manifest::default(),
            view: EngineRuntimeView {
                state: state.into(),
                model: Some(model.into()),
                auxiliary,
                ..EngineRuntimeView::default()
            },
        }
    }

    fn scratch_paths() -> (PathBuf, crate::paths::Paths) {
        let root = std::env::temp_dir().join(format!("flashcat-pid-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let paths = crate::paths::Paths {
            home: root.clone(),
            support: root.clone(),
            logs: root.clone(),
        };
        (root, paths)
    }

    #[test]
    fn pid_records_round_trip_the_port_and_model() {
        let (root, paths) = scratch_paths();
        write_pid_record(
            &paths,
            "omlx",
            &PidRecord {
                pid: 42,
                port: Some(8103),
                model: Some("mlx-community--Qwen4".into()),
                pack: Some("0.8.5".into()),
            },
        );
        let record = read_pid_record(&paths, "omlx").unwrap();
        assert_eq!(record.pid, 42);
        assert_eq!(record.port, Some(8103));
        assert_eq!(record.model.as_deref(), Some("mlx-community--Qwen4"));
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn pid_files_from_older_builds_still_parse() {
        let (root, paths) = scratch_paths();
        std::fs::write(paths.pid_file("splash"), "1234\n").unwrap();
        let record = read_pid_record(&paths, "splash").unwrap();
        assert_eq!(record.pid, 1234);
        assert_eq!(record.port, None);
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn engine_ids_come_from_the_engine_root_only() {
        let root = Path::new("/support/engines");
        assert_eq!(
            engine_id_from_path(
                root,
                Path::new("/support/engines/omlx/0.8.5/python/bin/python3")
            )
            .as_deref(),
            Some("omlx")
        );
        assert!(engine_id_from_path(root, Path::new("/support/engines/other/1.0/x")).is_none());
        assert!(engine_id_from_path(root, Path::new("/support/models/omlx")).is_none());
    }

    #[test]
    fn helper_views_are_used_only_when_the_foreground_is_idle() {
        let manager = RuntimeManager::new();
        manager
            .inner
            .lock()
            .insert(auxiliary_slot("mlx-serve"), runtime("ready", "image", true));
        let helper = manager.preferred_view("mlx-serve");
        assert_eq!(helper.model.as_deref(), Some("image"));
        assert!(helper.auxiliary);
        assert!(manager.engine_running("mlx-serve"));

        manager
            .inner
            .lock()
            .insert("mlx-serve".into(), runtime("ready", "text", false));
        let foreground = manager.preferred_view("mlx-serve");
        assert_eq!(foreground.model.as_deref(), Some("text"));
        assert!(!foreground.auxiliary);

        manager
            .inner
            .lock()
            .get_mut("mlx-serve")
            .unwrap()
            .view
            .state = "stopped".into();
        assert_eq!(
            manager.preferred_view("mlx-serve").model.as_deref(),
            Some("image")
        );
    }

    #[test]
    fn tts_helper_counts_as_running_but_stays_out_of_the_engine_card() {
        let manager = RuntimeManager::new();
        manager
            .inner
            .lock()
            .insert(tts_slot("mlx-serve"), runtime("ready", "voice", true));
        // The speech helper is internal: it must not become the "selected"
        // model in the engine card or the composer fallback.
        assert!(!manager.preferred_view("mlx-serve").is_running());
        assert!(manager.engine_running("mlx-serve"));
        assert_eq!(engine_of_slot(&tts_slot("mlx-serve")), "mlx-serve");
    }

    /// A `/status` body shaped like the one Splash 1.7.6 actually answers, with
    /// the keys the overview reads. Field names are the whole risk here: a
    /// rename upstream would silently blank the prefill line, so the test
    /// carries the real spelling rather than an invented one.
    fn splash_status() -> Value {
        json!({
            "maximum_context_tokens": 1048576,
            "memory_actual": {
                "current_bytes": 29_512_122_368u64,
                "peak_bytes": 29_512_122_368u64,
            },
            "admission": { "waiting": 0 },
            "scheduler": { "queued": 0 },
            "kv": { "pages_active": 1762, "block_tokens": 32 },
            "cache": { "hit_rate": 0.95, "token_hit_rate": 0.77 },
            "metrics": {
                "prefill_tokens_per_second": 3606.66,
                "decode_tokens_per_second": 224.26,
                "current_prefill_batch": { "tokens_per_second": 2879.1 },
                "current_decode_batch": { "tokens_per_second": 91.8 },
            },
            "active_requests": [
                {
                    "id": 26,
                    "phase": "prefill",
                    "prompt_tokens": 131886,
                    "prompt_processed": 54322,
                    "generated_tokens": 0,
                    "max_new_tokens": 2112,
                }
            ],
        })
    }

    #[test]
    fn splash_status_reports_the_queue_and_the_work_still_owed() {
        let mut view = EngineRuntimeView::default();
        ingest_status("splash", &mut view, &splash_status(), "splash");
        ingest_throughput(
            "splash",
            "splash",
            &mut view,
            &splash_status(),
            &DecodeRateTracker::default(),
        );

        // The prompt is 131886 tokens with 54322 taken, so 77564 are owed.
        let throughput = view.throughput.expect("splash reports throughput");
        assert_eq!(throughput.pending_prefill_tokens, 77564);
        assert_eq!(throughput.pending_output_tokens, Some(2112));
        // A request in the prefill phase owes no decode rate this instant.
        assert_eq!(throughput.live_prefill_tps, Some(2879.1));
        assert_eq!(throughput.last_prefill_tps, Some(2879.1));
        assert_eq!(throughput.live_decode_tps, None);

        assert_eq!(view.active_requests, Some(1));
        assert_eq!(view.waiting_requests, Some(0));
        assert_eq!(view.avg_prefill_tps, Some(3606.66));
        assert_eq!(view.avg_decode_tps, Some(224.26));
        assert_eq!(view.context_window, Some(1048576));
        assert_eq!(view.context_tokens, Some(131_886));
    }

    #[test]
    fn a_splash_request_that_is_decoding_leaves_the_per_step_rate_unused() {
        let status = json!({
            "active_requests": [
                { "id": 7, "phase": "decode", "prompt_tokens": 100, "prompt_processed": 100,
                  "generated_tokens": 5, "max_new_tokens": 200 }
            ],
            "metrics": { "current_decode_batch": { "tokens_per_second": 91.8 } },
        });
        let mut view = EngineRuntimeView::default();
        ingest_throughput(
            "splash",
            "splash",
            &mut view,
            &status,
            &DecodeRateTracker::default(),
        );
        let throughput = view.throughput.expect("decode throughput");
        // One status sample has no span to divide by. The engine's per-step
        // batch rate must not stand in: it swings with speculative acceptance.
        assert_eq!(throughput.live_decode_tps, None);
        assert!(throughput.live_decode_measured);
        // 100 prompt tokens fully processed leaves nothing owed; 195 of 200
        // output tokens remain.
        assert_eq!(throughput.pending_prefill_tokens, 0);
        assert_eq!(throughput.pending_output_tokens, Some(195));
    }

    #[test]
    fn splash_keeps_the_last_prefill_rate_after_decode_starts() {
        let status = json!({
            "active_requests": [
                { "id": 7, "phase": "decode", "prompt_tokens": 375_000,
                  "prompt_processed": 375_000, "generated_tokens": 120 }
            ],
            "metrics": {
                "current_prefill_batch": { "tokens_per_second": 3199.4 },
                "current_decode_batch": { "tokens_per_second": 710.0 },
            },
        });
        let mut view = EngineRuntimeView::default();
        ingest_throughput(
            "splash",
            "splash",
            &mut view,
            &status,
            &DecodeRateTracker::default(),
        );
        let throughput = view.throughput.expect("splash throughput");
        // No request is prefilling, so the LIVE badge must stay off...
        assert_eq!(throughput.live_prefill_tps, None);
        // ...but the card keeps the engine's last measured prefill rate.
        assert_eq!(throughput.last_prefill_tps, Some(3199.4));
    }

    #[test]
    fn decode_rate_differences_counters_over_a_trailing_window() {
        let rates = DecodeRateTracker::default();
        assert_eq!(rates.observe("splash", 10.0, &[(7, 1_000)]), None);
        // 250 tokens in one second while the engine's per-step field is free
        // to say anything; the counter difference is what the rate uses.
        let rate = rates
            .observe("splash", 11.0, &[(7, 1_250)])
            .expect("first full window");
        assert!((rate - 250.0).abs() < 1e-9);
        // At 12s the window reaches back to the 10s sample, so the 500 tokens
        // accumulated in two seconds average 250 tok/s again.
        let rate = rates
            .observe("splash", 12.0, &[(7, 1_500)])
            .expect("windowed rate");
        assert!((rate - 250.0).abs() < 1e-9);
    }

    #[test]
    fn decode_rate_restarts_when_the_decoding_set_changes() {
        let rates = DecodeRateTracker::default();
        rates.observe("splash", 10.0, &[(1, 100)]);
        assert_eq!(
            rates.observe("splash", 11.0, &[(1, 300)]).map(f64::round),
            Some(200.0)
        );
        // A second request joins: its counter starts from zero, and the sum
        // jumps for a reason unrelated to speed. The window restarts.
        assert_eq!(rates.observe("splash", 12.0, &[(1, 500), (2, 5)]), None);
        assert_eq!(
            rates
                .observe("splash", 13.0, &[(1, 700), (2, 55)])
                .map(f64::round),
            Some(250.0)
        );
        // The decode phase ends: history must not leak into the next request.
        assert_eq!(rates.observe("splash", 14.0, &[]), None);
        assert_eq!(rates.observe("splash", 15.0, &[(3, 10)]), None);
    }

    #[test]
    fn idle_kv_pages_report_an_empty_context_rather_than_a_stale_one() {
        let status =
            json!({ "kv": { "pages_active": 0, "block_tokens": 32 }, "active_requests": [] });
        let mut view = EngineRuntimeView {
            context_tokens: Some(4096),
            ..EngineRuntimeView::default()
        };
        ingest_status("splash", &mut view, &status, "splash");
        assert_eq!(view.context_tokens, None);
    }

    #[test]
    fn an_engine_without_a_live_report_leaves_throughput_empty() {
        // oMLX counts requests but says nothing per request, so there is no
        // honest way to state what is still owed.
        let mut view = EngineRuntimeView::default();
        ingest_throughput(
            "omlx",
            "omlx",
            &mut view,
            &json!({ "active_requests": 2 }),
            &DecodeRateTracker::default(),
        );
        assert!(view.throughput.is_none());
    }

    #[test]
    fn mtplx_reports_its_latest_batch_rates_as_live() {
        let status = json!({
            "latest": { "decode_tok_s": 42.5, "prefill_tok_s": 1800.0 },
            "waiting_requests": 1,
        });
        let mut view = EngineRuntimeView::default();
        ingest_throughput(
            "mtplx",
            "mtplx",
            &mut view,
            &status,
            &DecodeRateTracker::default(),
        );
        let throughput = view.throughput.expect("mtplx throughput");
        assert_eq!(throughput.live_decode_tps, Some(42.5));
        // `latest` is the previous request's final rate, so consumers that
        // need this instant's speed must not trust it.
        assert!(!throughput.live_decode_measured);
        assert_eq!(throughput.live_prefill_tps, Some(1800.0));
        assert_eq!(throughput.last_prefill_tps, Some(1800.0));
        assert_eq!(throughput.waiting_requests, 1);
        // MTPLX does not report per-request progress, so no wait is invented.
        assert_eq!(throughput.pending_prefill_tokens, 0);
        assert_eq!(throughput.pending_output_tokens, None);
    }

    #[test]
    fn a_live_probe_is_cached_so_a_repaint_storm_costs_one_request() {
        let cache = LiveCache::default();
        cache.store(
            "splash",
            EngineThroughput {
                live_decode_tps: Some(10.0),
                ..EngineThroughput::default()
            },
        );
        let hit = cache.fresh("splash").expect("cached within the interval");
        assert_eq!(hit.live_decode_tps, Some(10.0));
        assert!(cache.fresh("mtplx").is_none());
    }

    #[test]
    fn splash_concurrent_decode_rows_report_pending_output_without_batch_rate() {
        let status = json!({
            "active_requests": [
                { "id": 1, "phase": "decode", "prompt_tokens": 100, "prompt_processed": 100, "generated_tokens": 10, "max_new_tokens": 100 },
                { "id": 2, "phase": "decode", "prompt_tokens": 200, "prompt_processed": 200, "generated_tokens": 20, "max_new_tokens": 100 }
            ],
            "metrics": { "current_decode_batch": { "tokens_per_second": 91.8 } },
        });
        let mut view = EngineRuntimeView::default();
        ingest_throughput(
            "splash",
            "splash",
            &mut view,
            &status,
            &DecodeRateTracker::default(),
        );
        let throughput = view.throughput.expect("splash throughput");
        // Both rows owe output; the rate comes from counter differences and
        // has no span on the first sample, not from the per-step field.
        assert_eq!(throughput.live_decode_tps, None);
        assert_eq!(throughput.pending_output_tokens, Some(170));
    }

    #[test]
    fn splash_mixed_capped_and_uncapped_rows_leave_pending_output_none() {
        let status = json!({
            "active_requests": [
                { "phase": "decode", "prompt_tokens": 100, "prompt_processed": 100, "generated_tokens": 10 },
                { "phase": "decode", "prompt_tokens": 200, "prompt_processed": 200, "generated_tokens": 20, "max_new_tokens": 100 }
            ],
            "metrics": { "current_decode_batch": { "tokens_per_second": 80.0 } },
        });
        let mut view = EngineRuntimeView::default();
        ingest_throughput(
            "splash",
            "splash",
            &mut view,
            &status,
            &DecodeRateTracker::default(),
        );
        let throughput = view.throughput.expect("splash throughput");
        assert_eq!(throughput.pending_output_tokens, None);
    }

    #[test]
    fn splash_status_ingests_cache_hit_rate() {
        let mut view = EngineRuntimeView::default();
        ingest_status("splash", &mut view, &splash_status(), "splash");
        assert_eq!(view.cache_hit_rate, Some(0.77));
    }

    #[test]
    fn mtplx_explicit_idle_does_not_report_stale_latest_as_live() {
        let status = json!({
            "active_requests": 0,
            "waiting_requests": 0,
            "latest": { "decode_tok_s": 42.5, "prefill_tok_s": 1800.0 },
        });
        let mut view = EngineRuntimeView {
            throughput: Some(EngineThroughput {
                live_decode_tps: Some(42.5),
                live_prefill_tps: Some(1800.0),
                ..EngineThroughput::default()
            }),
            ..EngineRuntimeView::default()
        };
        ingest_throughput(
            "mtplx",
            "mtplx",
            &mut view,
            &status,
            &DecodeRateTracker::default(),
        );
        assert!(view.throughput.is_none());
    }

    #[test]
    fn splash_engine_request_rows_sorts_by_id_and_preserves_zero_processed() {
        let status = json!({
            "active_requests": [
                {
                    "id": 30,
                    "phase": "decode",
                    "prompt_tokens": 500,
                    "prompt_processed": 500,
                    "generated_tokens": 18
                },
                {
                    "id": 25,
                    "phase": "prefill",
                    "prompt_tokens": 1200,
                    "prompt_processed": 0,
                    "generated_tokens": 0
                }
            ]
        });
        let rows = engine_request_rows("splash", &status);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].phase.as_deref(), Some("prefill"));
        assert_eq!(rows[0].prompt_tokens, 1200);
        assert_eq!(rows[0].prompt_processed, Some(0));
        assert_eq!(rows[0].generated_tokens, Some(0));
        assert_eq!(rows[1].phase.as_deref(), Some("decode"));
        assert_eq!(rows[1].prompt_tokens, 500);
        assert_eq!(rows[1].prompt_processed, Some(500));
        assert_eq!(rows[1].generated_tokens, Some(18));
    }
}
