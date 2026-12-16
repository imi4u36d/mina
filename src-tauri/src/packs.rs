// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

//! Engine runtime pack installation from the same `pack-index.json` contract the
//! native app uses. Archives are verified against their SHA-256 before anything
//! is unpacked; installation is serialized because every pack writes into the
//! same `engines/<id>/<version>` tree.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

use crate::logs::now_seconds;
use crate::state::AppState;

const EMBEDDED_INDEX: &str = include_str!("../../pack-index.json");
/// The online index, merged per engine/version with the embedded copy.
/// `MINA_PACK_INDEX_URL` still wins for local testing.
const REMOTE_INDEX_URLS: &[&str] =
    &["https://github.com/imi4u36d/mimi/releases/download/packs/pack-index.json"];
/// A remote answer is reused for six hours; "重新检查" forces a refetch.
const REMOTE_INDEX_TTL: Duration = Duration::from_secs(6 * 3600);
const REMOTE_INDEX_CACHE: &str = "pack-index.remote.json";
/// Which online indexes produced the cached (already merged) index.
const REMOTE_INDEX_CACHE_SOURCES: &str = "pack-index.remote.sources";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct PackRelease {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub bytes: u64,
    // The published index spells this `minMacOS`; the view serializes `minMacos`.
    #[serde(alias = "minMacOS")]
    pub min_macos: String,
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct PackIndexFile {
    schema_version: u32,
    /// Unix seconds. Optional so indexes published before this field existed
    /// still parse; when two copies carry the same version, the newer one wins.
    #[serde(alias = "generated_at")]
    generated_at: u64,
    engines: BTreeMap<String, Vec<PackRelease>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackIndexView {
    pub engines: BTreeMap<String, Vec<PackRelease>>,
    pub installed: BTreeMap<String, Vec<String>>,
    pub source: String,
    /// Present when the answer came from cache or only some hosts answered.
    pub source_note: Option<String>,
    /// Unix seconds of the newest index copy that contributed, 0 if unknown.
    pub updated_at: u64,
    pub available: bool,
    pub error: Option<String>,
    /// True when a fresh local cache answered without attempting the network;
    /// the UI can show it immediately and refresh in the background.
    pub cached: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackTaskView {
    pub id: String,
    pub engine: String,
    pub version: String,
    pub state: String,
    pub received: u64,
    pub total: u64,
    pub phase: String,
    pub error: Option<String>,
    pub started_at: f64,
}

struct PackTask {
    view: PackTaskView,
    cancel: CancellationToken,
}

pub struct PackInstaller {
    tasks: Mutex<BTreeMap<String, PackTask>>,
    prepare: tokio::sync::Mutex<()>,
}

impl PackInstaller {
    pub fn new() -> Self {
        Self {
            tasks: Mutex::new(BTreeMap::new()),
            prepare: tokio::sync::Mutex::new(()),
        }
    }

    pub fn tasks(&self) -> Vec<PackTaskView> {
        self.tasks
            .lock()
            .values()
            .map(|task| task.view.clone())
            .collect()
    }

    pub fn cancel(&self, id: &str) {
        if let Some(task) = self.tasks.lock().get(id) {
            task.cancel.cancel();
        }
    }

    fn emit(&self, state: &Arc<AppState>, id: &str) {
        if let Some(task) = self.tasks.lock().get(id).map(|task| task.view.clone()) {
            state.emit("pack://progress", task);
        }
    }

    fn update(&self, state: &Arc<AppState>, id: &str, change: impl FnOnce(&mut PackTaskView)) {
        {
            let mut tasks = self.tasks.lock();
            if let Some(task) = tasks.get_mut(id) {
                change(&mut task.view);
            }
        }
        self.emit(state, id);
    }

    pub async fn index(state: &Arc<AppState>, force: bool) -> PackIndexView {
        let installed = {
            let packs = state.packs.read();
            packs
                .by_engine
                .iter()
                .map(|(id, versions)| {
                    (
                        id.clone(),
                        versions.iter().map(|pack| pack.version.clone()).collect(),
                    )
                })
                .collect()
        };
        match load_index(&state.paths.support, force).await {
            Ok(loaded) => {
                let available = loaded
                    .engines
                    .values()
                    .flatten()
                    .any(|release| release_source_available(loaded.base.as_deref(), release));
                let error = if available {
                    None
                } else {
                    Some(match loaded.base.as_deref() {
                        Some(base) => format!(
                            "pack 归档目录里没有可用归档；把索引列出的 tar.gz 放进 {base}，或设置 MINA_PACK_INDEX_URL"
                        ),
                        None => "没有可用的 pack 归档目录；设置 MINA_PACK_INDEX_URL 或把归档放进支持目录的 packs".into(),
                    })
                };
                PackIndexView {
                    engines: loaded.engines,
                    installed,
                    source: loaded.source,
                    source_note: loaded.note,
                    updated_at: loaded.generated_at,
                    available,
                    error,
                    cached: loaded.cached,
                }
            }
            Err(error) => PackIndexView {
                engines: BTreeMap::new(),
                installed,
                source: "unavailable".into(),
                source_note: None,
                updated_at: 0,
                available: false,
                error: Some(error),
                cached: false,
            },
        }
    }

    pub async fn start(
        self: &Arc<Self>,
        state: &Arc<AppState>,
        engine: &str,
        version: &str,
    ) -> Result<PackTaskView, String> {
        if aggregate_running(state, engine) {
            return Err(format!("{engine} 正在运行，先停止再安装或更新"));
        }
        let target = state.paths.engines_dir().join(engine).join(version);
        if target.exists() {
            return Err(format!("{engine} {version} 已经安装"));
        }
        let loaded = load_index(&state.paths.support, false).await?;
        let base = loaded.base.clone();
        let release = loaded
            .engines
            .get(engine)
            .and_then(|rows| rows.iter().find(|row| row.version == version))
            .cloned()
            .ok_or_else(|| format!("索引里没有 {engine} {version}"))?;
        validate_release(&release)?;
        let id = format!("{engine}@{version}");
        if let Some(task) = self.tasks.lock().get(&id) {
            if matches!(
                task.view.state.as_str(),
                "waiting" | "downloading" | "verifying" | "extracting"
            ) {
                return Ok(task.view.clone());
            }
        }
        let view = PackTaskView {
            id: id.clone(),
            engine: engine.to_string(),
            version: version.to_string(),
            state: "waiting".into(),
            received: 0,
            total: release.bytes,
            phase: "等待安装".into(),
            error: None,
            started_at: now_seconds(),
        };
        let cancel = CancellationToken::new();
        self.tasks.lock().insert(
            id.clone(),
            PackTask {
                view: view.clone(),
                cancel: cancel.clone(),
            },
        );
        self.emit(state, &id);
        let manager = Arc::clone(self);
        let state = state.clone();
        let engine = engine.to_string();
        let version = version.to_string();
        tauri::async_runtime::spawn(async move {
            let result = manager
                .run(
                    &state,
                    &id,
                    &engine,
                    &version,
                    &release,
                    base.as_deref(),
                    cancel,
                )
                .await;
            match result {
                Ok(()) => manager.update(&state, &id, |view| {
                    view.state = "done".into();
                    view.phase = "已安装".into();
                    view.received = view.total;
                    view.error = None;
                }),
                Err(error) => {
                    let cancelled = manager
                        .tasks
                        .lock()
                        .get(&id)
                        .map(|task| task.cancel.is_cancelled())
                        .unwrap_or(false);
                    manager.update(&state, &id, |view| {
                        view.state = if cancelled { "cancelled" } else { "failed" }.into();
                        view.phase = String::new();
                        view.error = Some(error);
                    });
                }
            }
        });
        Ok(view)
    }

    #[allow(clippy::too_many_arguments)]
    async fn run(
        self: &Arc<Self>,
        state: &Arc<AppState>,
        id: &str,
        engine: &str,
        version: &str,
        release: &PackRelease,
        base: Option<&str>,
        cancel: CancellationToken,
    ) -> Result<(), String> {
        let _guard = self.prepare.lock().await;
        if cancel.is_cancelled() {
            return Err("已取消".into());
        }
        let support = &state.paths.support;
        let temp_root = support.join(format!(".pack-{}", uuid::Uuid::new_v4().simple()));
        let archive = temp_root.with_extension("tar.gz");
        let extract = temp_root.clone();
        let _ = tokio::fs::remove_dir_all(&extract).await;
        let _ = tokio::fs::remove_file(&archive).await;

        self.update(state, id, |view| {
            view.state = "downloading".into();
            view.phase = "下载归档".into();
        });
        let download = download_archive(state, id, self, release, base, &archive, &cancel).await;
        if let Err(error) = download {
            let _ = tokio::fs::remove_file(&archive).await;
            return Err(error);
        }

        self.update(state, id, |view| {
            view.state = "verifying".into();
            view.phase = "校验 SHA-256".into();
        });
        let expected = release.sha256.trim().to_ascii_lowercase();
        if !expected.is_empty() {
            let actual = {
                let path = archive.clone();
                tauri::async_runtime::spawn_blocking(move || crate::hashing::sha256_file(&path))
                    .await
                    .map_err(|error| error.to_string())??
            };
            if actual != expected {
                let _ = tokio::fs::remove_file(&archive).await;
                return Err(format!("SHA-256 不匹配：索引 {expected}，归档 {actual}"));
            }
        }

        self.update(state, id, |view| {
            view.state = "extracting".into();
            view.phase = "解包并校验 manifest".into();
        });
        let archive_for_extract = archive.clone();
        let extract_for_task = extract.clone();
        let engine_for_task = engine.to_string();
        let version_for_task = version.to_string();
        let extracted = tauri::async_runtime::spawn_blocking(move || {
            unpack_pack(
                &archive_for_extract,
                &extract_for_task,
                &engine_for_task,
                &version_for_task,
            )
        })
        .await
        .map_err(|error| error.to_string())?;
        let root = match extracted {
            Ok(root) => root,
            Err(error) => {
                let _ = tokio::fs::remove_dir_all(&extract).await;
                let _ = tokio::fs::remove_file(&archive).await;
                return Err(error);
            }
        };

        let target = state.paths.engines_dir().join(engine).join(version);
        if let Some(parent) = target.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|error| error.to_string())?;
        }
        if target.exists() {
            let _ = tokio::fs::remove_dir_all(&extract).await;
            let _ = tokio::fs::remove_file(&archive).await;
            return Err(format!("{engine} {version} 已经安装"));
        }
        let target_for_move = target.clone();
        tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
            // Same volume: a rename publishes the whole tree or nothing.
            std::fs::rename(&root, &target_for_move).map_err(|error| error.to_string())?;
            let _ = std::process::Command::new("/usr/bin/xattr")
                .args(["-dr", "com.apple.quarantine"])
                .arg(&target_for_move)
                .status();
            Ok(())
        })
        .await
        .map_err(|error| error.to_string())??;
        let _ = tokio::fs::remove_dir_all(&extract).await;
        let _ = tokio::fs::remove_file(&archive).await;

        state.refresh_packs();
        state.log_line("app", "info", &format!("已安装运行时 {engine} {version}"));
        state.emit(
            "packs://changed",
            serde_json::json!({"engine": engine, "version": version}),
        );
        Ok(())
    }
}

