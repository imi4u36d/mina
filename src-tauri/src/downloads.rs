// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

use crate::hub::{self, HubFile};
use crate::logs::now_seconds;
use crate::paths::{self, Paths};

/// Presence of this file marks a model directory as a still-running or
/// interrupted download. The model scanner skips these directories, so a
/// half-downloaded 36 GB folder never appears as an installed model.
pub(crate) const INCOMPLETE_MARKER: &str = ".mina-incomplete";

/// Marks a repository folder as a standalone DFlash2 draft head. The model
/// scanner uses it to hide the folder from launch targets even when the
/// repository name does not carry the family's `DFlash2` suffix.
pub(crate) const DRAFT_MARKER: &str = ".mina-draft";

/// The files MINA wrote into a model folder, the remote change token each
/// one carried, and the SHA-256 of the bytes on disk. Updates diff the
/// repository against this record instead of transferring the whole model
/// again; `complete` stays false until the first download has every file, so a
/// later restart never mistakes a paused half-download for an installed model.
const MODEL_MANIFEST: &str = ".mina-files.json";

/// First update of a folder downloaded before manifests existed: there is no
/// stored hash, so every file the source publishes a SHA-256 for is read once
/// locally. The digest is then written to the manifest, making later updates
/// a metadata-only comparison. Files the source only identifies by a git blob
/// id are verified the same way up to this size; larger non-LFS blobs are
/// rare and fall back to the size check.
const GIT_BLOB_VERIFY_LIMIT: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct ModelManifest {
    repo: String,
    variant: Option<String>,
    companion: Option<String>,
    source: Option<String>,
    complete: bool,
    files: Vec<ModelFileRecord>,
    updated_at: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct ModelFileRecord {
    remote: String,
    local: String,
    bytes: u64,
    /// SHA-256 of the bytes written locally. Compared with the source's hash
    /// when it publishes one, and recorded for every new download so later
    /// updates do not need to re-read the file.
    sha256: Option<String>,
    /// The source's change token when this file was written. Only compared
    /// when the source does not publish a content hash.
    etag: Option<String>,
}

impl ModelManifest {
    fn load(root: &Path) -> Self {
        let path = root.join(MODEL_MANIFEST);
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn save(&self, root: &Path) -> Result<(), String> {
        let path = root.join(MODEL_MANIFEST);
        let temporary = root.join(format!("{MODEL_MANIFEST}.tmp"));
        let text = serde_json::to_string_pretty(self)
            .map_err(|error| format!("模型清单编码失败：{error}"))?;
        std::fs::write(&temporary, text).map_err(|error| format!("写入模型清单失败：{error}"))?;
        std::fs::rename(&temporary, &path).map_err(|error| format!("更新模型清单失败：{error}"))
    }
}

/// Whether a folder has a finished MINA download. A manifest written by a
/// run that never completed keeps `complete` false even if some files exist.
fn manifest_complete(root: &Path) -> bool {
    root.join(MODEL_MANIFEST).is_file() && ModelManifest::load(root).complete
}

/// A folder that already holds usable files (a manifest from this app, or
/// weights from an older download). An incomplete marker always wins.
fn looks_installed(root: &Path) -> bool {
    root.is_dir()
        && !root.join(INCOMPLETE_MARKER).exists()
        && (manifest_complete(root) || model_dir_has_files(root))
}

/// One local copy of a repository, used by the model square to preselect the
/// variant/companion an update should keep and to say whether "更新" applies.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoInstall {
    pub engine: Option<String>,
    pub shared: bool,
    pub destination: String,
    pub variant: Option<String>,
    pub companion: Option<String>,
    pub source: Option<String>,
    pub complete: bool,
    pub modified: f64,
    /// Top-level file names, so the model square can infer the quantization of
    /// a copy downloaded before manifests existed.
    pub files: Vec<String>,
}

pub fn installs_for(paths: &Paths, repo: &str) -> Vec<RepoInstall> {
    let base = paths::repository_base(repo.trim());
    if !paths::is_safe_repository(base) {
        return Vec::new();
    }
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut result = Vec::new();
    let shared = crate::sharing::shared_path(paths, base);
    if let Some(view) = install_view(None, true, &shared, &mut seen) {
        result.push(view);
    }
    let packs = crate::engine::store::InstalledPacks::scan(paths);
    for engine in crate::engine::descriptor::catalog_ids() {
        let layout = packs
            .latest(engine)
            .map(|pack| pack.descriptor().model_layout)
            .unwrap_or_else(|| crate::engine::descriptor::descriptor(engine).model_layout);
        let path = crate::engine::store::model_path(paths, engine, layout, base);
        if let Some(view) = install_view(Some(engine), false, &path, &mut seen) {
            result.push(view);
        }
    }
    result
}

fn install_view(
    engine: Option<&str>,
    shared: bool,
    root: &Path,
    seen: &mut Vec<PathBuf>,
) -> Option<RepoInstall> {
    if !root.is_dir() || root.join(INCOMPLETE_MARKER).is_file() || !model_dir_has_files(root) {
        return None;
    }
    // A shared copy and the engine link that points at it are one install, not
    // two. Canonicalizing also keeps a dangling or recursive link out.
    let normalized = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    if seen.contains(&normalized) {
        return None;
    }
    seen.push(normalized);
    let manifest = ModelManifest::load(root);
    let has_manifest = root.join(MODEL_MANIFEST).is_file();
    let modified = std::fs::metadata(root)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs_f64())
        .unwrap_or_default();
    let files = std::fs::read_dir(root)
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| entry.path().is_file())
                .filter_map(|entry| {
                    let name = entry.file_name().to_string_lossy().to_string();
                    (!name.starts_with('.')).then_some(name)
                })
                .collect()
        })
        .unwrap_or_default();
    Some(RepoInstall {
        engine: engine.map(str::to_string),
        shared,
        destination: root.display().to_string(),
        variant: manifest.variant.clone(),
        companion: manifest.companion.clone(),
        source: manifest.source.clone(),
        // A copy downloaded before manifests existed is still a usable model;
        // a manifest that never reached `complete` is not.
        complete: if has_manifest {
            manifest.complete
        } else {
            true
        },
        modified,
        files,
    })
}

