// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

//! Native speech playback.
//!
//! Voice messages have to start on their own once the WAV is ready. A webview
//! `<audio>` element cannot do that: WKWebView requires a user gesture for
//! audible media, and synthesis finishes seconds after the tap that enabled the
//! voice switch. `afplay` runs outside that policy, so the backend owns the
//! player and the transcript only renders the current playback state.

use std::collections::VecDeque;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::json;

use crate::state::AppState;

pub struct Player {
    inner: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// Bumped on every new playback so an old waiter thread cannot clear the
    /// next voice message when its own process exits.
    generation: u64,
    current: Option<Playback>,
    /// Sentences of the reply being generated, waiting for the current one.
    queue: VecDeque<String>,
    /// The listener pressed stop: keep the rest of this reply silent. The next
    /// reply (or an explicit tap on a bubble) lifts the mute.
    muted: bool,
}

struct Playback {
    generation: u64,
    path: String,
    child: Child,
}

impl Player {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(State::default()),
        })
    }

    fn validate(state: &AppState, path: &str) -> Result<(), String> {
        let audio_root = state.paths.support.join("audio");
        let candidate = Path::new(path);
        if !candidate.starts_with(&audio_root) || !candidate.is_file() {
            return Err("语音文件不存在".into());
        }
        Ok(())
    }

    fn spawn(path: &str) -> Result<Child, String> {
        Command::new("/usr/bin/afplay")
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("无法播放语音：{error}"))
    }

    /// Caller holds the lock; replaces `current` with a fresh playback.
    fn start(guard: &mut State, path: &str) -> Result<u64, String> {
        let child = Self::spawn(path)?;
        guard.generation += 1;
        let generation = guard.generation;
        guard.current = Some(Playback {
            generation,
            path: path.to_string(),
            child,
        });
        Ok(generation)
    }

    /// Caller holds the lock; kills the current clip and drops the queue.
    fn halt(guard: &mut State) -> Option<String> {
        guard.queue.clear();
        let mut playback = guard.current.take()?;
        let _ = playback.child.kill();
        let _ = playback.child.wait();
        Some(playback.path)
    }

    /// Play one WAV through the system player, stopping whatever was speaking.
    pub fn play(self: &Arc<Self>, state: &Arc<AppState>, path: &str) -> Result<(), String> {
        Self::validate(state, path)?;
        let (previous, generation) = {
            let mut guard = self.inner.lock();
            guard.muted = false;
            let previous = Self::halt(&mut guard);
            (previous, Self::start(&mut guard, path)?)
        };
        if let Some(previous) = previous {
            state.emit(
                "speech://state",
                json!({"path": previous, "playing": false}),
            );
        }
        state.emit("speech://state", json!({"path": path, "playing": true}));
        self.watch(state, generation);
        Ok(())
    }

    /// Stop the previous reply and lift the mute so the next one can speak.
    /// The caller enqueues the new segments afterwards.
    pub fn interrupt(&self, state: &Arc<AppState>) {
        let previous = {
            let mut guard = self.inner.lock();
            guard.muted = false;
            Self::halt(&mut guard)
        };
        if let Some(previous) = previous {
            state.emit(
                "speech://state",
                json!({"path": previous, "playing": false}),
            );
        }
    }

    /// Append a sentence to the current voice reply. The first one starts now;
    /// the rest follow back to back, which is what makes a streamed answer
    /// speak while it is still being written. After the listener presses stop,
    /// the remaining sentences stay quiet.
    pub fn enqueue(self: &Arc<Self>, state: &Arc<AppState>, path: &str) -> Result<(), String> {
        Self::validate(state, path)?;
        let generation = {
            let mut guard = self.inner.lock();
            if guard.muted {
                return Ok(());
            }
            if guard.current.is_some() {
                guard.queue.push_back(path.to_string());
                return Ok(());
            }
            Self::start(&mut guard, path)?
        };
        state.emit("speech://state", json!({"path": path, "playing": true}));
        self.watch(state, generation);
        Ok(())
    }

    fn watch(self: &Arc<Self>, state: &Arc<AppState>, mut generation: u64) {
        let player = Arc::clone(self);
        let task_state = Arc::clone(state);
        std::thread::spawn(move || loop {
            // Poll fast enough that consecutive sentences sound connected.
            std::thread::sleep(Duration::from_millis(50));
            let step = {
                let mut guard = player.inner.lock();
                let finished = match guard.current.as_mut() {
                    Some(current) if current.generation == generation => {
                        matches!(current.child.try_wait(), Ok(Some(_)) | Err(_))
                    }
                    // Stopped or replaced: another watch thread owns playback.
                    _ => return,
                };
                if !finished {
                    None
                } else {
                    let done = guard
                        .current
                        .take()
                        .map(|playback| playback.path)
                        .unwrap_or_default();
                    let mut next = None;
                    while let Some(candidate) = guard.queue.pop_front() {
                        if let Ok(next_generation) = Self::start(&mut guard, &candidate) {
                            next = Some((next_generation, candidate));
                            break;
                        }
                    }
                    Some((done, next))
                }
            };
            let Some((done, next)) = step else {
                continue;
            };
            if !done.is_empty() {
                task_state.emit("speech://state", json!({"path": done, "playing": false}));
            }
            let Some((next_generation, next_path)) = next else {
                return;
            };
            task_state.emit(
                "speech://state",
                json!({"path": next_path, "playing": true}),
            );
            generation = next_generation;
        });
    }

    /// Stop the current WAV and drop every queued sentence. Also keeps the
    /// rest of a reply that is still being synthesized quiet. Returns whether
    /// something was playing.
    pub fn stop(&self, state: &AppState) -> bool {
        let current = {
            let mut guard = self.inner.lock();
            guard.muted = true;
            Self::halt(&mut guard)
        };
        let Some(path) = current else {
            return false;
        };
        state.emit("speech://state", json!({"path": path, "playing": false}));
        true
    }
}