#[derive(Debug)]
struct LoadedIndex {
    engines: BTreeMap<String, Vec<PackRelease>>,
    base: Option<String>,
    /// Human readable: the index URL(s), or a local path / "embedded".
    source: String,
    /// Online index URLs that contributed, persisted next to the cache.
    sources: Vec<String>,
    note: Option<String>,
    generated_at: u64,
    /// See `PackIndexView::cached`.
    cached: bool,
}

struct FetchedIndex {
    loaded: LoadedIndex,
    url: &'static str,
    priority: usize,
}

async fn load_index(support: &Path, force: bool) -> Result<LoadedIndex, String> {
    let env_url = crate::paths::env_var_string("PACK_INDEX_URL").filter(|value| !value.is_empty());
    if let Some(value) = env_url {
        if value.starts_with("http://") || value.starts_with("https://") {
            if value.starts_with("http://") && !is_loopback(&value) {
                return Err("pack 索引只接受 https（回环地址除外）".into());
            }
            let text = reqwest::Client::new()
                .get(&value)
                .timeout(Duration::from_secs(30))
                .send()
                .await
                .map_err(|error| format!("读取 pack 索引失败：{error}"))?
                .error_for_status()
                .map_err(|error| format!("读取 pack 索引失败：{error}"))?
                .text()
                .await
                .map_err(|error| error.to_string())?;
            let base = value.rsplit_once('/').map(|(base, _)| base.to_string());
            return parse_index(&text, base, value);
        }
        let path = PathBuf::from(&value);
        let text = std::fs::read_to_string(&path)
            .map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
        let base = path.parent().map(|parent| parent.display().to_string());
        return parse_index(&text, base, path.display().to_string());
    }
    match load_remote_index(support, force).await {
        Ok(loaded) => Ok(loaded),
        Err(remote_error) => {
            let base = pack_archive_base();
            let base_label = base
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "embedded".into());
            let mut loaded = parse_index(
                EMBEDDED_INDEX,
                base.as_ref().map(|path| path.display().to_string()),
                base_label,
            )?;
            // Keep the app usable offline, but never hide that the runtime list
            // is the bundled one and may lag behind the published index.
            loaded.note = Some(format!("在线索引不可达：{remote_error}"));
            loaded.source = format!("{}（内置索引）", loaded.source);
            Ok(loaded)
        }
    }
}