fn model_dir_has_files(root: &Path) -> bool {
    std::fs::read_dir(root)
        .map(|entries| {
            entries
                .flatten()
                .any(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        })
        .unwrap_or(false)
}

/// One entry of a download selection with the decision the pre-pass made.
struct FileDecision {
    fetch: bool,
    /// The record to keep when the file is already correct. Missing when the
    /// file must be transferred.
    record: Option<ModelFileRecord>,
    /// How many bytes were read while verifying this file locally. Drives the
    /// "verifying" progress bar on a first update of an old download.
    verified_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct DownloadTask {
    pub id: String,
    pub engine: String,
    pub repo: String,
    pub variant: Option<String>,
    pub model: String,
    pub state: String,
    pub received: u64,
    pub total: u64,
    pub files_done: u64,
    pub files_total: u64,
    pub destination: String,
    pub error: Option<String>,
    /// Present for a shared download: the engines the copy is authorized for.
    /// `engine` stays the lead engine so existing UI grouping keeps working.
    pub shared: Option<Vec<String>>,
    /// `huggingFace`, `hfMirror` or `modelScope`. None on tasks written before
    /// the source was recorded; those were all Hugging Face.
    pub source: Option<String>,
    /// The shared companion file chosen for a split build, such as the n-gram
    /// table a split GGUF's missing part holds.
    pub companion: Option<String>,
    /// A Splash download that writes into a model folder of its own instead of
    /// the pack installer's shared root, so cleanup can delete it with the
    /// task.
    pub dedicated: bool,
    /// A DFlash2 draft head installed as a repository of its own. It is never
    /// a launchable model and bypasses Splash's pack installer; `--draft`
    /// points at its directory.
    pub draft: bool,
    /// This run diffs an already-installed model folder and transfers only the
    /// files the repository changed. A failed update must never delete the
    /// folder or hide it from the model list.
    pub updating: bool,
    /// `verifying` while local files are hashed to decide an update; empty
    /// during a normal transfer.
    pub phase: String,
    pub started_at: f64,
    pub updated_at: f64,
}

/// How a paused task starts again. A draft head must keep its own installer
/// even though its task names Splash as the engine; the generic Splash path
/// runs the pack installer and rejects a repository without tokenizer files.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ResumeTarget {
    Draft,
    Shared(Vec<String>),
    Engine(String),
}

pub(crate) fn resume_target(task: &DownloadTask) -> ResumeTarget {
    // Older builds could turn a paused draft into a generic Splash task before
    // this route existed; the repository name still identifies the head, so
    // retrying it must not send it back through the pack installer.
    if task.draft
        || (task.shared.is_none()
            && task.engine == "splash"
            && crate::models::is_draft_model(&task.repo))
    {
        ResumeTarget::Draft
    } else if let Some(engines) = task.shared.as_ref() {
        ResumeTarget::Shared(engines.clone())
    } else {
        ResumeTarget::Engine(task.engine.clone())
    }
}

struct TaskRuntime {
    task: DownloadTask,
    cancel: CancellationToken,
    /// Bumped every time a task is (re)started. A cancelled run that is still
    /// unwinding must not overwrite the state of the run that replaced it.
    epoch: u64,
}

/// Whether another live task of the same repository writes into the same
/// folder. The task id carries the variant while `model_path` drops it, so two
/// variants would otherwise transfer into one directory and clobber each
/// other's partial files and manifest.
fn same_folder_running(tasks: &HashMap<String, TaskRuntime>, task: &DownloadTask) -> bool {
    tasks.values().any(|runtime| {
        runtime.task.id != task.id
            && runtime.task.repo == task.repo
            && runtime.task.destination == task.destination
            && matches!(runtime.task.state.as_str(), "downloading" | "pending")
    })
}

pub struct DownloadManager {
    tasks: Mutex<HashMap<String, TaskRuntime>>,
    path: PathBuf,
    /// Serializes state-file writes. Two runs (a command thread and a finished
    /// transfer, say) snapshotting at the same moment would otherwise write
    /// the same file at once and could truncate each other's JSON.
    persist_lock: Mutex<()>,
    next_epoch: AtomicU64,
}

impl DownloadManager {
    pub fn load(paths: &Paths) -> Self {
        let path = paths.download_tasks_file();
        let mut tasks = HashMap::new();
        if let Ok(text) = std::fs::read_to_string(&path) {
            match serde_json::from_str::<Vec<DownloadTask>>(&text) {
                Ok(stored) => {
                    for mut task in stored {
                        // A download cannot survive the process that was writing it;
                        // paused tasks keep their partial files and resume later.
                        if task.state == "downloading" || task.state == "pending" {
                            task.state = "paused".into();
                        }
                        // Older versions wrote straight into the model directory and
                        // left no marker; mark interrupted tasks on load so their
                        // partial folders stay out of the installed-model list.
                        if matches!(task.state.as_str(), "paused" | "failed" | "cancelled") {
                            let destination = PathBuf::from(&task.destination);
                            // A failed update points at a model that was complete
                            // before the run; hiding it (or worse, deleting it on
                            // cleanup) would take away weights the user still has.
                            if destination.is_dir() && !manifest_complete(&destination) {
                                let _ = std::fs::write(
                                    destination.join(INCOMPLETE_MARKER),
                                    b"incomplete",
                                );
                            }
                        }
                        tasks.insert(
                            task.id.clone(),
                            TaskRuntime {
                                task,
                                cancel: CancellationToken::new(),
                                epoch: 0,
                            },
                        );
                    }
                }
                Err(error) => {
                    // Keep the unreadable file for recovery. Starting empty
                    // would let the next persist overwrite the evidence and
                    // silently drop every paused task's resume metadata.
                    let backup = path.with_extension("corrupt");
                    match std::fs::rename(&path, &backup) {
                        Ok(()) => eprintln!(
                            "下载任务记录解析失败（{error}），已备份到 {}",
                            backup.display()
                        ),
                        Err(rename_error) => eprintln!(
                            "下载任务记录解析失败（{error}），备份到 {} 也失败：{rename_error}",
                            backup.display()
                        ),
                    }
                }
            }
        }
        Self {
            tasks: Mutex::new(tasks),
            path,
            persist_lock: Mutex::new(()),
            next_epoch: AtomicU64::new(1),
        }
    }

    pub fn list(&self) -> Vec<DownloadTask> {
        let mut tasks: Vec<DownloadTask> = self
            .tasks
            .lock()
            .values()
            .map(|runtime| runtime.task.clone())
            .collect();
        tasks.sort_by(|left, right| {
            right
                .updated_at
                .partial_cmp(&left.updated_at)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        tasks
    }

    pub fn pause(&self, id: &str) {
        let mut tasks = self.tasks.lock();
        if let Some(runtime) = tasks.get_mut(id) {
            runtime.cancel.cancel();
            runtime.task.state = "paused".into();
            runtime.task.updated_at = now_seconds();
        }
        drop(tasks);
        self.persist();
    }

    pub fn cancel(&self, id: &str) {
        let mut tasks = self.tasks.lock();
        if let Some(runtime) = tasks.get_mut(id) {
            runtime.cancel.cancel();
            runtime.task.state = "cancelled".into();
            runtime.task.error = None;
            runtime.task.updated_at = now_seconds();
        }
        drop(tasks);
        self.persist();
    }

    pub async fn remove(&self, id: &str) -> Result<(), String> {
        let runtime = self.tasks.lock().remove(id);
        if let Some(runtime) = runtime {
            runtime.cancel.cancel();
            let destination = PathBuf::from(&runtime.task.destination);
            // A Splash task normally downloads into the whole `models/splash`
            // root: its installer decides where each assembly goes, and
            // deleting that root would take every installed Splash model with
            // the record. A synthesized build owns a folder of its own, which
            // can go with the cancelled task.
            let splash =
                runtime.task.engine == "splash" && !runtime.task.dedicated && !runtime.task.draft;
            // Cleanup only deletes a folder this task created. A folder that
            // already holds a usable model survives even when the task was
            // started without the update flag (an API client, say).
            let installed = looks_installed(&destination);
            // The task id carries the variant while the folder does not, so
            // another variant of the same repository may still be tracked on
            // this path. Deleting the folder would take its files and its
            // resume metadata; the guard here is per folder, not per task.
            let folder_in_use = self
                .tasks
                .lock()
                .values()
                .any(|peer| peer.task.destination == runtime.task.destination);
            if !splash
                && !folder_in_use
                && !runtime.task.updating
                && !installed
                && destination.exists()
                && runtime.task.state != "done"
            {
                // A multi-GB model directory must never be deleted on the IPC
                // thread: remove_dir_all can stall long enough to freeze the
                // whole window while the user is cleaning up a cancelled task.
                tauri::async_runtime::spawn_blocking(move || {
                    std::fs::remove_dir_all(&destination)
                        .map_err(|error| format!("删除下载目录失败：{error}"))
                })
                .await
                .map_err(|error| error.to_string())??;
            }
        }
        self.persist();
        Ok(())
    }

    /// Download once into `shared-models/<owner--repo>` and authorize the
    /// selected engines. The actual filesystem links are made after the files
    /// are complete, so a half-download can never look like a usable model.
    #[allow(clippy::too_many_arguments)]
    pub fn start_shared_with_source(
        self: &Arc<Self>,
        state: &Arc<crate::state::AppState>,
        engines: &[String],
        repo: &str,
        variant: Option<String>,
        companion: Option<String>,
        source: &str,
        update: bool,
    ) -> Result<DownloadTask, String> {
        let source = crate::hub::normalized_source(source).to_string();
        let repo = repo.trim().to_string();
        let base = paths::repository_base(&repo).to_string();
        if !paths::is_safe_repository(&base) {
            return Err("仓库名必须是 owner/name".into());
        }
        let mut targets: Vec<String> = Vec::new();
        for engine in engines {
            if !crate::engine::descriptor::catalog_ids().contains(&engine.as_str()) {
                return Err(format!("未知引擎：{engine}"));
            }
            if !targets.contains(engine) {
                targets.push(engine.clone());
            }
        }
        if targets.is_empty() {
            return Err("共享下载至少要选择一个引擎".into());
        }
        let destination = crate::sharing::shared_path(&state.paths, &base);
        if !paths::contains(&destination, &state.paths.shared_models_dir()) {
            return Err("共享下载目标不在共享模型目录内".into());
        }
        let folder = crate::sharing::folder(&base);
        let id = format!(
            "shared:{folder}{}",
            task_variant_key(variant.as_deref(), companion.as_deref())
        );
        let updating = update && looks_installed(&destination);
        let task = DownloadTask {
            id: id.clone(),
            engine: targets[0].clone(),
            repo: base.clone(),
            variant: variant.clone(),
            companion: companion.clone(),
            model: folder,
            state: "pending".into(),
            destination: destination.display().to_string(),
            shared: Some(targets.clone()),
            source: Some(source.clone()),
            updating,
            started_at: now_seconds(),
            updated_at: now_seconds(),
            ..DownloadTask::default()
        };
        let cancel = CancellationToken::new();
        let epoch = self.next_epoch.fetch_add(1, Ordering::Relaxed);
        {
            // The duplicate check and the insert share one lock: two callers
            // arriving together must not both start the same folder.
            let mut tasks = self.tasks.lock();
            if let Some(runtime) = tasks.get(&id) {
                if matches!(runtime.task.state.as_str(), "downloading" | "pending") {
                    return Ok(runtime.task.clone());
                }
            }
            if destination.is_dir() && !update {
                // A complete shared copy is not downloaded twice. A paused or
                // failed task may resume into its existing partial files.
                let resumable = tasks
                    .get(&id)
                    .map(|runtime| {
                        matches!(
                            runtime.task.state.as_str(),
                            "paused" | "failed" | "cancelled"
                        )
                    })
                    .unwrap_or(false);
                if !resumable {
                    return Err(format!("「{base}」已经在本机的共享目录里，不用重复下载"));
                }
            }
            if same_folder_running(&tasks, &task) {
                return Err(format!("「{base}」正在下载另一个版本，请先暂停或等它完成"));
            }
            tasks.insert(
                id.clone(),
                TaskRuntime {
                    task: task.clone(),
                    cancel: cancel.clone(),
                    epoch,
                },
            );
        }
        self.persist();
        let manager = Arc::clone(self);
        let state = state.clone();
        tauri::async_runtime::spawn(async move {
            manager.run(state, id, cancel, epoch).await;
        });
        Ok(task)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start_with_source(
        self: &Arc<Self>,
        state: &Arc<crate::state::AppState>,
        engine: &str,
        repo: &str,
        variant: Option<String>,
        companion: Option<String>,
        source: &str,
        update: bool,
    ) -> Result<DownloadTask, String> {
        let source = crate::hub::normalized_source(source).to_string();
        if source == "modelScope" && engine == "splash" {
            return Err("Splash 的专用安装器只支持 Hugging Face；ModelScope 请用共享下载，或选 oMLX / MTPLX / MLX-Serve".into());
        }
        let repo = repo.trim().to_string();
        let base = paths::repository_base(&repo).to_string();
        if !paths::is_safe_repository(&base) {
            return Err("仓库名必须是 owner/name".into());
        }
        let layout = crate::models::pack_layout(&state.paths, engine);
        let destination = if engine == "splash" {
            state.paths.models_dir(engine)
        } else {
            crate::engine::store::model_path(&state.paths, engine, layout, &repo)
        };
        if !paths::contains(&destination, &state.paths.models_root()) {
            return Err("下载目标不在模型目录内".into());
        }
        let id = format!(
            "{engine}:{}{}",
            paths::model_folder_name(&base),
            task_variant_key(variant.as_deref(), companion.as_deref())
        );
        let model = match layout {
            _ if engine == "splash" => match variant.as_deref() {
                Some(value) => format!("{base}:{value}"),
                None => base.clone(),
            },
            crate::engine::descriptor::ModelLayout::Nested => base.clone(),
            _ => paths::model_folder_name(&base),
        };
        // Splash's installer owns the whole `models/splash` root, so its
        // presence says nothing about this repository. Its synthesized builds
        // still get the update flag from `download_planned`, once the
        // dedicated folder is known.
        let updating = update && engine != "splash" && looks_installed(&destination);
        let task = DownloadTask {
            id: id.clone(),
            engine: engine.to_string(),
            repo: base.clone(),
            variant: variant.clone(),
            companion: companion.clone(),
            model,
            state: "pending".into(),
            destination: destination.display().to_string(),
            source: Some(source.clone()),
            updating,
            started_at: now_seconds(),
            updated_at: now_seconds(),
            ..DownloadTask::default()
        };
        let cancel = CancellationToken::new();
        let epoch = self.next_epoch.fetch_add(1, Ordering::Relaxed);
        {
            let mut tasks = self.tasks.lock();
            if let Some(runtime) = tasks.get(&id) {
                if matches!(runtime.task.state.as_str(), "downloading" | "pending") {
                    return Ok(runtime.task.clone());
                }
            }
            if same_folder_running(&tasks, &task) {
                return Err(format!("「{base}」正在下载另一个版本，请先暂停或等它完成"));
            }
            tasks.insert(
                id.clone(),
                TaskRuntime {
                    task: task.clone(),
                    cancel: cancel.clone(),
                    epoch,
                },
            );
        }
        self.persist();
        let manager = Arc::clone(self);
        let state = state.clone();
        tauri::async_runtime::spawn(async move {
            manager.run(state, id, cancel, epoch).await;
        });
        Ok(task)
    }

    /// Install a DFlash2 draft head as its own repository beside the models
    /// it serves. Splash's pack installer prepares launchable targets, not
    /// auxiliary heads, so this path writes the repository's files directly
    /// into `models/splash/<owner>/<repo>`; the model page's draft scanner
    /// then offers it for the matching family.
    pub fn start_draft_with_source(
        self: &Arc<Self>,
        state: &Arc<crate::state::AppState>,
        repo: &str,
        variant: Option<String>,
        source: &str,
        update: bool,
    ) -> Result<DownloadTask, String> {
        let source = crate::hub::normalized_source(source).to_string();
        let repo = repo.trim().to_string();
        let base = paths::repository_base(&repo).to_string();
        if !paths::is_safe_repository(&base) {
            return Err("仓库名必须是 owner/name".into());
        }
        let destination = draft_destination(&state.paths, &base)?;
        if !crate::models::path_within_models(&state.paths, &destination) {
            return Err("草稿头安装目标不在模型目录内".into());
        }
        // Write the role marker before the transfer so an interrupted folder
        // is never mistaken for a launchable model; the incomplete marker
        // still keeps it out of both lists until the files are whole.
        std::fs::create_dir_all(&destination).map_err(|error| error.to_string())?;
        std::fs::write(destination.join(DRAFT_MARKER), b"dflash2")
            .map_err(|error| format!("写入草稿头标记失败：{error}"))?;
        let folder = paths::model_folder_name(&base);
        let id = format!(
            "draft:{folder}{}",
            task_variant_key(variant.as_deref(), None)
        );
        let updating = update && looks_installed(&destination);
        let task = DownloadTask {
            id: id.clone(),
            engine: "splash".into(),
            repo: base.clone(),
            variant: variant.clone(),
            model: base.clone(),
            state: "pending".into(),
            destination: destination.display().to_string(),
            source: Some(source.clone()),
            updating,
            draft: true,
            started_at: now_seconds(),
            updated_at: now_seconds(),
            ..DownloadTask::default()
        };
        let cancel = CancellationToken::new();
        let epoch = self.next_epoch.fetch_add(1, Ordering::Relaxed);
        {
            let mut tasks = self.tasks.lock();
            if let Some(runtime) = tasks.get(&id) {
                if matches!(runtime.task.state.as_str(), "downloading" | "pending") {
                    return Ok(runtime.task.clone());
                }
            }
            if same_folder_running(&tasks, &task) {
                return Err(format!("「{base}」正在下载另一个版本，请先暂停或等它完成"));
            }
            tasks.insert(
                id.clone(),
                TaskRuntime {
                    task: task.clone(),
                    cancel: cancel.clone(),
                    epoch,
                },
            );
        }
        self.persist();
        let manager = Arc::clone(self);
        let state = state.clone();
        tauri::async_runtime::spawn(async move {
            manager.run(state, id, cancel, epoch).await;
        });
        Ok(task)
    }

    async fn run(
        self: Arc<Self>,
        state: Arc<crate::state::AppState>,
        id: String,
        cancel: CancellationToken,
        epoch: u64,
    ) {
        let (engine, repo, variant, companion, destination, shared, source, updating, draft) = {
            let tasks = self.tasks.lock();
            let Some(runtime) = tasks.get(&id) else {
                return;
            };
            if runtime.epoch != epoch {
                return;
            }
            (
                runtime.task.engine.clone(),
                runtime.task.repo.clone(),
                runtime.task.variant.clone(),
                runtime.task.companion.clone(),
                PathBuf::from(&runtime.task.destination),
                runtime.task.shared.clone(),
                runtime
                    .task
                    .source
                    .clone()
                    .unwrap_or_else(|| "huggingFace".into()),
                runtime.task.updating,
                runtime.task.draft,
            )
        };
        self.announce_state(&state, &id, epoch, "downloading", None);
        let result = if draft || shared.is_some() {
            self.download_all(
                &state,
                &id,
                epoch,
                &engine,
                &repo,
                variant.as_deref(),
                companion.as_deref(),
                &destination,
                &cancel,
                &source,
                updating,
            )
            .await
        } else if engine == "splash" {
            self.prepare_splash(
                &state,
                &id,
                epoch,
                &repo,
                variant.as_deref(),
                companion.as_deref(),
                &cancel,
                &source,
            )
            .await
        } else {
            self.download_all(
                &state,
                &id,
                epoch,
                &engine,
                &repo,
                variant.as_deref(),
                companion.as_deref(),
                &destination,
                &cancel,
                &source,
                updating,
            )
            .await
        };
        if let Err(error) = result {
            if cancel.is_cancelled() {
                // `cancel_download` already marked the task cancelled; an
                // unwinding run must not turn that into "paused".
                let cancelled = self
                    .tasks
                    .lock()
                    .get(&id)
                    .map(|runtime| runtime.task.state == "cancelled")
                    .unwrap_or(false);
                self.announce_state(
                    &state,
                    &id,
                    epoch,
                    if cancelled { "cancelled" } else { "paused" },
                    None,
                );
            } else {
                self.announce_state(&state, &id, epoch, "failed", Some(error));
            }
            return;
        }
        if let Some(engines) = shared {
            if let Err(error) = crate::sharing::grant(&state.paths, &repo, &engines) {
                self.announce_state(
                    &state,
                    &id,
                    epoch,
                    "failed",
                    Some(format!("共享授权写入失败：{error}")),
                );
                return;
            }
            state.log_line(
                "app",
                "info",
                &format!("共享模型就绪：{repo} → {}", engines.join(", ")),
            );
        }
        // A Splash build that needed a synthesized part downloads into a model
        // folder of its own, chosen after this run started, and the pre-pass
        // decides whether this run is an update: read both from the task's
        // current state rather than the values captured above.
        let (destination, updating) = self
            .tasks
            .lock()
            .get(&id)
            .map(|runtime| {
                (
                    PathBuf::from(&runtime.task.destination),
                    runtime.task.updating,
                )
            })
            .unwrap_or((destination, updating));
        let _ = std::fs::remove_file(destination.join(INCOMPLETE_MARKER));
        self.announce_state(&state, &id, epoch, "done", None);
        state.log_line(
            "app",
            "info",
            &format!(
                "{}完成：{repo} → {}",
                if draft {
                    if updating {
                        "草稿头更新"
                    } else {
                        "草稿头安装"
                    }
                } else if updating {
                    "模型更新"
                } else {
                    "模型下载"
                },
                destination.display()
            ),
        );
    }

    /// Splash's pack owns its model layout: a repository becomes a prepared
    /// assembly, with the DFlash2 draft attached. The pack's own installer is
    /// the only thing that knows how, so run it and translate its JSON progress
    /// lines rather than writing raw HF files into a folder Splash never reads.
    /// A build whose shards are only complete once a shared companion (an
    /// n-gram table) is placed as its last part cannot go through the Hub
    /// installer, which demands every part to exist upstream: download it into
    /// a folder of its own and let the local profile prepare it at launch.
    #[allow(clippy::too_many_arguments)]
    async fn prepare_splash(
        self: &Arc<Self>,
        state: &Arc<crate::state::AppState>,
        id: &str,
        epoch: u64,
        repo: &str,
        variant: Option<&str>,
        companion: Option<&str>,
        cancel: &CancellationToken,
        source: &str,
    ) -> Result<(), String> {
        if crate::hub::normalized_source(source) != "huggingFace"
            && crate::hub::normalized_source(source) != "hfMirror"
        {
            return Err(
                "Splash 的安装器只支持 Hugging Face / HF-Mirror；ModelScope 请用共享下载".into(),
            );
        }
        let (files, revision) = self.fetch_remote(state, repo, source).await?;
        let plan = plan_download(&files, variant, companion)?;
        if plan.synthesized {
            let (destination, model) = splash_dedicated_destination(&state.paths, repo, variant)?;
            if !crate::models::path_within_models(&state.paths, &destination) {
                return Err("下载目标不在模型目录内".into());
            }
            if !self.retarget(state, id, epoch, &destination, &model) {
                return Err("paused".into());
            }
            return self
                .download_planned(
                    state,
                    id,
                    epoch,
                    repo,
                    variant,
                    companion,
                    &destination,
                    &plan,
                    &revision,
                    cancel,
                    source,
                    // Splash prepared its own assembly before this task; the
                    // file-level update applies to the dedicated folder only.
                    false,
                )
                .await;
        }
        let pack = {
            let packs = state.packs.read();
            packs
                .latest("splash")
                .cloned()
                .ok_or_else(|| "Splash 还没有安装运行时 pack".to_string())?
        };
        let python = pack.root.join("python/bin/python3");
        if !python.exists() {
            return Err("Splash pack 里找不到 python/bin/python3".into());
        }
        let model = match variant {
            Some(variant) if !variant.is_empty() => format!("{repo}:{variant}"),
            _ => repo.to_string(),
        };
        let mut command = tokio::process::Command::new(&python);
        // `--models` and `--model` belong to the top-level parser: argparse
        // hands everything after the subcommand to `prepare`, which only knows
        // `--json-progress`, so the selection options must precede it.
        command
            .arg("-u")
            .arg("install/models.py")
            .arg("--models")
            .arg(state.paths.models_dir("splash"))
            .arg("--model")
            .arg(&model)
            .arg("prepare")
            .arg("--json-progress")
            .current_dir(&pack.root)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .process_group(0);
        let endpoint = match crate::hub::normalized_source(source) {
            "hfMirror" => "https://hf-mirror.com".to_string(),
            _ => state.settings.read().value.hf_base().to_string(),
        };
        command.env("HF_ENDPOINT", endpoint);
        let mut child = command
            .spawn()
            .map_err(|error| format!("启动 Splash 安装器失败：{error}"))?;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let stderr_task = stderr.map(|stream| {
            tauri::async_runtime::spawn(async move {
                use tokio::io::AsyncBufReadExt;
                let mut lines = tokio::io::BufReader::new(stream).lines();
                let mut tail: Vec<String> = Vec::new();
                while let Ok(Some(line)) = lines.next_line().await {
                    tail.push(line);
                    if tail.len() > 12 {
                        tail.remove(0);
                    }
                }
                tail
            })
        });
        let mut total = 0u64;
        let mut received = 0u64;
        if let Some(stdout) = stdout {
            use tokio::io::AsyncBufReadExt;
            let mut lines = tokio::io::BufReader::new(stdout).lines();
            loop {
                let line = tokio::select! {
                    _ = cancel.cancelled() => {
                        crate::engine::runtime::kill_process_group(child.id().unwrap_or(0));
                        let _ = child.wait().await;
                        return Err("paused".into());
                    }
                    line = lines.next_line() => line,
                };
                let Ok(Some(line)) = line else { break };
                if let Ok(value) = serde_json::from_str::<Value>(&line) {
                    match value.get("event").and_then(Value::as_str) {
                        Some("download") => {
                            total = value.get("total").and_then(Value::as_u64).unwrap_or(total);
                            received = value
                                .get("done")
                                .and_then(Value::as_u64)
                                .unwrap_or(received);
                            self.progress(state, id, epoch, received, total, 0, 0);
                        }
                        Some("prepared") => {
                            if let Some(outcome) = value.get("outcome") {
                                if let Some(bytes) = outcome.get("bytes").and_then(Value::as_u64) {
                                    total = bytes;
                                    received = bytes;
                                }
                            }
                        }
                        Some("error") => {
                            let message = value
                                .get("message")
                                .and_then(Value::as_str)
                                .unwrap_or("Splash 安装失败");
                            return Err(message.to_string());
                        }
                        _ => {}
                    }
                } else if line.starts_with("error:") {
                    state.log_line("splash", "error", &line);
                }
            }
        }
        let status = child.wait().await.map_err(|error| error.to_string())?;
        if !status.success() {
            let tail = match stderr_task {
                Some(task) => task.await.unwrap_or_default(),
                None => Vec::new(),
            };
            let detail = tail.last().cloned().unwrap_or_else(|| "查看日志".into());
            return Err(format!("Splash 安装失败：{detail}"));
        }
        self.progress(
            state,
            id,
            epoch,
            received.max(total),
            total.max(received),
            1,
            1,
        );
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn download_all(
        self: &Arc<Self>,
        state: &Arc<crate::state::AppState>,
        id: &str,
        epoch: u64,
        engine: &str,
        repo: &str,
        variant: Option<&str>,
        companion: Option<&str>,
        destination: &Path,
        cancel: &CancellationToken,
        source: &str,
        updating: bool,
    ) -> Result<(), String> {
        let _ = engine;
        let (files, revision) = self.fetch_remote(state, repo, source).await?;
        // An update called without a companion selection keeps the one the
        // installed build was downloaded with: dropping it would make the
        // n-gram table look obsolete and delete a file the model still needs.
        // A different variant is an explicit switch, so its old companion is
        // not carried over.
        let previous = ModelManifest::load(destination);
        let offered = hub::ngram_options(&files);
        let companion = companion
            .filter(|value| !value.trim().is_empty())
            .map(str::to_string)
            .or_else(|| {
                if !previous.complete
                    || !(variant.is_none() || previous.variant.as_deref() == variant)
                {
                    return None;
                }
                let previous = previous.companion.as_deref()?;
                offered
                    .iter()
                    .any(|option| option.id.eq_ignore_ascii_case(previous))
                    .then(|| previous.to_string())
            });
        let plan = plan_download(&files, variant, companion.as_deref())?;
        self.download_planned(
            state,
            id,
            epoch,
            repo,
            variant,
            companion.as_deref(),
            destination,
            &plan,
            &revision,
            cancel,
            source,
            updating,
        )
        .await
    }

    /// The repository's files with the sizes the Hub reports, before any
    /// variant or companion selection.
    async fn fetch_remote(
        &self,
        state: &Arc<crate::state::AppState>,
        repo: &str,
        source: &str,
    ) -> Result<(Vec<HubFile>, String), String> {
        let source = crate::hub::normalized_source(source);
        if source == "modelScope" {
            return crate::hub::model_scope_files(&state.http, repo).await;
        }
        let hf_base = match source {
            "hfMirror" => "https://hf-mirror.com".to_string(),
            _ => state.settings.read().value.hf_base().to_string(),
        };
        let api = format!("{hf_base}/api/models/{repo}?blobs=true");
        let mut request = state.http.get(&api);
        let token = state.settings.read().value.hf_token.clone();
        if !token.is_empty() {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        let response = request
            .timeout(Duration::from_secs(40))
            .send()
            .await
            .map_err(|error| format!("读取仓库信息失败：{error}"))?;
        if !response.status().is_success() {
            return Err(format!(
                "读取仓库信息失败：HTTP {}",
                response.status().as_u16()
            ));
        }
        let info: Value = response
            .json()
            .await
            .map_err(|error| format!("仓库信息解析失败：{error}"))?;
        let mut files = Vec::new();
        if let Some(rows) = info.get("siblings").and_then(Value::as_array) {
            for row in rows {
                let Some(name) = row.get("rfilename").and_then(Value::as_str) else {
                    continue;
                };
                // The listing reports 0 for some LFS entries while `lfs.size`
                // carries the real size; take the larger of the two, exactly
                // as the repository listing does (`hub.rs`).
                let size = row.get("size").and_then(Value::as_u64).unwrap_or(0);
                let lfs_size = row
                    .get("lfs")
                    .and_then(|lfs| lfs.get("size"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let bytes = size.max(lfs_size);
                files.push(HubFile {
                    name: name.to_string(),
                    bytes,
                    lfs: row.get("lfs").is_some(),
                    sha256: row
                        .get("lfs")
                        .and_then(|lfs| lfs.get("sha256").or_else(|| lfs.get("oid")))
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .filter(|value| {
                            value.len() == 64 && value.chars().all(|ch| ch.is_ascii_hexdigit())
                        })
                        .map(|value| value.to_ascii_lowercase()),
                    etag: row
                        .get("blobId")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                });
            }
        }
        Ok((files, "main".to_string()))
    }

    /// Write a planned selection. `plan` already names every remote file and
    /// the local name it takes, which differs when a companion completes a
    /// split build's missing part. Files the previous download already has at
    /// the same size and digest are left untouched; changed files are replaced
    /// atomically, and files the selection no longer includes are removed.
    #[allow(clippy::too_many_arguments)]
    async fn download_planned(
        self: &Arc<Self>,
        state: &Arc<crate::state::AppState>,
        id: &str,
        epoch: u64,
        repo: &str,
        variant: Option<&str>,
        companion: Option<&str>,
        destination: &Path,
        plan: &DownloadPlan,
        revision: &str,
        cancel: &CancellationToken,
        source: &str,
        requested_update: bool,
    ) -> Result<(), String> {
        let source = crate::hub::normalized_source(source);
        let hf_base = match source {
            "hfMirror" => "https://hf-mirror.com".to_string(),
            _ => state.settings.read().value.hf_base().to_string(),
        };
        // A repository file name becomes a path under the destination; never
        // let a malformed listing write outside it.
        for entry in &plan.files {
            if safe_relative(&entry.local).is_none() {
                return Err(format!("仓库返回了不安全的文件路径：{}", entry.local));
            }
        }

        std::fs::create_dir_all(destination).map_err(|error| error.to_string())?;
        let mut manifest = ModelManifest::load(destination);
        let resuming_initial = destination.join(INCOMPLETE_MARKER).is_file();
        let has_local_files = plan.files.iter().any(|entry| {
            safe_relative(&entry.local)
                .map(|relative| destination.join(relative).is_file())
                .unwrap_or(false)
        });
        // The incomplete marker always means "initial download in progress";
        // a user asking to update a paused first download must not turn it
        // into a visible half-model.
        let update =
            !resuming_initial && (requested_update || manifest.complete || has_local_files);
        if update {
            // The folder held a complete model before this run. Keep it visible
            // while files are replaced one by one, and make sure a restart
            // after a failed update cannot mark it incomplete.
            manifest.complete = true;
        } else {
            manifest.complete = false;
            std::fs::write(destination.join(INCOMPLETE_MARKER), b"downloading")
                .map_err(|error| format!("写入下载标记失败：{error}"))?;
        }
        manifest.repo = repo.to_string();
        manifest.variant = variant
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        // `plan_download` auto-selects the recommended n-gram table when a
        // split build needs one but the caller did not name it. Record what
        // was actually selected, not just what was requested.
        manifest.companion = companion.map(str::to_string).or_else(|| {
            plan.files
                .iter()
                .find(|entry| hub::is_ngram_file(&entry.remote))
                .map(|entry| entry.remote.clone())
        });
        manifest.source = Some(source.to_string());
        manifest.updated_at = now_seconds();
        manifest.save(destination)?;
        {
            let mut tasks = self.tasks.lock();
            if let Some(runtime) = tasks.get_mut(id) {
                if runtime.epoch == epoch {
                    runtime.task.updating = update;
                    runtime.task.phase.clear();
                    runtime.task.updated_at = now_seconds();
                }
            }
        }
        self.emit(state, id);

        let previous: HashMap<String, ModelFileRecord> = manifest
            .files
            .iter()
            .map(|record| (record.local.clone(), record.clone()))
            .collect();
        let verify: Vec<u64> = plan
            .files
            .iter()
            .map(|entry| local_verify_bytes(destination, entry, previous.get(&entry.local)))
            .collect();
        let verify_total: u64 = verify.iter().sum();
        let verify_files = verify.iter().filter(|bytes| **bytes > 0).count() as u64;
        if verify_total > 0 {
            {
                // `emit` re-locks the same non-reentrant mutex; the guard must
                // be gone before it fans out to the webview.
                let mut tasks = self.tasks.lock();
                if let Some(runtime) = tasks.get_mut(id) {
                    if runtime.epoch == epoch {
                        runtime.task.phase = "verifying".into();
                        runtime.task.total = verify_total;
                        runtime.task.received = 0;
                        runtime.task.files_total = verify_files;
                        runtime.task.files_done = 0;
                        runtime.task.updated_at = now_seconds();
                    }
                }
            }
            self.emit(state, id);
        }
        let mut decisions: Vec<FileDecision> = Vec::with_capacity(plan.files.len());
        let mut verified_total = 0u64;
        let mut verified_files = 0u64;
        for entry in &plan.files {
            if cancel.is_cancelled() {
                return Err("paused".into());
            }
            let decision = decide_file(destination, entry, previous.get(&entry.local)).await;
            verified_total = verified_total.saturating_add(decision.verified_bytes);
            if decision.verified_bytes > 0 {
                verified_files += 1;
            }
            if verify_total > 0 {
                self.progress(
                    state,
                    id,
                    epoch,
                    verified_total,
                    verify_total,
                    verified_files,
                    verify_files,
                );
            }
            decisions.push(decision);
        }
        // Record an inventory for every selected file before transferring
        // anything, so a run that dies part-way can tell which files belong to
        // this model and resumes without losing skipped files' records. Old
        // records stay until the new selection has been written; dropping them
        // now would lose track of files a failed update still has to remove.
        let mut inventory = previous.clone();
        for decision in &decisions {
            if let Some(record) = &decision.record {
                inventory.insert(record.local.clone(), record.clone());
            }
        }
        let mut inventory: Vec<ModelFileRecord> = inventory.into_values().collect();
        inventory.sort_by(|left, right| left.local.cmp(&right.local));
        manifest.files = inventory;
        manifest.save(destination)?;

        let total: u64 = plan
            .files
            .iter()
            .zip(&decisions)
            .filter(|(_, decision)| decision.fetch)
            .map(|(entry, _)| entry.bytes)
            .sum();
        let files_total = decisions.iter().filter(|decision| decision.fetch).count() as u64;
        {
            let mut tasks = self.tasks.lock();
            if let Some(runtime) = tasks.get_mut(id) {
                if runtime.epoch == epoch {
                    runtime.task.phase.clear();
                    runtime.task.total = total;
                    runtime.task.files_total = files_total;
                    runtime.task.received = 0;
                    runtime.task.files_done = 0;
                    runtime.task.updated_at = now_seconds();
                }
            }
        }
        self.emit(state, id);

        let mut received_total = 0u64;
        let mut files_done = 0u64;
        let mut written: HashMap<String, ModelFileRecord> = HashMap::new();
        for (entry, decision) in plan.files.iter().zip(&decisions) {
            if cancel.is_cancelled() {
                return Err("paused".into());
            }
            let target = destination.join(
                safe_relative(&entry.local)
                    .ok_or_else(|| format!("仓库返回了不安全的文件路径：{}", entry.local))?,
            );
            if !decision.fetch {
                // A stale partial from an earlier attempt must not survive a
                // file that is already correct and confuse the next resume.
                discard_partial(&partial_path(&target));
                continue;
            }
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            let partial = partial_path(&target);
            // Only bytes from the same remote revision may be resumed; a
            // repository that changed while the download was paused would
            // otherwise splice the old prefix onto the new suffix.
            let already = resumable_partial(&partial, entry);
            // Record what this transfer expects, so a later resume can tell
            // whether the bytes on disk still belong to this revision.
            write_partial_record(&partial, entry);
            let url = if source == "modelScope" {
                crate::hub::model_scope_resolve_url(repo, revision, &entry.remote)?
            } else {
                format!(
                    "{hf_base}/{repo}/resolve/{revision}/{}?download=true",
                    entry.remote
                )
            };
            let mut request = state.http.get(url);
            if source == "modelScope" {
                request = request.header("User-Agent", "MINA");
            }
            if already > 0 {
                request = request.header("Range", format!("bytes={already}-"));
            }
            if source != "modelScope" {
                let token = state.settings.read().value.hf_token.clone();
                if !token.is_empty() {
                    request = request.header("Authorization", format!("Bearer {token}"));
                }
            }
            let response = tokio::select! {
                _ = cancel.cancelled() => return Err("paused".into()),
                result = request.send() => result.map_err(|error| format!("下载 {} 失败：{error}", entry.remote))?,
            };
            if !response.status().is_success() {
                // A 416 (the partial is at least as large as the remote file)
                // would fail identically on every retry; another status may
                // have ended after a damaged transfer. Drop the bytes so the
                // next attempt starts clean instead of looping.
                discard_partial(&partial);
                return Err(format!(
                    "下载 {} 失败：HTTP {}",
                    entry.remote,
                    response.status().as_u16()
                ));
            }
            let append = already > 0 && response.status().as_u16() == 206;
            let mut hasher = Sha256::new();
            if append {
                // A Range resume appends to bytes already on disk, so the
                // digest must cover those before the new chunks.
                let mut existing = tokio::fs::File::open(&partial)
                    .await
                    .map_err(|error| format!("读取 {} 失败：{error}", partial.display()))?;
                let mut buffer = vec![0u8; 1024 * 1024];
                loop {
                    if cancel.is_cancelled() {
                        return Err("paused".into());
                    }
                    let read = existing
                        .read(&mut buffer)
                        .await
                        .map_err(|error| format!("读取 {} 失败：{error}", partial.display()))?;
                    if read == 0 {
                        break;
                    }
                    hasher.update(&buffer[..read]);
                }
            }
            let mut file = tokio::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .append(append)
                .truncate(!append)
                .open(&partial)
                .await
                .map_err(|error| error.to_string())?;
            let mut file_received = if append { already } else { 0 };
            let mut stream = response.bytes_stream();
            let mut last_emit = std::time::Instant::now();
            loop {
                let chunk = tokio::select! {
                    _ = cancel.cancelled() => {
                        let _ = file.flush().await;
                        return Err("paused".into());
                    }
                    chunk = stream.next() => chunk,
                };
                let Some(chunk) = chunk else { break };
                let chunk =
                    chunk.map_err(|error| format!("下载 {} 中断：{error}", entry.remote))?;
                file.write_all(&chunk)
                    .await
                    .map_err(|error| error.to_string())?;
                hasher.update(&chunk);
                file_received = file_received.saturating_add(chunk.len() as u64);
                let done = received_total.saturating_add(file_received);
                if last_emit.elapsed() >= Duration::from_millis(200) {
                    last_emit = std::time::Instant::now();
                    self.progress(state, id, epoch, done, total, files_done, files_total);
                }
            }
            file.flush().await.map_err(|error| error.to_string())?;
            drop(file);
            if entry.bytes > 0 && file_received != entry.bytes {
                discard_partial(&partial);
                return Err(format!(
                    "下载 {} 大小不符：期望 {} B，实际 {file_received} B",
                    entry.remote, entry.bytes
                ));
            }
            let digest = hex::encode(hasher.finalize());
            if let Some(expected) = entry.sha256.as_deref() {
                if !digest.eq_ignore_ascii_case(expected) {
                    // A corrupt partial would fail every resume; start the
                    // next attempt from a clean file.
                    discard_partial(&partial);
                    return Err(format!(
                        "下载 {} 校验失败：文件内容与源站 SHA-256 不一致，已重置该文件，请重试",
                        entry.remote
                    ));
                }
            } else if file_received <= GIT_BLOB_VERIFY_LIMIT {
                // An LFS file always carries a SHA-256; without one the source
                // stores the bytes as a plain git blob and reports that blob
                // id as the change token. Rebuild it locally so a damaged
                // transfer is never recorded as the current revision.
                let verified = git_blob_matches(&partial, entry.etag.as_deref()).await;
                if !verified {
                    discard_partial(&partial);
                    return Err(format!(
                        "下载 {} 校验失败：文件内容与源站不一致，已重置该文件，请重试",
                        entry.remote
                    ));
                }
            }
            std::fs::rename(&partial, &target).map_err(|error| error.to_string())?;
            discard_partial_record(&partial);
            let record = ModelFileRecord {
                remote: entry.remote.clone(),
                local: entry.local.clone(),
                bytes: file_received,
                sha256: Some(digest),
                etag: entry.etag.clone(),
            };
            replace_record(&mut manifest, record.clone());
            written.insert(entry.local.clone(), record);
            manifest.updated_at = now_seconds();
            manifest.save(destination)?;
            received_total = received_total.saturating_add(file_received);
            files_done += 1;
            self.progress(
                state,
                id,
                epoch,
                received_total,
                total,
                files_done,
                files_total,
            );
        }

        // Remove only files this downloader wrote and the new selection no
        // longer includes. Files the user placed in the folder are not in the
        // manifest and are never touched.
        let planned: HashSet<&str> = plan
            .files
            .iter()
            .map(|entry| entry.local.as_str())
            .collect();
        let mut leftover: Vec<ModelFileRecord> = Vec::new();
        for record in previous.values() {
            if planned.contains(record.local.as_str()) {
                continue;
            }
            if !remove_model_file(state, destination, record) {
                // Keep a record of a file that could not be removed so the
                // next update retries instead of silently leaking disk space.
                leftover.push(record.clone());
            }
        }

        let mut files: Vec<ModelFileRecord> = plan
            .files
            .iter()
            .zip(&decisions)
            .filter_map(|(entry, decision)| {
                if decision.fetch {
                    written.get(&entry.local).cloned()
                } else {
                    decision.record.clone()
                }
            })
            .collect();
        files.extend(leftover);
        files.sort_by(|left, right| left.local.cmp(&right.local));
        manifest.files = files;
        manifest.complete = true;
        manifest.updated_at = now_seconds();
        manifest.save(destination)?;
        if update && total == 0 {
            state.log_line("app", "info", &format!("模型已是最新：{repo}"));
        }
        Ok(())
    }

    /// Move a Splash task to the model folder its synthesized build owns,
    /// before any file is written. The model id is the folder's, so the model
    /// list, launch and removal all find the download.
    fn retarget(
        &self,
        state: &Arc<crate::state::AppState>,
        id: &str,
        epoch: u64,
        destination: &Path,
        model: &str,
    ) -> bool {
        {
            let mut tasks = self.tasks.lock();
            let Some(runtime) = tasks.get_mut(id) else {
                return false;
            };
            if runtime.epoch != epoch {
                return false;
            }
            runtime.task.destination = destination.display().to_string();
            runtime.task.model = model.to_string();
            runtime.task.dedicated = true;
            runtime.task.updated_at = now_seconds();
        }
        self.persist();
        self.emit(state, id);
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn progress(
        &self,
        state: &Arc<crate::state::AppState>,
        id: &str,
        epoch: u64,
        received: u64,
        total: u64,
        files_done: u64,
        files_total: u64,
    ) {
        {
            let mut tasks = self.tasks.lock();
            if let Some(runtime) = tasks.get_mut(id) {
                if runtime.epoch != epoch {
                    return;
                }
                runtime.task.received = received;
                runtime.task.total = total;
                runtime.task.files_done = files_done;
                runtime.task.files_total = files_total;
                runtime.task.updated_at = now_seconds();
            }
        }
        self.emit(state, id);
    }

    /// Returns whether the transition applied. A cancelled run that is still
    /// unwinding has an older epoch and must not touch the current run.
    fn set_state(&self, id: &str, epoch: u64, state: &str, error: Option<String>) -> bool {
        {
            let mut tasks = self.tasks.lock();
            let Some(runtime) = tasks.get_mut(id) else {
                return false;
            };
            if runtime.epoch != epoch {
                return false;
            }
            runtime.task.state = state.into();
            runtime.task.error = error;
            runtime.task.updated_at = now_seconds();
        }
        self.persist();
        true
    }

    /// Finished/failed are states the window renders, not just bookkeeping:
    /// persisting them without an event leaves the download card frozen at its
    /// last progress percentage (usually exactly 100%) until the next refresh.
    fn announce_state(
        &self,
        state: &Arc<crate::state::AppState>,
        id: &str,
        epoch: u64,
        name: &str,
        error: Option<String>,
    ) {
        if self.set_state(id, epoch, name, error) {
            self.emit(state, id);
        }
    }

    fn emit(&self, state: &Arc<crate::state::AppState>, id: &str) {
        // The guard must be released before emitting: `state.emit` fans out to
        // the webview and must never run under the task lock.
        let task = {
            let tasks = self.tasks.lock();
            tasks.get(id).map(|runtime| runtime.task.clone())
        };
        if let Some(task) = task {
            state.emit("download://progress", task);
        }
    }

    pub fn emit_task(&self, state: &Arc<crate::state::AppState>, id: &str) {
        self.emit(state, id);
    }

    pub fn emit_all(&self, state: &Arc<crate::state::AppState>) {
        // Snapshot first, then emit. `for id in self.tasks.lock().keys()...`
        // would keep the guard alive for the whole loop; the first `emit` then
        // re-locks the same (non-reentrant) mutex and deadlocks the thread,
        // which freezes every `snapshot` call on the main thread with it.
        let tasks: Vec<DownloadTask> = {
            let tasks = self.tasks.lock();
            tasks.values().map(|runtime| runtime.task.clone()).collect()
        };
        for task in tasks {
            state.emit("download://progress", task);
        }
    }

    fn persist(&self) {
        // Hold the write lock across the snapshot too: a snapshot taken before
        // another writer's must not land after it, or the file would roll
        // back to older task states.
        let _write = self.persist_lock.lock();
        let tasks: Vec<DownloadTask> = self
            .tasks
            .lock()
            .values()
            .map(|runtime| runtime.task.clone())
            .collect();
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string_pretty(&tasks) {
            // A crash between truncate and write used to leave an empty file
            // and lose every download record; write a sibling and swap it in.
            let temporary = self.path.with_extension("tmp");
            if std::fs::write(&temporary, text).is_ok() {
                let _ = std::fs::rename(&temporary, &self.path);
            }
        }
    }
}

/// A repository path turned into a path relative to the model folder. Absolute
/// paths and `..` components are rejected so a hostile listing cannot write or
/// delete outside the download destination.
fn safe_relative(value: &str) -> Option<PathBuf> {
    let path = Path::new(value);
    if path.is_absolute() {
        return None;
    }
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => result.push(part),
            Component::CurDir => {}
            _ => return None,
        }
    }
    (!result.as_os_str().is_empty()).then_some(result)
}

/// The temporary name a file is written under before it replaces the target.
fn partial_path(target: &Path) -> PathBuf {
    target.with_extension(format!(
        "{}incomplete",
        target
            .extension()
            .map(|value| format!("{}.", value.to_string_lossy()))
            .unwrap_or_default()
    ))
}

/// What a partial file is expected to become. Written beside the partial when
/// its transfer starts, so a later resume can tell whether the bytes on disk
/// still belong to the revision the repository now publishes.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PartialRecord {
    remote: String,
    bytes: u64,
    sha256: Option<String>,
    etag: Option<String>,
}

impl PartialRecord {
    fn of(entry: &PlannedFile) -> Self {
        Self {
            remote: entry.remote.clone(),
            bytes: entry.bytes,
            sha256: entry.sha256.clone(),
            etag: entry.etag.clone(),
        }
    }

    fn matches(&self, entry: &PlannedFile) -> bool {
        self.remote == entry.remote
            && self.bytes == entry.bytes
            && self.sha256 == entry.sha256
            && self.etag == entry.etag
    }
}

fn partial_record_path(partial: &Path) -> PathBuf {
    partial.with_extension("incomplete.json")
}

fn read_partial_record(partial: &Path) -> Option<PartialRecord> {
    let text = std::fs::read_to_string(partial_record_path(partial)).ok()?;
    serde_json::from_str(&text).ok()
}

fn write_partial_record(partial: &Path, entry: &PlannedFile) {
    if let Ok(text) = serde_json::to_string(&PartialRecord::of(entry)) {
        let _ = std::fs::write(partial_record_path(partial), text);
    }
}

fn discard_partial_record(partial: &Path) {
    let _ = std::fs::remove_file(partial_record_path(partial));
}

fn discard_partial(partial: &Path) {
    let _ = std::fs::remove_file(partial);
    discard_partial_record(partial);
}

/// Bytes of `partial` that may be resumed, or 0 after discarding a partial
/// that does not belong to the current remote revision.
fn resumable_partial(partial: &Path, entry: &PlannedFile) -> u64 {
    let Ok(metadata) = std::fs::metadata(partial) else {
        // A record left behind by a crash after the file was promoted is of
        // no use to anyone.
        discard_partial_record(partial);
        return 0;
    };
    let bytes = metadata.len();
    if bytes == 0 || (entry.bytes > 0 && bytes >= entry.bytes) {
        // An empty partial carries nothing, and one that is at least the
        // remote size leaves nothing to fetch.
        discard_partial(partial);
        return 0;
    }
    if read_partial_record(partial).is_some_and(|record| !record.matches(entry)) {
        discard_partial(partial);
        return 0;
    }
    bytes
}

/// Whether a source change token is a git blob id, the only form that can be
/// rebuilt locally.
fn is_git_blob_id(value: &str) -> bool {
    value.len() == 40 && value.chars().all(|ch| ch.is_ascii_hexdigit())
}

/// Whether `partial` matches the git blob id the source reports as the file's
/// change token. Returns true when there is no comparable token.
async fn git_blob_matches(partial: &Path, etag: Option<&str>) -> bool {
    let expected = match etag {
        Some(value) if is_git_blob_id(value) => value,
        _ => return true,
    };
    let path = partial.to_path_buf();
    let digest =
        tauri::async_runtime::spawn_blocking(move || crate::hashing::git_blob_sha1_file(&path))
            .await
            .ok()
            .and_then(Result::ok);
    let Some(digest) = digest else {
        return false;
    };
    digest.eq_ignore_ascii_case(expected)
}

fn replace_record(manifest: &mut ModelManifest, record: ModelFileRecord) {
    if let Some(slot) = manifest
        .files
        .iter_mut()
        .find(|existing| existing.local == record.local)
    {
        *slot = record;
    } else {
        manifest.files.push(record);
    }
}

fn unverified_record(entry: &PlannedFile) -> ModelFileRecord {
    ModelFileRecord {
        remote: entry.remote.clone(),
        local: entry.local.clone(),
        bytes: entry.bytes,
        sha256: None,
        etag: None,
    }
}

/// Compare one selected remote file with the previous download. The source's
/// SHA-256 wins when both sides have one; otherwise the opaque change token
/// (a git blob id, for example); otherwise only the size is comparable, so the
/// file is kept and recorded without a hash it was never verified against.
async fn decide_file(
    root: &Path,
    entry: &PlannedFile,
    previous: Option<&ModelFileRecord>,
) -> FileDecision {
    let fetch = FileDecision {
        fetch: true,
        record: None,
        verified_bytes: 0,
    };
    let Some(relative) = safe_relative(&entry.local) else {
        return fetch;
    };
    let target = root.join(relative);
    let Ok(metadata) = std::fs::metadata(&target) else {
        return fetch;
    };
    if entry.bytes > 0 && metadata.len() != entry.bytes {
        return fetch;
    }
    if let Some(remote_hash) = entry.sha256.as_deref() {
        if let Some(local_hash) = previous.and_then(|record| record.sha256.as_deref()) {
            let unchanged = local_hash.eq_ignore_ascii_case(remote_hash);
            return FileDecision {
                fetch: !unchanged,
                record: if unchanged { previous.cloned() } else { None },
                verified_bytes: 0,
            };
        }
        // No verified local hash yet: read the file once. This is the first
        // update of a download that predates the manifest (or a file the old
        // size-only rule skipped). The digest goes into the manifest, so every
        // later update compares metadata without touching the weights.
        let path = target.clone();
        let hash = tauri::async_runtime::spawn_blocking(move || crate::hashing::sha256_file(&path))
            .await
            .ok()
            .and_then(Result::ok);
        let verified_bytes = entry.bytes;
        if let Some(hash) = hash.filter(|hash| hash.eq_ignore_ascii_case(remote_hash)) {
            return FileDecision {
                fetch: false,
                record: Some(ModelFileRecord {
                    remote: entry.remote.clone(),
                    local: entry.local.clone(),
                    bytes: entry.bytes,
                    sha256: Some(hash),
                    etag: entry.etag.clone(),
                }),
                verified_bytes,
            };
        }
        return FileDecision {
            fetch: true,
            record: None,
            verified_bytes,
        };
    }
    if let Some(remote_token) = entry.etag.as_deref() {
        if let Some(local_token) = previous.and_then(|record| record.etag.as_deref()) {
            let unchanged = local_token == remote_token;
            return FileDecision {
                fetch: !unchanged,
                record: if unchanged { previous.cloned() } else { None },
                verified_bytes: 0,
            };
        }
        // The source publishes no content hash here, only a git blob id.
        // Rebuild the git object digest locally and compare. Non-LFS files
        // are usually small; anything above the cap keeps the size fallback.
        if entry.bytes <= GIT_BLOB_VERIFY_LIMIT {
            let path = target.clone();
            let hash = tauri::async_runtime::spawn_blocking(move || {
                crate::hashing::git_blob_sha1_file(&path)
            })
            .await
            .ok()
            .and_then(Result::ok);
            let verified_bytes = entry.bytes;
            if hash.filter(|hash| hash == remote_token).is_some() {
                return FileDecision {
                    fetch: false,
                    record: Some(ModelFileRecord {
                        remote: entry.remote.clone(),
                        local: entry.local.clone(),
                        bytes: entry.bytes,
                        sha256: None,
                        etag: Some(remote_token.to_string()),
                    }),
                    verified_bytes,
                };
            }
            return FileDecision {
                fetch: true,
                record: None,
                verified_bytes,
            };
        }
    }
    // Only the size can be compared. Keep the file, but do not claim a hash
    // the local bytes were never checked against.
    FileDecision {
        fetch: false,
        record: Some(unverified_record(entry)),
        verified_bytes: 0,
    }
}

/// Bytes the pre-pass will read to verify this file before deciding, so the
/// task can show progress on the first update of a pre-manifest download.
fn local_verify_bytes(root: &Path, entry: &PlannedFile, previous: Option<&ModelFileRecord>) -> u64 {
    if entry.bytes == 0 {
        return 0;
    }
    let Some(relative) = safe_relative(&entry.local) else {
        return 0;
    };
    let Ok(metadata) = std::fs::metadata(root.join(relative)) else {
        return 0;
    };
    if entry.bytes > 0 && metadata.len() != entry.bytes {
        return 0;
    }
    if entry.sha256.is_some() {
        return if previous
            .and_then(|record| record.sha256.as_deref())
            .is_some()
        {
            0
        } else {
            entry.bytes
        };
    }
    if entry.etag.is_some()
        && entry.bytes <= GIT_BLOB_VERIFY_LIMIT
        && previous.and_then(|record| record.etag.as_deref()).is_none()
    {
        return entry.bytes;
    }
    0
}

/// Delete a file an older download wrote and the current selection dropped.
/// Only manifest entries are considered, so user-added files stay untouched.
/// Returns whether the file is gone (or was never a safe path), so the caller
/// can keep a record for a removal that must be retried.
fn remove_model_file(
    state: &Arc<crate::state::AppState>,
    root: &Path,
    record: &ModelFileRecord,
) -> bool {
    let Some(relative) = safe_relative(&record.local) else {
        return true;
    };
    let target = root.join(relative);
    discard_partial(&partial_path(&target));
    match std::fs::remove_file(&target) {
        Ok(()) => {
            prune_empty_parents(root, target.parent());
            true
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
        Err(error) => {
            state.log_line(
                "app",
                "warn",
                &format!("清理旧模型文件失败：{}：{error}", target.display()),
            );
            false
        }
    }
}

/// Drop directories left empty after removed shards, never the model root.
fn prune_empty_parents(root: &Path, parent: Option<&Path>) {
    let mut current = parent.map(Path::to_path_buf);
    while let Some(path) = current {
        if path == root || !path.starts_with(root) {
            break;
        }
        if std::fs::remove_dir(&path).is_err() {
            break;
        }
        current = path.parent().map(Path::to_path_buf);
    }
}

fn should_skip(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".md")
        || lower.ends_with(".gitattributes")
        || lower.starts_with('.')
        || lower.contains("readme")
        || lower.ends_with(".png")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".gif")
}

fn variant_matches(name: &str, variant: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    let variant = variant.to_ascii_uppercase();
    if upper.contains(&variant) {
        return true;
    }
    // A vision projector is part of every variant of a GGUF repository.
    upper.contains("MMPROJ") || upper.contains("PROJECTOR")
}

#[derive(Debug, Clone)]
struct PlannedFile {
    /// The repository path fetched from the Hub.
    remote: String,
    /// Where it lands under the download destination. A companion that fills
    /// a split build's missing part takes that part's name instead of its own.
    local: String,
    bytes: u64,
    /// Content hash and change token inherited from the repository listing.
    sha256: Option<String>,
    etag: Option<String>,
}

#[derive(Debug, Clone)]
struct DownloadPlan {
    files: Vec<PlannedFile>,
    /// The build names a part the repository does not publish, and the plan
    /// completes it with a shared companion. Splash cannot install such a
    /// build from the Hub and prepares the downloaded folder instead.
    synthesized: bool,
}

fn task_variant_key(variant: Option<&str>, companion: Option<&str>) -> String {
    let mut key = variant
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| format!(":{value}"))
        .unwrap_or_default();
    if let Some(companion) = companion.map(str::trim).filter(|value| !value.is_empty()) {
        key.push_str(&format!(":ngram={companion}"));
    }
    key
}

/// Where a standalone DFlash2 draft head lives: a repository folder under
/// Splash's model root, exactly where `models::installed_drafts` scans.
fn draft_destination(paths: &Paths, repo: &str) -> Result<PathBuf, String> {
    let base = paths::repository_base(repo.trim());
    if !paths::is_safe_repository(base) {
        return Err("仓库名必须是 owner/name".into());
    }
    Ok(crate::engine::store::model_path(
        paths,
        "splash",
        crate::engine::descriptor::ModelLayout::Nested,
        base,
    ))
}

/// A build that needs a synthesized part owns a model folder of its own under
/// Splash's model root: the pack installer cannot lay it out, and the local
/// profile prepares whatever GGUF target the folder holds. Returns the folder
/// and the model id the model list should show.
fn splash_dedicated_destination(
    paths: &Paths,
    repo: &str,
    variant: Option<&str>,
) -> Result<(PathBuf, String), String> {
    let base = paths::repository_base(repo);
    if !paths::is_safe_repository(base) {
        return Err("仓库名必须是 owner/name".into());
    }
    let (owner, name) = base
        .split_once('/')
        .ok_or_else(|| "仓库名必须是 owner/name".to_string())?;
    let slug = variant
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(folder_slug)
        .unwrap_or_default();
    let folder = if slug.is_empty() || slug == name {
        name.to_string()
    } else {
        format!("{name}--{slug}")
    };
    let id = format!("{owner}/{folder}");
    Ok((paths.models_dir("splash").join(owner).join(folder), id))
}

fn folder_slug(value: &str) -> String {
    let mut slug = String::new();
    for character in value.chars() {
        if character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-') {
            slug.push(character);
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches(['-', '.']).to_string();
    if slug.is_empty() {
        "variant".into()
    } else {
        slug
    }
}

/// The files one download fetches: the selected build with all its shards and
/// projectors, and the shared companion (n-gram table) that completes a part
/// the repository publishes once. Files of other builds never come along.
fn plan_download(
    files: &[HubFile],
    variant: Option<&str>,
    companion: Option<&str>,
) -> Result<DownloadPlan, String> {
    let targets = hub::gguf_targets(files);
    if targets.is_empty() {
        // MLX checkpoints and other layouts keep the previous rule: every
        // weight file, narrowed by the variant substring when one is given.
        let mut planned = Vec::new();
        for file in files {
            if should_skip(&file.name) {
                continue;
            }
            if let Some(variant) = variant {
                if !variant_matches(&file.name, variant) {
                    continue;
                }
            }
            planned.push(PlannedFile {
                remote: file.name.clone(),
                local: file.name.clone(),
                bytes: file.bytes,
                sha256: file.sha256.clone(),
                etag: file.etag.clone(),
            });
        }
        if planned.is_empty() {
            return Err("仓库里没有可下载的权重文件".into());
        }
        return Ok(DownloadPlan {
            files: planned,
            synthesized: false,
        });
    }
    let target = select_target(&targets, variant)?;
    let mut planned: Vec<PlannedFile> = Vec::new();
    for name in &target.files {
        let file = files
            .iter()
            .find(|file| &file.name == name)
            .ok_or_else(|| format!("仓库文件清单里找不到 {name}"))?;
        planned.push(PlannedFile {
            remote: file.name.clone(),
            local: file.name.clone(),
            bytes: file.bytes,
            sha256: file.sha256.clone(),
            etag: file.etag.clone(),
        });
    }
    for file in files.iter().filter(|file| hub::is_projector(&file.name)) {
        if planned.iter().any(|entry| entry.remote == file.name) {
            continue;
        }
        planned.push(PlannedFile {
            remote: file.name.clone(),
            local: file.name.clone(),
            bytes: file.bytes,
            sha256: file.sha256.clone(),
            etag: file.etag.clone(),
        });
    }
    let missing = target.missing_parts();
    let options = hub::ngram_options(files);
    let chosen = select_companion(&options, companion, missing > 0)?;
    if missing > 0 {
        if missing > 1 {
            return Err(format!(
                "「{}」还缺 {missing} 个分片，仓库没有提供完整的文件",
                target.name
            ));
        }
        let Some(option) = chosen else {
            return Err(format!(
                "「{}」只有 {}/{} 个分片，需要附带 n-gram 表补齐最后一部分",
                target.name,
                target.files.len(),
                target.expected_parts
            ));
        };
        let part = first_missing_part(target)
            .ok_or_else(|| format!("找不到「{}」缺少的分片编号", target.name))?;
        planned.push(PlannedFile {
            remote: option.id.clone(),
            local: missing_part_name(target, part),
            bytes: option.bytes,
            sha256: option.sha256.clone(),
            etag: option.etag.clone(),
        });
        return Ok(DownloadPlan {
            files: planned,
            synthesized: true,
        });
    }
    if let Some(option) = chosen {
        planned.push(PlannedFile {
            remote: option.id.clone(),
            local: option.id.clone(),
            bytes: option.bytes,
            sha256: option.sha256.clone(),
            etag: option.etag.clone(),
        });
    }
    Ok(DownloadPlan {
        files: planned,
        synthesized: false,
    })
}

fn select_target<'a>(
    targets: &'a [hub::GgufTarget],
    variant: Option<&str>,
) -> Result<&'a hub::GgufTarget, String> {
    let names = || {
        targets
            .iter()
            .map(|target| target.name.as_str())
            .collect::<Vec<_>>()
            .join("、")
    };
    let Some(variant) = variant.map(str::trim).filter(|value| !value.is_empty()) else {
        if targets.len() == 1 {
            return Ok(&targets[0]);
        }
        return Err(format!("仓库有多个量化，请选择其中一个：{}", names()));
    };
    let lower = variant.to_ascii_lowercase();
    // The variant tag, a full target name, or the name's last path segment.
    if let Some(target) = targets.iter().find(|target| {
        let name = target.name.to_ascii_lowercase();
        name == lower || name.rsplit('/').next().unwrap_or(&name) == lower
    }) {
        return Ok(target);
    }
    // A selection saved before shards were grouped names the part file itself.
    if let Some(target) = targets.iter().find(|target| {
        target.files.iter().any(|name| {
            let base = name.rsplit('/').next().unwrap_or(name).to_ascii_lowercase();
            base == lower || base.strip_suffix(".gguf") == Some(lower.as_str())
        })
    }) {
        return Ok(target);
    }
    let suffix = format!("-{lower}");
    let mut matches: Vec<&hub::GgufTarget> = targets
        .iter()
        .filter(|target| target.name.to_ascii_lowercase().ends_with(&suffix))
        .collect();
    if matches.is_empty() {
        matches = targets
            .iter()
            .filter(|target| target.name.to_ascii_lowercase().contains(&lower))
            .collect();
    }
    match matches.as_slice() {
        [target] => Ok(target),
        [] => Err(format!("找不到量化「{variant}」；可选：{}", names())),
        _ => Err(format!(
            "量化「{variant}」匹配到多个构建，请写完整名：{}",
            names()
        )),
    }
}

fn select_companion<'a>(
    options: &'a [hub::HubCompanionOption],
    requested: Option<&str>,
    required: bool,
) -> Result<Option<&'a hub::HubCompanionOption>, String> {
    if let Some(requested) = requested.map(str::trim).filter(|value| !value.is_empty()) {
        let lower = requested.to_ascii_lowercase();
        if let Some(option) = options.iter().find(|option| {
            option.id.to_ascii_lowercase() == lower || option.label.to_ascii_lowercase() == lower
        }) {
            return Ok(Some(option));
        }
        return Err(format!("仓库里没有附带文件「{requested}」"));
    }
    Ok(if required { options.first() } else { None })
}

fn first_missing_part(target: &hub::GgufTarget) -> Option<u32> {
    let seen: std::collections::HashSet<u32> = target
        .files
        .iter()
        .filter_map(|name| hub::split_part(name).map(|part| part.number))
        .collect();
    (1..=target.expected_parts).find(|number| !seen.contains(number))
}

fn missing_part_name(target: &hub::GgufTarget, part: u32) -> String {
    let first = target.files.first().map(String::as_str).unwrap_or("");
    let prefix = first
        .rsplit_once('/')
        .map(|(folder, _)| format!("{folder}/"))
        .unwrap_or_default();
    let model = hub::split_part(first)
        .and_then(|split| first[..split.start].rsplit('/').next())
        .unwrap_or(&target.name);
    format!(
        "{prefix}{model}-{part:05}-of-{:05}.gguf",
        target.expected_parts
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variants_keep_projectors() {
        assert!(variant_matches("model-UD-Q4_K_M.gguf", "UD-Q4_K_M"));
        assert!(variant_matches("mmproj-model-f16.gguf", "UD-Q4_K_M"));
        assert!(!variant_matches("model-Q2_K.gguf", "UD-Q4_K_M"));
    }

    const BF16_NGRAM: &str = "ngram/Qwen4-35B-A3B-ngram-BF16.gguf";
    const Q8_NGRAM: &str = "ngram/Qwen4-35B-A3B-ngram-Q8_0.gguf";

    fn remote(name: &str, bytes: u64) -> HubFile {
        HubFile {
            name: name.into(),
            bytes,
            lfs: true,
            sha256: None,
            etag: None,
        }
    }

    fn split_release() -> Vec<HubFile> {
        vec![
            remote("Qwen4-35B-A3B-GSQ-RCO-IQ2_S-00001-of-00002.gguf", 13),
            remote("Qwen4-35B-A3B-GSQ-RCO-Q2_K_XL-00001-of-00002.gguf", 14),
            remote("Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf", 15),
            remote("Qwen4-35B-A3B-GSQ-RCO-IQ3_S-00001-of-00002.gguf", 16),
            remote(BF16_NGRAM, 40),
            remote(Q8_NGRAM, 21),
            remote("mmproj-Qwen4-BF16.gguf", 1),
            remote("README.md", 1),
        ]
    }

    #[test]
    fn ngram_completes_the_missing_split_part() {
        let plan = plan_download(&split_release(), Some("IQ3_XXS"), Some(Q8_NGRAM)).unwrap();
        assert!(plan.synthesized);
        let local: Vec<&str> = plan.files.iter().map(|file| file.local.as_str()).collect();
        assert_eq!(
            local,
            [
                "Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf",
                "mmproj-Qwen4-BF16.gguf",
                "Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00002-of-00002.gguf",
            ]
        );
        assert_eq!(plan.files[2].remote, Q8_NGRAM);
        assert!(!plan.files.iter().any(|file| file.remote == BF16_NGRAM));
        assert!(!plan.files.iter().any(|file| file.remote.contains("IQ2_S")));
    }

    #[test]
    fn missing_companion_defaults_to_the_recommended_table() {
        let plan = plan_download(&split_release(), Some("IQ3_XXS"), None).unwrap();
        assert_eq!(plan.files.last().unwrap().remote, BF16_NGRAM);
        assert!(plan.synthesized);
    }

    #[test]
    fn legacy_part_selection_still_finds_the_build() {
        let plan = plan_download(
            &split_release(),
            Some("Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf"),
            None,
        )
        .unwrap();
        assert_eq!(
            plan.files[0].remote,
            "Qwen4-35B-A3B-GSQ-RCO-IQ3_XXS-00001-of-00002.gguf"
        );
    }

    #[test]
    fn incomplete_build_without_a_table_is_an_error() {
        let files: Vec<HubFile> = split_release()
            .into_iter()
            .filter(|file| !file.name.starts_with("ngram/"))
            .collect();
        let error = plan_download(&files, Some("IQ3_XXS"), None).unwrap_err();
        assert!(error.contains("n-gram"), "{error}");
    }

    #[test]
    fn draft_plan_downloads_weights_and_config_but_not_docs() {
        let files = vec![
            remote("config.json", 2),
            remote("model.safetensors", 100),
            remote("README.md", 10),
            remote("assets/dflash2-figure.png", 20),
        ];
        let plan = plan_download(&files, None, None).unwrap();
        let local: Vec<&str> = plan.files.iter().map(|file| file.local.as_str()).collect();
        assert_eq!(local, ["config.json", "model.safetensors"]);
    }

    #[test]
    fn standalone_draft_lands_in_its_own_splash_repository() {
        let root = std::env::temp_dir().join(format!("flashcat-draft-{}", uuid::Uuid::new_v4()));
        let paths = Paths {
            home: root.clone(),
            support: root.join("support"),
            logs: root.join("logs"),
        };
        let path = draft_destination(&paths, "incoai/Qwen4-35B-A3B-DFlash2").unwrap();
        assert!(path.ends_with("models/splash/incoai/Qwen4-35B-A3B-DFlash2"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn splash_synthetic_build_gets_its_own_folder() {
        let root = std::env::temp_dir().join(format!("flashcat-splash-{}", uuid::Uuid::new_v4()));
        let paths = Paths {
            home: root.clone(),
            support: root.join("support"),
            logs: root.join("logs"),
        };
        let (path, model) = splash_dedicated_destination(
            &paths,
            "ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF",
            Some("IQ3_XXS"),
        )
        .unwrap();
        assert_eq!(model, "ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF--IQ3_XXS");
        assert!(path.ends_with("ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF--IQ3_XXS"));
    }

    fn temp_model_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("flashcat-update-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn planned(local: &str, bytes: &[u8], sha256: Option<&str>, etag: Option<&str>) -> PlannedFile {
        PlannedFile {
            remote: local.into(),
            local: local.into(),
            bytes: bytes.len() as u64,
            sha256: sha256.map(str::to_string),
            etag: etag.map(str::to_string),
        }
    }

    fn record_for(
        entry: &PlannedFile,
        sha256: Option<&str>,
        etag: Option<&str>,
    ) -> ModelFileRecord {
        ModelFileRecord {
            remote: entry.remote.clone(),
            local: entry.local.clone(),
            bytes: entry.bytes,
            sha256: sha256.map(str::to_string),
            etag: etag.map(str::to_string),
        }
    }

    #[test]
    fn update_skips_a_file_whose_hash_matches() {
        let dir = temp_model_dir();
        let bytes = b"weights";
        std::fs::write(dir.join("model.gguf"), bytes).unwrap();
        let hash = crate::hashing::sha256_file(&dir.join("model.gguf")).unwrap();
        let entry = planned("model.gguf", bytes, Some(&hash), None);
        let previous = record_for(&entry, Some(&hash), None);
        let decision = tauri::async_runtime::block_on(decide_file(&dir, &entry, Some(&previous)));
        assert!(!decision.fetch);
        assert_eq!(
            decision.record.unwrap().sha256.as_deref(),
            Some(hash.as_str())
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn update_fetches_a_file_whose_hash_changed() {
        let dir = temp_model_dir();
        let bytes = b"weights";
        std::fs::write(dir.join("model.gguf"), bytes).unwrap();
        let old = crate::hashing::sha256_file(&dir.join("model.gguf")).unwrap();
        let new = "a".repeat(64);
        let entry = planned("model.gguf", bytes, Some(&new), None);
        let previous = record_for(&entry, Some(&old), None);
        let decision = tauri::async_runtime::block_on(decide_file(&dir, &entry, Some(&previous)));
        assert!(decision.fetch);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn first_update_hashes_small_local_files_against_the_source() {
        let dir = temp_model_dir();
        let bytes = b"config";
        std::fs::write(dir.join("config.json"), bytes).unwrap();
        // No manifest from the old download, so the local hash is computed.
        let remote = crate::hashing::sha256_file(&dir.join("config.json")).unwrap();
        let entry = planned("config.json", bytes, Some(&remote), None);
        let decision = tauri::async_runtime::block_on(decide_file(&dir, &entry, None));
        assert!(!decision.fetch);
        assert_eq!(
            decision.record.unwrap().sha256.as_deref(),
            Some(remote.as_str())
        );

        let stale = "b".repeat(64);
        let entry = planned("config.json", bytes, Some(&stale), None);
        let decision = tauri::async_runtime::block_on(decide_file(&dir, &entry, None));
        assert!(decision.fetch);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn first_update_verifies_non_lfs_files_against_the_git_blob_id() {
        let dir = temp_model_dir();
        let bytes = b"tokenizer";
        std::fs::write(dir.join("tokenizer.json"), bytes).unwrap();
        let blob = crate::hashing::git_blob_sha1_file(&dir.join("tokenizer.json")).unwrap();
        let entry = planned("tokenizer.json", bytes, None, Some(&blob));
        let decision = tauri::async_runtime::block_on(decide_file(&dir, &entry, None));
        assert!(!decision.fetch);
        assert_eq!(
            decision.record.unwrap().etag.as_deref(),
            Some(blob.as_str())
        );
        assert_eq!(decision.verified_bytes, bytes.len() as u64);

        let entry = planned("tokenizer.json", bytes, None, Some("different-blob"));
        let decision = tauri::async_runtime::block_on(decide_file(&dir, &entry, None));
        assert!(decision.fetch);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn update_compares_git_blob_tokens_for_non_lfs_files() {
        let dir = temp_model_dir();
        let bytes = b"tokenizer";
        std::fs::write(dir.join("tokenizer.json"), bytes).unwrap();
        let entry = planned("tokenizer.json", bytes, None, Some("new-blob"));
        let previous = record_for(&entry, None, Some("old-blob"));
        let decision = tauri::async_runtime::block_on(decide_file(&dir, &entry, Some(&previous)));
        assert!(decision.fetch);

        let previous = record_for(&entry, None, Some("new-blob"));
        let decision = tauri::async_runtime::block_on(decide_file(&dir, &entry, Some(&previous)));
        assert!(!decision.fetch);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn size_only_matches_are_inventoried_without_claiming_a_hash() {
        let dir = temp_model_dir();
        let bytes = b"legacy";
        std::fs::write(dir.join("model.gguf"), bytes).unwrap();
        let entry = planned("model.gguf", bytes, None, None);
        let decision = tauri::async_runtime::block_on(decide_file(&dir, &entry, None));
        assert!(!decision.fetch);
        let record = decision.record.unwrap();
        assert!(record.sha256.is_none());
        assert!(record.etag.is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn repository_paths_cannot_escape_the_model_folder() {
        assert!(safe_relative("weights/model.gguf").is_some());
        assert!(safe_relative("./model.gguf").is_some());
        assert!(safe_relative("../outside.gguf").is_none());
        assert!(safe_relative("a/../../outside.gguf").is_none());
        assert!(safe_relative("/etc/passwd").is_none());
    }

    #[test]
    fn manifest_round_trips_the_selection_and_completion() {
        let dir = temp_model_dir();
        let manifest = ModelManifest {
            repo: "owner/repo".into(),
            variant: Some("Q4_K_M".into()),
            companion: Some("ngram/table.gguf".into()),
            source: Some("huggingFace".into()),
            complete: true,
            files: vec![ModelFileRecord {
                remote: "model.gguf".into(),
                local: "model.gguf".into(),
                bytes: 7,
                sha256: Some("c".repeat(64)),
                etag: None,
            }],
            updated_at: 42.0,
        };
        manifest.save(&dir).unwrap();
        let loaded = ModelManifest::load(&dir);
        assert!(loaded.complete);
        assert_eq!(loaded.variant.as_deref(), Some("Q4_K_M"));
        assert_eq!(loaded.companion.as_deref(), Some("ngram/table.gguf"));
        assert_eq!(loaded.files.len(), 1);
        assert_eq!(loaded.files[0].bytes, 7);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn install_scan_reports_the_shared_copy_and_its_selection() {
        let root = std::env::temp_dir().join(format!("flashcat-install-{}", uuid::Uuid::new_v4()));
        let paths = Paths {
            home: root.clone(),
            support: root.join("support"),
            logs: root.join("logs"),
        };
        let shared = crate::sharing::shared_path(&paths, "owner/repo");
        std::fs::create_dir_all(&shared).unwrap();
        std::fs::write(shared.join("model.gguf"), b"weights").unwrap();
        let manifest = ModelManifest {
            repo: "owner/repo".into(),
            variant: Some("Q4_K_M".into()),
            companion: None,
            source: Some("huggingFace".into()),
            complete: true,
            files: Vec::new(),
            updated_at: 1.0,
        };
        manifest.save(&shared).unwrap();

        let installs = installs_for(&paths, "owner/repo");
        assert_eq!(installs.len(), 1, "{installs:?}");
        assert!(installs[0].shared);
        assert_eq!(installs[0].variant.as_deref(), Some("Q4_K_M"));
        assert!(installs[0].files.contains(&"model.gguf".to_string()));

        // A download still in progress is not an installed copy.
        std::fs::write(shared.join(INCOMPLETE_MARKER), b"downloading").unwrap();
        assert!(installs_for(&paths, "owner/repo").is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn install_scan_finds_a_standalone_draft() {
        let root =
            std::env::temp_dir().join(format!("flashcat-draft-scan-{}", uuid::Uuid::new_v4()));
        let paths = Paths {
            home: root.clone(),
            support: root.join("support"),
            logs: root.join("logs"),
        };
        let destination = paths
            .models_dir("splash")
            .join("incoai/Qwen4-35B-A3B-DFlash2");
        std::fs::create_dir_all(&destination).unwrap();
        std::fs::write(destination.join("config.json"), b"{}").unwrap();
        std::fs::write(destination.join("model.safetensors"), b"draft").unwrap();
        std::fs::write(destination.join(DRAFT_MARKER), b"dflash2").unwrap();
        ModelManifest {
            repo: "incoai/Qwen4-35B-A3B-DFlash2".into(),
            complete: true,
            ..Default::default()
        }
        .save(&destination)
        .unwrap();

        let installs = installs_for(&paths, "incoai/Qwen4-35B-A3B-DFlash2");
        assert!(
            installs
                .iter()
                .any(|row| { row.engine.as_deref() == Some("splash") && row.complete }),
            "{installs:?}"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn draft_resume_never_falls_back_to_the_splash_pack_installer() {
        let task = DownloadTask {
            engine: "splash".into(),
            draft: true,
            shared: Some(vec!["splash".into()]),
            ..Default::default()
        };
        assert_eq!(resume_target(&task), ResumeTarget::Draft);
        let shared = DownloadTask {
            engine: "omlx".into(),
            shared: Some(vec!["omlx".into(), "mtplx".into()]),
            ..Default::default()
        };
        assert_eq!(
            resume_target(&shared),
            ResumeTarget::Shared(vec!["omlx".into(), "mtplx".into()])
        );
        let engine = DownloadTask {
            engine: "omlx".into(),
            ..Default::default()
        };
        assert_eq!(resume_target(&engine), ResumeTarget::Engine("omlx".into()));
        let legacy = DownloadTask {
            engine: "splash".into(),
            repo: "incoai/Qwen4-35B-A3B-DFlash2".into(),
            ..Default::default()
        };
        assert_eq!(resume_target(&legacy), ResumeTarget::Draft);
        let legacy_shared = DownloadTask {
            engine: "splash".into(),
            repo: "incoai/Qwen4-35B-A3B-DFlash2".into(),
            shared: Some(vec!["splash".into(), "omlx".into()]),
            ..Default::default()
        };
        assert_eq!(
            resume_target(&legacy_shared),
            ResumeTarget::Shared(vec!["splash".into(), "omlx".into()])
        );
    }

    #[test]
    fn a_partial_from_another_revision_is_discarded() {
        let dir = std::env::temp_dir().join(format!("flashcat-partial-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let partial = dir.join("weights.gguf.incomplete");
        let mut entry = PlannedFile {
            remote: "weights.gguf".into(),
            local: "weights.gguf".into(),
            bytes: 100,
            sha256: None,
            etag: Some("0123456789abcdef0123456789abcdef01234567".into()),
        };
        std::fs::write(&partial, b"old").unwrap();
        // A partial without a record is adopted with the current revision.
        assert_eq!(resumable_partial(&partial, &entry), 3);
        write_partial_record(&partial, &entry);
        entry.etag = Some("fedcba9876543210fedcba9876543210fedcba98".into());
        assert_eq!(resumable_partial(&partial, &entry), 0);
        assert!(!partial.exists());
        assert!(!partial_record_path(&partial).exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn stale_run_cannot_overwrite_resumed_task_state() {
        let dir = std::env::temp_dir().join(format!("flashcat-download-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let task = DownloadTask {
            id: "task".into(),
            state: "paused".into(),
            ..Default::default()
        };
        let manager = DownloadManager {
            tasks: Mutex::new(HashMap::from([(
                "task".to_string(),
                TaskRuntime {
                    task,
                    cancel: CancellationToken::new(),
                    epoch: 7,
                },
            )])),
            path: dir.join("tasks.json"),
            persist_lock: Mutex::new(()),
            next_epoch: AtomicU64::new(8),
        };
        // The cancelled run still unwinding has epoch 6; it must not turn the
        // resumed task (epoch 7) back into paused/done, and must not announce.
        assert!(!manager.set_state("task", 6, "failed", Some("stale".into())));
        assert_eq!(manager.list()[0].state, "paused");
        assert!(manager.set_state("task", 7, "done", None));
        assert_eq!(manager.list()[0].state, "done");
        let _ = std::fs::remove_dir_all(dir);
    }
}