async fn load_remote_index(support: &Path, force: bool) -> Result<LoadedIndex, String> {
    let cache = support.join("packs").join(REMOTE_INDEX_CACHE);
    let sources_cache = support.join("packs").join(REMOTE_INDEX_CACHE_SOURCES);
    if !force {
        if let Some(loaded) = read_cached_index(&cache, &sources_cache, REMOTE_INDEX_TTL) {
            return Ok(loaded);
        }
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());
    // Both hosts are tiny JSON files; fetching them together keeps an offline
    // network from turning one page visit into two consecutive timeouts.
    let fetches = REMOTE_INDEX_URLS.iter().enumerate().map(|(priority, url)| {
        let client = client.clone();
        async move {
            fetch_remote_index(&client, url)
                .await
                .map(|loaded| FetchedIndex {
                    loaded,
                    url,
                    priority,
                })
                .map_err(|error| (*url, error))
        }
    });
    let results = futures_util::future::join_all(fetches).await;
    let mut fetched = Vec::new();
    let mut failures = Vec::new();
    for result in results {
        match result {
            Ok(row) => fetched.push(row),
            Err((url, error)) => failures.push((url, error)),
        }
    }
    if fetched.is_empty() {
        // A stale answer still beats the copy compiled into the binary.
        if let Some(mut loaded) = read_cached_index(&cache, &sources_cache, Duration::MAX) {
            loaded.note = Some(format!(
                "{}；刷新失败，继续使用缓存",
                failure_note(&failures)
            ));
            // This call already tried the network and failed; do not ask the
            // caller to immediately force another attempt.
            loaded.cached = false;
            return Ok(loaded);
        }
        return Err(failure_note(&failures));
    }
    let loaded = merge_indexes(fetched, &failures);
    write_cached_index(&cache, &sources_cache, &loaded);
    Ok(loaded)
}

async fn fetch_remote_index(client: &reqwest::Client, url: &str) -> Result<LoadedIndex, String> {
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|error| describe_http_error(&error))?;
    let response = response
        .error_for_status()
        .map_err(|error| match error.status() {
            Some(status) => format!("HTTP {status}"),
            None => describe_http_error(&error),
        })?;
    let text = response.text().await.map_err(|error| error.to_string())?;
    let base = url.rsplit_once('/').map(|(base, _)| base.to_string());
    parse_index(&text, base, url.to_string())
}

/// Merge every reachable online index. Older snapshots are applied first so a
/// newer copy wins a duplicate version; on equal timestamps the earlier source
/// in `REMOTE_INDEX_URLS` wins. One host being stale can no longer hide a pack
/// that the other host already published.
fn merge_indexes(mut fetched: Vec<FetchedIndex>, failures: &[(&str, String)]) -> LoadedIndex {
    fetched.sort_by_key(|row| (row.loaded.generated_at, std::cmp::Reverse(row.priority)));
    let mut sources = fetched
        .iter()
        .map(|row| row.url.to_string())
        .collect::<Vec<_>>();
    // Keep the configured order for hosts we know, and append any other host
    // the caller merged in (tests, future mirrors).
    sources.sort_by_key(|url| {
        REMOTE_INDEX_URLS
            .iter()
            .position(|known| *known == url.as_str())
            .unwrap_or(usize::MAX)
    });
    let generated_at = fetched
        .iter()
        .map(|row| row.loaded.generated_at)
        .max()
        .unwrap_or(0);
    let mut engines: BTreeMap<String, Vec<PackRelease>> = BTreeMap::new();
    for row in fetched {
        for (engine, releases) in row.loaded.engines {
            let merged = engines.entry(engine).or_default();
            for release in releases {
                match merged
                    .iter_mut()
                    .find(|item| item.version == release.version)
                {
                    Some(existing) => *existing = release,
                    None => merged.push(release),
                }
            }
        }
    }
    for rows in engines.values_mut() {
        rows.sort_by(|left, right| {
            crate::engine::store::version_cmp(&right.version, &left.version)
        });
    }
    LoadedIndex {
        engines,
        base: None,
        source: sources.join(" + "),
        sources,
        note: (!failures.is_empty()).then(|| failure_note(failures)),
        generated_at,
        cached: false,
    }
}

fn failure_note(failures: &[(&str, String)]) -> String {
    failures
        .iter()
        .map(|(url, error)| format!("{} 索引不可用：{error}", source_label(url)))
        .collect::<Vec<_>>()
        .join("；")
}

fn source_label(url: &str) -> &str {
    if url.contains("flashxlab.com") {
        "flashxlab.com"
    } else if url.contains("github.com") {
        "GitHub"
    } else {
        url
    }
}

fn write_cached_index(cache: &Path, sources_cache: &Path, loaded: &LoadedIndex) {
    let Some(parent) = cache.parent() else {
        return;
    };
    let _ = std::fs::create_dir_all(parent);
    let file = PackIndexFile {
        schema_version: 1,
        generated_at: loaded.generated_at,
        engines: loaded.engines.clone(),
    };
    if let Ok(text) = serde_json::to_string(&file) {
        let _ = std::fs::write(cache, text);
    }
    if let Ok(text) = serde_json::to_string(&loaded.sources) {
        let _ = std::fs::write(sources_cache, text);
    }
}

fn read_cached_index(cache: &Path, sources_cache: &Path, max_age: Duration) -> Option<LoadedIndex> {
    let modified = std::fs::metadata(cache)
        .and_then(|metadata| metadata.modified())
        .ok()?;
    let age = std::time::SystemTime::now().duration_since(modified).ok()?;
    if age > max_age {
        return None;
    }
    let text = std::fs::read_to_string(cache).ok()?;
    let sources: Vec<String> = std::fs::read_to_string(sources_cache)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    // Caches written before the site index existed only carry relative URLs
    // and no source list; they came from the GitHub release.
    let (base, label) = if sources.is_empty() {
        let github = REMOTE_INDEX_URLS[REMOTE_INDEX_URLS.len() - 1];
        (
            github.rsplit_once('/').map(|(base, _)| base.to_string()),
            github.to_string(),
        )
    } else {
        (None, sources.join(" + "))
    };
    let mut loaded = parse_index(&text, base, label).ok()?;
    if !sources.is_empty() {
        loaded.sources = sources;
    }
    loaded.source = format!("{}（缓存）", loaded.source);
    loaded.cached = true;
    Some(loaded)
}

fn parse_index(text: &str, base: Option<String>, source: String) -> Result<LoadedIndex, String> {
    // A SPA host answers unknown paths with index.html; saying "parse failed"
    // hides the actual fix (upload the JSON file, don't let the rewrite catch
    // it), so name it.
    if text.trim_start().starts_with('<') {
        return Err("返回的是网页而不是 JSON；站点可能把 pack 索引路径回退到了 index.html".into());
    }
    let index: PackIndexFile =
        serde_json::from_str(text).map_err(|error| format!("pack 索引解析失败：{error}"))?;
    let mut engines = index.engines;
    let remote_base = base
        .as_deref()
        .filter(|base| base.starts_with("https://") || base.starts_with("http://"));
    for rows in engines.values_mut() {
        rows.retain(|row| !row.version.trim().is_empty() && !row.url.trim().is_empty());
        if let Some(base) = remote_base {
            // Absolutize now: merged indexes no longer share one base, and the
            // cache stays valid even if it is read without a source URL.
            for row in rows.iter_mut() {
                let url = row.url.trim();
                if !url.starts_with("https://")
                    && !url.starts_with("http://")
                    && !url.starts_with("file:")
                {
                    row.url = format!("{}/{}", base.trim_end_matches('/'), url);
                }
            }
        }
        rows.sort_by(|left, right| {
            crate::engine::store::version_cmp(&right.version, &left.version)
        });
    }
    let sources = if source.starts_with("https://") || source.starts_with("http://") {
        vec![source.clone()]
    } else {
        Vec::new()
    };
    Ok(LoadedIndex {
        engines,
        base,
        source,
        sources,
        note: None,
        generated_at: index.generated_at,
        cached: false,
    })
}

fn pack_archive_base() -> Option<PathBuf> {
    if let Some(value) = crate::paths::env_var("PACK_ARCHIVE_DIR") {
        let path = PathBuf::from(value);
        if path.exists() {
            return Some(path);
        }
    }
    let checkout = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../dist/packs");
    if checkout.exists() {
        return Some(checkout);
    }
    let support = crate::paths::Paths::discover().support.join("packs");
    // 自动建目录：新安装没有这个目录时，用户至少可以把归档放进去；
    // 是否「可用」由 index() 按实际归档判断，空目录不会被误报成可安装。
    if !support.exists() {
        let _ = std::fs::create_dir_all(&support);
    }
    support.is_dir().then_some(support)
}

fn validate_release(release: &PackRelease) -> Result<(), String> {
    if release.sha256.len() != 64 || !release.sha256.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return Err("索引缺少有效的 sha256，拒绝安装".into());
    }
    let url = &release.url;
    if url.starts_with("http://") && !is_loopback(url) {
        return Err("pack 归档只接受 https（回环地址除外）".into());
    }
    if url.contains("://")
        && !url.starts_with("https://")
        && !url.starts_with("http://")
        && !url.starts_with("file:")
    {
        return Err("pack 归档地址无效".into());
    }
    Ok(())
}

fn is_loopback(value: &str) -> bool {
    value.starts_with("http://127.0.0.1")
        || value.starts_with("http://localhost")
        || value.starts_with("http://[::1]")
}

fn resolve_release_source(base: Option<&str>, release: &PackRelease) -> Result<Source, String> {
    let url = release.url.trim();
    if url.starts_with("https://") || url.starts_with("http://") || url.starts_with("file:") {
        return Ok(Source::Url(url.to_string()));
    }
    let Some(base) = base else {
        return Err("pack 索引使用相对地址，但本机没有 pack 归档目录".into());
    };
    if base.starts_with("https://") || base.starts_with("http://") {
        return Ok(Source::Url(format!(
            "{}/{}",
            base.trim_end_matches('/'),
            url
        )));
    }
    let path = Path::new(base).join(url);
    Ok(Source::Path(path))
}

fn release_source_available(base: Option<&str>, release: &PackRelease) -> bool {
    let url = release.url.trim();
    if url.starts_with("https://") || url.starts_with("http://") {
        return true;
    }
    if let Some(path) = url.strip_prefix("file://") {
        return Path::new(path).is_file();
    }
    let Some(base) = base else {
        return false;
    };
    if base.starts_with("https://") || base.starts_with("http://") {
        return true;
    }
    Path::new(base).join(url).is_file()
}

enum Source {
    Url(String),
    Path(PathBuf),
}

/// reqwest's Display prints only the top-level message ("error sending
/// request for url (...)"); the DNS/TLS/socket cause is in the source chain.
fn describe_http_error(error: &reqwest::Error) -> String {
    use std::error::Error as _;
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let cause_text = cause.to_string();
        if !cause_text.is_empty() && !text.contains(&cause_text) {
            text.push_str(": ");
            text.push_str(&cause_text);
        }
        source = cause.source();
    }
    text
}

async fn download_archive(
    state: &Arc<AppState>,
    id: &str,
    manager: &Arc<PackInstaller>,
    release: &PackRelease,
    base: Option<&str>,
    destination: &Path,
    cancel: &CancellationToken,
) -> Result<(), String> {
    let source = resolve_release_source(base, release)?;
    if let Some(parent) = destination.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|error| error.to_string())?;
    }
    let mut file = tokio::fs::File::create(destination)
        .await
        .map_err(|error| error.to_string())?;
    match source {
        Source::Path(path) => {
            let mut input = tokio::fs::File::open(&path)
                .await
                .map_err(|error| format!("打开 {} 失败：{error}", path.display()))?;
            let total = input
                .metadata()
                .await
                .map(|metadata| metadata.len())
                .unwrap_or(release.bytes);
            manager.update(state, id, |view| view.total = total);
            let mut received = 0u64;
            let mut buffer = vec![0u8; 256 * 1024];
            loop {
                if cancel.is_cancelled() {
                    return Err("已取消".into());
                }
                use tokio::io::AsyncReadExt;
                let read = input
                    .read(&mut buffer)
                    .await
                    .map_err(|error| error.to_string())?;
                if read == 0 {
                    break;
                }
                file.write_all(&buffer[..read])
                    .await
                    .map_err(|error| error.to_string())?;
                received += read as u64;
                manager.update(state, id, |view| view.received = received);
            }
        }
        Source::Url(url) => {
            if url.starts_with("http://") && !is_loopback(&url) {
                return Err("pack 归档只接受 https（回环地址除外）".into());
            }
            let send = || {
                state
                    .http
                    .get(&url)
                    .timeout(Duration::from_secs(3600))
                    .send()
            };
            let response = match send().await {
                Ok(response) => response,
                Err(_first) => {
                    // GitHub release assets redirect to a separate CDN; a
                    // single dropped connection is common on flaky networks and
                    // should not fail the whole install.
                    tokio::select! {
                        _ = cancel.cancelled() => return Err("已取消".into()),
                        _ = tokio::time::sleep(Duration::from_secs(2)) => {}
                    }
                    send().await.map_err(|error| {
                        format!("下载 pack 失败：{}", describe_http_error(&error))
                    })?
                }
            };
            if !response.status().is_success() {
                return Err(format!(
                    "下载 pack 失败：HTTP {}",
                    response.status().as_u16()
                ));
            }
            let total = response.content_length().unwrap_or(release.bytes);
            manager.update(state, id, |view| view.total = total);
            let mut received = 0u64;
            let mut stream = response.bytes_stream();
            let mut last_emit = std::time::Instant::now();
            loop {
                let chunk = tokio::select! {
                    _ = cancel.cancelled() => return Err("已取消".into()),
                    chunk = stream.next() => chunk,
                };
                let Some(chunk) = chunk else { break };
                let chunk = chunk.map_err(|error| error.to_string())?;
                file.write_all(&chunk)
                    .await
                    .map_err(|error| error.to_string())?;
                received += chunk.len() as u64;
                if last_emit.elapsed() >= Duration::from_millis(200) {
                    last_emit = std::time::Instant::now();
                    manager.update(state, id, |view| view.received = received);
                }
            }
        }
    }
    file.flush().await.map_err(|error| error.to_string())?;
    Ok(())
}

fn unpack_pack(
    archive_path: &Path,
    extract_dir: &Path,
    engine: &str,
    version: &str,
) -> Result<PathBuf, String> {
    let file = std::fs::File::open(archive_path).map_err(|error| error.to_string())?;
    let decoder = flate2::read::GzDecoder::new(file);
    let mut archive = tar::Archive::new(decoder);
    std::fs::create_dir_all(extract_dir).map_err(|error| error.to_string())?;
    let entries = archive.entries().map_err(|error| error.to_string())?;
    for entry in entries {
        let mut entry = entry.map_err(|error| error.to_string())?;
        let path = entry
            .path()
            .map_err(|error| error.to_string())?
            .to_path_buf();
        if !safe_relative(&path) {
            return Err(format!("归档包含越界路径：{}", path.display()));
        }
        if !entry
            .unpack_in(extract_dir)
            .map_err(|error| error.to_string())?
        {
            return Err(format!("归档拒绝解包：{}", path.display()));
        }
    }
    strip_appledouble(extract_dir);
    audit_symlinks(extract_dir)?;
    let manifest_root = if extract_dir.join("manifest.json").is_file() {
        extract_dir.to_path_buf()
    } else {
        let mut roots = std::fs::read_dir(extract_dir)
            .map_err(|error| error.to_string())?
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir() && path.join("manifest.json").is_file())
            .collect::<Vec<_>>();
        if roots.len() != 1 {
            return Err("归档里找不到唯一的 manifest.json".into());
        }
        roots.pop().unwrap()
    };
    let manifest = crate::engine::manifest::Manifest::load(&manifest_root)?;
    if manifest.id != engine {
        return Err(format!("归档的引擎 id 是 {}，期望 {engine}", manifest.id));
    }
    if manifest.version != version {
        return Err(format!(
            "归档版本 {} 与索引 {version} 不一致",
            manifest.version
        ));
    }
    Ok(manifest_root)
}

fn safe_relative(path: &Path) -> bool {
    !path.is_absolute()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_) | Component::CurDir))
}

/// macOS archives commonly carry `._name` AppleDouble sidecars and a
/// `__MACOSX` directory. They are metadata, not pack files; leaving them behind
/// makes `ls` in the installed pack look broken.
fn strip_appledouble(root: &Path) {
    for entry in walk(root) {
        let name = entry
            .file_name()
            .map(|value| value.to_string_lossy().to_string());
        if let Some(name) = name {
            if name.starts_with("._") || name == ".DS_Store" || name == "__MACOSX" {
                if entry.is_dir() {
                    let _ = std::fs::remove_dir_all(&entry);
                } else {
                    let _ = std::fs::remove_file(&entry);
                }
            }
        }
    }
}

fn audit_symlinks(root: &Path) -> Result<(), String> {
    for entry in walk(root) {
        let Ok(metadata) = std::fs::symlink_metadata(&entry) else {
            continue;
        };
        if !metadata.file_type().is_symlink() {
            continue;
        }
        let target = std::fs::read_link(&entry).map_err(|error| error.to_string())?;
        if target.is_absolute() {
            return Err(format!("归档里的软链指向绝对路径：{}", entry.display()));
        }
        let resolved = entry.parent().unwrap_or(root).join(&target);
        let normalized = normalize(&resolved);
        if !normalized.starts_with(normalize(root)) {
            return Err(format!("归档里的软链爬出 pack：{}", entry.display()));
        }
    }
    Ok(())
}

fn walk(root: &Path) -> Vec<PathBuf> {
    let mut result = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(path) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&path) else {
            continue;
        };
        for entry in entries.flatten() {
            let child = entry.path();
            if let Ok(file_type) = entry.file_type() {
                if file_type.is_dir() {
                    stack.push(child.clone());
                }
            }
            result.push(child);
        }
    }
    result
}

fn normalize(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                result.pop();
            }
            Component::CurDir => {}
            other => result.push(other.as_os_str()),
        }
    }
    result
}

fn aggregate_running(state: &Arc<AppState>, engine: &str) -> bool {
    // Helper slots (the image runtime) load the same pack, so they block a
    // removal just like the foreground process does.
    state.runtime.engine_running(engine)
}

pub fn remove_pack(state: &Arc<AppState>, engine: &str, version: &str) -> Result<(), String> {
    if aggregate_running(state, engine) {
        return Err("引擎正在运行，先停止再卸载".into());
    }
    let pack = {
        let packs = state.packs.read();
        packs
            .by_engine
            .get(engine)
            .and_then(|rows| rows.iter().find(|pack| pack.version == version))
            .cloned()
    };
    let Some(pack) = pack else {
        return Err("没有找到这个运行时".into());
    };
    if !pack.removable || !pack.root.starts_with(state.paths.engines_dir()) {
        return Err("随应用分发或 checkout 里的 pack 不能删除".into());
    }
    std::fs::remove_dir_all(&pack.root).map_err(|error| error.to_string())?;
    if let Some(parent) = pack.root.parent() {
        if std::fs::read_dir(parent)
            .map(|mut rows| rows.next().is_none())
            .unwrap_or(false)
        {
            let _ = std::fs::remove_dir(parent);
        }
    }
    state.refresh_packs();
    state.log_line("app", "info", &format!("已卸载运行时 {engine} {version}"));
    state.emit(
        "packs://changed",
        serde_json::json!({"engine": engine, "removed": version}),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_known_vector() {
        let dir = std::env::temp_dir().join(format!("flashcat-sha-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("abc.txt");
        std::fs::write(&path, b"abc").unwrap();
        assert_eq!(
            crate::hashing::sha256_file(&path).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn relative_paths_are_fenced() {
        assert!(safe_relative(Path::new("pack/manifest.json")));
        assert!(!safe_relative(Path::new("../evil")));
        assert!(!safe_relative(Path::new("/tmp/evil")));
    }

    #[test]
    fn absolute_release_urls_need_no_local_base() {
        let release = PackRelease {
            url: "https://example.com/pack.tar.gz".into(),
            ..Default::default()
        };
        assert!(release_source_available(None, &release));
        assert!(matches!(
            resolve_release_source(None, &release),
            Ok(Source::Url(_))
        ));
    }

    #[test]
    fn relative_release_urls_require_a_base() {
        let release = PackRelease {
            url: "pack.tar.gz".into(),
            ..Default::default()
        };
        assert!(!release_source_available(None, &release));
        assert!(resolve_release_source(None, &release).is_err());
    }

    #[test]
    fn local_availability_checks_the_archive_file() {
        let dir = std::env::temp_dir().join(format!("flashcat-index-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let release = PackRelease {
            url: "pack.tar.gz".into(),
            ..Default::default()
        };
        let base = dir.to_string_lossy().to_string();
        assert!(!release_source_available(Some(&base), &release));
        std::fs::write(dir.join("pack.tar.gz"), b"x").unwrap();
        assert!(release_source_available(Some(&base), &release));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn unpack_validates_manifest_identity() {
        let dir = std::env::temp_dir().join(format!("flashcat-pack-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let root = dir.join("fake-1.0.0");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("manifest.json"),
            br#"{"schemaVersion":1,"id":"fake","name":"Fake","version":"1.0.0","entrypoint":"serve"}"#,
        )
        .unwrap();
        std::fs::write(root.join("serve"), b"#!/bin/sh\n").unwrap();
        let archive_path = dir.join("fake.tar.gz");
        {
            let file = std::fs::File::create(&archive_path).unwrap();
            let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
            let mut builder = tar::Builder::new(encoder);
            builder.append_dir_all("fake-1.0.0", &root).unwrap();
            let encoder = builder.into_inner().unwrap();
            encoder.finish().unwrap();
        }
        let extract = dir.join("out");
        let found = unpack_pack(&archive_path, &extract, "fake", "1.0.0").unwrap();
        assert!(found.join("manifest.json").is_file());
        assert!(unpack_pack(&archive_path, &extract, "other", "1.0.0").is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn remote_index_rebases_relative_archive_urls() {
        let text = r#"{"schemaVersion":1,"generatedAt":10,"engines":{"splash":[
            {"version":"1.7.6","url":"splash-1.7.6.tar.gz","sha256":"aa","bytes":1}
        ]}}"#;
        let loaded = parse_index(
            text,
            Some("https://packs.example.com".into()),
            "https://packs.example.com/pack-index.json".into(),
        )
        .unwrap();
        assert_eq!(loaded.generated_at, 10);
        assert_eq!(
            loaded.engines["splash"][0].url,
            "https://packs.example.com/splash-1.7.6.tar.gz"
        );
    }

    #[test]
    fn html_fallback_is_reported_as_a_page_not_json() {
        let error = parse_index(
            "<!doctype html><title>flashXlab</title>",
            Some("https://packs.example.com".into()),
            "https://packs.example.com/pack-index.json".into(),
        )
        .unwrap_err();
        assert!(error.contains("网页而不是 JSON"), "{error}");
    }

    #[test]
    fn cached_remote_index_is_marked_for_stale_while_revalidate() {
        let dir =
            std::env::temp_dir().join(format!("flashcat-pack-cache-{}", uuid::Uuid::new_v4()));
        let cache = dir.join("pack-index.remote.json");
        let sources = dir.join("pack-index.remote.sources");
        let loaded = parse_index(
            r#"{"schemaVersion":1,"generatedAt":10,"engines":{"splash":[
                {"version":"1.7.5","url":"a.tar.gz","sha256":"aa","bytes":1}
            ]}}"#,
            Some("https://packs.example.com".into()),
            "https://packs.example.com/pack-index.json".into(),
        )
        .unwrap();
        assert!(!loaded.cached);
        write_cached_index(&cache, &sources, &loaded);
        let read = read_cached_index(&cache, &sources, Duration::from_secs(60)).unwrap();
        assert!(read.cached);
        assert!(read.source.contains("缓存"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn merge_unions_engines_and_prefers_the_newer_copy() {
        let older = FetchedIndex {
            loaded: parse_index(
                r#"{"schemaVersion":1,"generatedAt":10,"engines":{"splash":[
                    {"version":"1.7.5","url":"a.tar.gz","sha256":"aa","bytes":1}
                ]}}"#,
                Some("https://packs.example.com".into()),
                "https://packs.example.com/pack-index.json".into(),
            )
            .unwrap(),
            url: "https://packs.example.com/pack-index.json",
            priority: 0,
        };
        let newer = FetchedIndex {
            loaded: parse_index(
                r#"{"schemaVersion":1,"generatedAt":20,"engines":{"splash":[
                    {"version":"1.7.6","url":"b.tar.gz","sha256":"bb","bytes":2}
                ]}}"#,
                Some("https://github.com/x/y".into()),
                "https://github.com/x/y/pack-index.json".into(),
            )
            .unwrap(),
            url: "https://github.com/x/y/pack-index.json",
            priority: 1,
        };
        let merged = merge_indexes(vec![older, newer], &[]);
        let versions: Vec<&str> = merged.engines["splash"]
            .iter()
            .map(|row| row.version.as_str())
            .collect();
        assert_eq!(versions, vec!["1.7.6", "1.7.5"]);
        assert_eq!(
            merged.engines["splash"][0].url,
            "https://github.com/x/y/b.tar.gz"
        );
        assert_eq!(merged.generated_at, 20);
        assert_eq!(merged.sources.len(), 2);
    }
}
