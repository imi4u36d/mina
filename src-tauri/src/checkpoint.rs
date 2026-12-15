//! Per-turn workspace snapshots backed by an isolated shadow Git repository.
//!
//! The user's own `.git` directory and index are never touched. Snapshots live
//! under the app data directory and are addressed by `refs/mina/<id>`.

use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager};

const CHECKPOINT_VERSION: u32 = 1;
const MAX_CHECKPOINTS: usize = 50;
const MAX_DIFF_BYTES: usize = 200 * 1024;

static CHECKPOINT_LOCK: Mutex<()> = Mutex::new(());
static CHECKPOINT_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Checkpoint {
    pub id: String,
    pub label: String,
    pub reason: String,
    #[serde(default)]
    pub tab_id: String,
    pub created_at: u64,
    pub file_count: usize,
    pub short_sha: String,
    pub ref_name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreReport {
    pub id: String,
    pub restored: usize,
    pub deleted: usize,
    pub paths: Vec<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CheckpointIndex {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    items: Vec<Checkpoint>,
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn now_seconds() -> u64 {
    now_millis() / 1000
}

fn project_key(root: &Path) -> String {
    // FNV-1a keeps the path stable without pulling in a hashing dependency.
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in root.to_string_lossy().as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    let base = root
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("workspace")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(24)
        .collect::<String>();
    format!("{hash:016x}-{base}")
}

fn app_data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("无法定位应用数据目录: {e}"))?;
    fs::create_dir_all(&dir).map_err(|e| format!("无法创建应用数据目录: {e}"))?;
    Ok(dir)
}

fn resolve_root(raw: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(raw.trim());
    if raw.trim().is_empty() {
        return Err("工作目录不能为空".to_string());
    }
    if !path.exists() {
        return Err(format!("工作目录不存在: {}", path.display()));
    }
    if !path.is_dir() {
        return Err(format!("工作目录不是目录: {}", path.display()));
    }
    fs::canonicalize(&path).map_err(|e| format!("无法解析工作目录: {e}"))
}

fn shadow_paths(app: &AppHandle, root: &Path) -> Result<(PathBuf, PathBuf), String> {
    let base = app_data_dir(app)?
        .join("checkpoints")
        .join(project_key(root));
    let git_dir = base.join("repo.git");
    let index = base.join("index.json");
    fs::create_dir_all(&base).map_err(|e| format!("无法创建检查点目录: {e}"))?;
    Ok((git_dir, index))
}

fn git(git_dir: &Path, work_tree: &Path, args: &[&str]) -> Result<Output, String> {
    let output = Command::new("git")
        .arg("-c")
        .arg("user.name=mina")
        .arg("-c")
        .arg("user.email=mina@localhost")
        .arg("--git-dir")
        .arg(git_dir)
        .arg("--work-tree")
        .arg(work_tree)
        .args(args)
        .current_dir(work_tree)
        .output()
        .map_err(|e| format!("无法运行 git（请确认已安装 Git）: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("git {} 失败", args.join(" "))
        } else {
            stderr
        });
    }
    Ok(output)
}

fn git_text(git_dir: &Path, work_tree: &Path, args: &[&str]) -> Result<String, String> {
    let output = git(git_dir, work_tree, args)?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Directories excluded from checkpoints via the shadow repo's `info/exclude`.
/// Keep this list in sync with `nested_repo_paths` so scanning does not descend
/// into dependency or build trees when looking for embedded repositories.
const SKIPPED_DIRS: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    "build",
    ".next",
    ".turbo",
    ".cache",
    "coverage",
];

/// Relative paths of Git repositories nested inside `work_tree`. A workspace
/// that is a parent folder of several projects would otherwise make
/// `git add -A` index gitlinks (and fail on repos without commits), so those
/// subtrees are excluded from the parent snapshot.
fn nested_repo_paths(work_tree: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![work_tree.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let file_type = match entry.file_type() {
                Ok(kind) => kind,
                Err(_) => continue,
            };
            if !file_type.is_dir() {
                continue;
            }
            let name = entry.file_name();
            if name == ".git" || SKIPPED_DIRS.iter().any(|skip| *skip == name) {
                continue;
            }
            let path = entry.path();
            if path.join(".git").exists() {
                if let Ok(rel) = path.strip_prefix(work_tree) {
                    out.push(rel.to_string_lossy().replace('\\', "/"));
                }
                continue;
            }
            stack.push(path);
        }
    }
    out.sort();
    out
}

fn add_all(git_dir: &Path, work_tree: &Path) -> Result<(), String> {
    let nested = nested_repo_paths(work_tree);
    let excludes: Vec<String> = nested
        .iter()
        .map(|rel| format!(":(exclude,literal){rel}"))
        .collect();
    let mut args = vec!["add", "-A", "--"];
    args.extend(excludes.iter().map(String::as_str));
    git(git_dir, work_tree, &args)?;
    Ok(())
}

fn ensure_repo(git_dir: &Path, work_tree: &Path) -> Result<(), String> {
    if !git_dir.join("HEAD").is_file() {
        fs::create_dir_all(git_dir).map_err(|e| format!("无法创建影子仓库: {e}"))?;
        git(git_dir, work_tree, &["init", "--quiet"])?;
        let info = git_dir.join("info");
        fs::create_dir_all(&info).map_err(|e| format!("无法创建 git info: {e}"))?;
        let excludes = [
            "node_modules/",
            "target/",
            "dist/",
            "build/",
            ".next/",
            ".turbo/",
            ".cache/",
            "coverage/",
            "*.log",
            ".DS_Store",
            ".env",
            ".env.*",
            ".ssh/",
            ".aws/",
            ".gnupg/",
            "id_rsa",
            "id_ed25519",
            "*.pem",
            "*.p12",
            "*.pfx",
        ]
        .join("\n");
        fs::write(info.join("exclude"), format!("{excludes}\n"))
            .map_err(|e| format!("无法写入 git exclude: {e}"))?;
    }
    Ok(())
}

fn read_index(path: &Path) -> CheckpointIndex {
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<CheckpointIndex>(&raw).ok())
        .map(|mut index| {
            index.version = CHECKPOINT_VERSION;
            index
        })
        .unwrap_or_default()
}

fn write_index(path: &Path, index: &CheckpointIndex) -> Result<(), String> {
    let json =
        serde_json::to_vec_pretty(index).map_err(|e| format!("无法序列化检查点索引: {e}"))?;
    let parent = path.parent().ok_or_else(|| "索引路径无效".to_string())?;
    fs::create_dir_all(parent).map_err(|e| format!("无法创建检查点目录: {e}"))?;
    let tmp = parent.join(format!(".index.tmp-{}", std::process::id()));
    {
        let mut file = fs::File::create(&tmp).map_err(|e| format!("无法写入索引: {e}"))?;
        file.write_all(&json)
            .map_err(|e| format!("无法写入索引: {e}"))?;
        file.sync_all().ok();
    }
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("无法替换索引: {e}")
    })
}

fn create_locked(
    git_dir: &Path,
    work_tree: &Path,
    index_path: &Path,
    tab_id: &str,
    reason: &str,
    label: &str,
) -> Result<Checkpoint, String> {
    ensure_repo(git_dir, work_tree)?;
    add_all(git_dir, work_tree)?;
    let tree = git_text(git_dir, work_tree, &["write-tree"])?;
    if tree.is_empty() {
        return Err("无法创建快照树".to_string());
    }
    let message = format!(
        "mina checkpoint\nreason={reason}\ntab={tab_id}\ncreated={}",
        now_seconds()
    );
    let sha = git_text(
        git_dir,
        work_tree,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit-tree",
            &tree,
            "-m",
            &message,
        ],
    )?;
    let id = format!(
        "ck_{}_{:04}",
        now_millis(),
        CHECKPOINT_SEQ.fetch_add(1, Ordering::Relaxed)
    );
    let ref_name = format!("refs/mina/{id}");
    git(git_dir, work_tree, &["update-ref", &ref_name, &sha])?;
    let file_count = git_text(git_dir, work_tree, &["ls-tree", "-r", "--name-only", &sha])?
        .lines()
        .filter(|line| !line.trim().is_empty())
        .count();
    let short_sha = sha.chars().take(8).collect::<String>();
    let checkpoint = Checkpoint {
        id: id.clone(),
        label: label.to_string(),
        reason: reason.to_string(),
        tab_id: tab_id.to_string(),
        created_at: now_seconds(),
        file_count,
        short_sha,
        ref_name,
    };

    let mut index = read_index(index_path);
    index.items.insert(0, checkpoint.clone());
    if index.items.len() > MAX_CHECKPOINTS {
        for stale in index.items.drain(MAX_CHECKPOINTS..) {
            let _ = git(git_dir, work_tree, &["update-ref", "-d", &stale.ref_name]);
        }
    }
    write_index(index_path, &index)?;
    Ok(checkpoint)
}

#[tauri::command]
pub async fn checkpoint_create(
    app: AppHandle,
    root: String,
    tab_id: Option<String>,
    reason: Option<String>,
    label: Option<String>,
) -> Result<Checkpoint, String> {
    let root = resolve_root(&root)?;
    let (git_dir, index_path) = shadow_paths(&app, &root)?;
    let tab_id = tab_id.unwrap_or_default();
    let reason = reason.unwrap_or_else(|| "before_prompt".to_string());
    let label = label.unwrap_or_else(|| "本轮开始".to_string());
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = CHECKPOINT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        create_locked(&git_dir, &root, &index_path, &tab_id, &reason, &label)
    })
    .await
    .map_err(|e| format!("检查点任务失败: {e}"))?
}

#[tauri::command]
pub async fn checkpoint_list(app: AppHandle, root: String) -> Result<Vec<Checkpoint>, String> {
    let root = resolve_root(&root)?;
    let (_, index_path) = shadow_paths(&app, &root)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = CHECKPOINT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        Ok(read_index(&index_path).items)
    })
    .await
    .map_err(|e| format!("读取检查点失败: {e}"))?
}

fn paths_in_diff(
    git_dir: &Path,
    work_tree: &Path,
    sha: &str,
    current_tree: &str,
) -> Result<Vec<(char, String)>, String> {
    let raw = git_text(
        git_dir,
        work_tree,
        &["diff", "--name-status", sha, current_tree],
    )?;
    let mut out = Vec::new();
    for line in raw.lines() {
        let mut parts = line.split('\t');
        let status = parts.next().unwrap_or("").chars().next().unwrap_or('M');
        let first = parts.next().unwrap_or("").trim().to_string();
        if first.is_empty() {
            continue;
        }
        if status == 'R' || status == 'C' {
            if let Some(second) = parts.next() {
                out.push((status, second.trim().to_string()));
            }
        } else {
            out.push((status, first));
        }
    }
    Ok(out)
}

fn safe_join(root: &Path, rel: &str) -> Option<PathBuf> {
    let rel_path = Path::new(rel);
    if rel_path.is_absolute() || rel.split('/').any(|part| part == "..") {
        return None;
    }
    let candidate = root.join(rel_path);
    let parent = candidate.parent()?;
    let parent = fs::canonicalize(parent).ok()?;
    if !parent.starts_with(root) {
        return None;
    }
    Some(candidate)
}

fn restore_locked(
    git_dir: &Path,
    root: &Path,
    index_path: &Path,
    id: &str,
) -> Result<RestoreReport, String> {
    let index = read_index(index_path);
    let target = index
        .items
        .iter()
        .find(|item| item.id == id)
        .cloned()
        .ok_or_else(|| format!("检查点不存在: {id}"))?;
    ensure_repo(git_dir, root)?;
    // Snapshot the current state first, so restoring is itself undoable.
    let _ = create_locked(
        git_dir,
        root,
        index_path,
        &target.tab_id,
        "before_restore",
        "恢复前",
    );
    let sha = git_text(git_dir, root, &["rev-parse", &target.ref_name])?;
    add_all(git_dir, root)?;
    let current_tree = git_text(git_dir, root, &["write-tree"])?;
    let diff = paths_in_diff(git_dir, root, &sha, &current_tree)?;
    let added: Vec<String> = diff
        .iter()
        .filter(|(status, _)| *status == 'A')
        .map(|(_, path)| path.clone())
        .collect();
    let restored_paths: Vec<String> = diff
        .iter()
        .filter(|(status, _)| *status != 'A')
        .map(|(_, path)| path.clone())
        .collect();
    let mut deleted = 0usize;
    let mut restored = 0usize;
    if !restored_paths.is_empty() {
        git(git_dir, root, &["checkout", &sha, "--", "."])?;
        restored = restored_paths.len();
    }
    for rel in &added {
        if let Some(path) = safe_join(root, rel) {
            if path.is_file() {
                if fs::remove_file(&path).is_ok() {
                    deleted += 1;
                }
            } else if path.is_dir() && fs::remove_dir_all(&path).is_ok() {
                deleted += 1;
            }
        }
    }
    Ok(RestoreReport {
        id: target.id,
        restored,
        deleted,
        paths: diff.into_iter().map(|(_, path)| path).collect(),
    })
}

#[tauri::command]
pub async fn checkpoint_restore(
    app: AppHandle,
    root: String,
    id: String,
) -> Result<RestoreReport, String> {
    let root = resolve_root(&root)?;
    let (git_dir, index_path) = shadow_paths(&app, &root)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = CHECKPOINT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        restore_locked(&git_dir, &root, &index_path, &id)
    })
    .await
    .map_err(|e| format!("恢复检查点失败: {e}"))?
}

#[tauri::command]
pub async fn checkpoint_diff(app: AppHandle, root: String, id: String) -> Result<String, String> {
    let root = resolve_root(&root)?;
    let (git_dir, index_path) = shadow_paths(&app, &root)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = CHECKPOINT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let index = read_index(&index_path);
        let target = index
            .items
            .iter()
            .find(|item| item.id == id)
            .ok_or_else(|| format!("检查点不存在: {id}"))?;
        ensure_repo(&git_dir, &root)?;
        add_all(&git_dir, &root)?;
        let current_tree = git_text(&git_dir, &root, &["write-tree"])?;
        let sha = git_text(&git_dir, &root, &["rev-parse", &target.ref_name])?;
        let raw = git_text(
            &git_dir,
            &root,
            &["diff", "--no-color", "--unified=3", &sha, &current_tree],
        )?;
        if raw.len() > MAX_DIFF_BYTES {
            let mut end = MAX_DIFF_BYTES;
            while end > 0 && !raw.is_char_boundary(end) {
                end -= 1;
            }
            Ok(format!("{}\n…（已截断）", &raw[..end]))
        } else {
            Ok(raw)
        }
    })
    .await
    .map_err(|e| format!("读取检查点差异失败: {e}"))?
}

fn patch_path_is_safe(path: &str) -> bool {
    let path = path.trim();
    if path.is_empty() || path == "/dev/null" {
        return true;
    }
    let path = path
        .strip_prefix("a/")
        .or_else(|| path.strip_prefix("b/"))
        .unwrap_or(path);
    !Path::new(path).is_absolute()
        && !path.split('/').any(|part| part == "..")
        && !path.contains('\\')
}

fn validate_patch(patch: &str) -> Result<usize, String> {
    if patch.len() > 2 * 1024 * 1024 {
        return Err("补丁过大".to_string());
    }
    let mut hunks = 0;
    for line in patch.lines() {
        if line.starts_with("@@ ") {
            hunks += 1;
            continue;
        }
        let path = if let Some(rest) = line.strip_prefix("diff --git ") {
            let mut parts = rest.split_whitespace();
            let a = parts.next().unwrap_or("");
            let b = parts.next().unwrap_or("");
            if !patch_path_is_safe(a) || !patch_path_is_safe(b) {
                return Err("补丁包含不安全路径".to_string());
            }
            continue;
        } else if let Some(rest) = line.strip_prefix("--- ") {
            rest.split('\t').next().unwrap_or("")
        } else if let Some(rest) = line.strip_prefix("+++ ") {
            rest.split('\t').next().unwrap_or("")
        } else if let Some(rest) = line.strip_prefix("rename from ") {
            rest
        } else if let Some(rest) = line.strip_prefix("rename to ") {
            rest
        } else {
            continue;
        };
        if !patch_path_is_safe(path) {
            return Err("补丁包含不安全路径".to_string());
        }
    }
    if hunks == 0 {
        return Err("补丁没有可应用的变更".to_string());
    }
    Ok(hunks)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RevertReport {
    pub hunks: usize,
}

#[tauri::command]
pub async fn checkpoint_revert_patch(root: String, patch: String) -> Result<RevertReport, String> {
    let root = resolve_root(&root)?;
    tauri::async_runtime::spawn_blocking(move || {
        let hunks = validate_patch(&patch)?;
        let _guard = CHECKPOINT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let file = std::env::temp_dir().join(format!(
            "mina-revert-{}-{}.patch",
            std::process::id(),
            now_millis()
        ));
        fs::write(&file, patch.as_bytes()).map_err(|e| format!("无法写入临时补丁: {e}"))?;
        let output = Command::new("git")
            .args(["apply", "--reverse", "--whitespace=nowarn"])
            .arg(&file)
            .current_dir(&root)
            .output();
        let _ = fs::remove_file(&file);
        let output = output.map_err(|e| format!("无法运行 git apply: {e}"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(if stderr.is_empty() {
                "回退补丁失败".to_string()
            } else {
                stderr
            });
        }
        Ok(RevertReport { hunks })
    })
    .await
    .map_err(|e| format!("回退变更任务失败: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_key_is_stable_and_bounded() {
        let key = project_key(Path::new("/Users/me/a project"));
        assert_eq!(key, project_key(Path::new("/Users/me/a project")));
        assert!(key.len() <= 48);
    }

    #[test]
    fn safe_join_rejects_escape() {
        let root = std::env::temp_dir();
        assert!(safe_join(&root, "../etc/passwd").is_none());
        assert!(safe_join(&root, "/etc/passwd").is_none());
    }

    #[test]
    fn snapshot_skips_nested_git_repositories() {
        let base = std::env::temp_dir().join(format!(
            "mina-checkpoint-nested-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("work");
        let git_dir = base.join("repo.git");
        let index = base.join("index.json");
        fs::create_dir_all(root.join("nested")).unwrap();
        let root = fs::canonicalize(&root).unwrap();
        fs::write(root.join("top.txt"), "top\n").unwrap();
        // An embedded repo with no commits used to abort `git add -A`.
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(root.join("nested"))
            .status()
            .unwrap();
        fs::write(root.join("nested/file.txt"), "nested\n").unwrap();

        let checkpoint = create_locked(&git_dir, &root, &index, "tab", "test", "快照").unwrap();
        assert_eq!(checkpoint.file_count, 1);
        let sha = git_text(&git_dir, &root, &["rev-parse", &checkpoint.ref_name]).unwrap();
        let listed = git_text(&git_dir, &root, &["ls-tree", "-r", "--name-only", &sha]).unwrap();
        assert_eq!(listed, "top.txt");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn snapshot_and_restore_roundtrip() {
        let base =
            std::env::temp_dir().join(format!("mina-checkpoint-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("work");
        let git_dir = base.join("repo.git");
        let index = base.join("index.json");
        fs::create_dir_all(&root).unwrap();
        let root = fs::canonicalize(&root).unwrap();
        fs::write(root.join("a.txt"), "one\n").unwrap();

        let checkpoint = create_locked(&git_dir, &root, &index, "tab", "test", "快照").unwrap();
        fs::write(root.join("a.txt"), "two\n").unwrap();
        fs::write(root.join("b.txt"), "new\n").unwrap();

        let report = restore_locked(&git_dir, &root, &index, &checkpoint.id).unwrap();
        assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "one\n");
        assert!(!root.join("b.txt").exists());
        assert!(report.deleted >= 1);

        let _ = fs::remove_dir_all(&base);
    }
}

#[cfg(test)]
mod patch_tests {
    use super::*;

    #[test]
    fn validates_safe_unified_diff() {
        let patch =
            "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-old\n+new\n";
        assert_eq!(validate_patch(patch).unwrap(), 1);
    }

    #[test]
    fn rejects_absolute_and_parent_paths() {
        let absolute =
            "diff --git a/a b/a\n--- /etc/passwd\n+++ /etc/passwd\n@@ -1 +1 @@\n-a\n+b\n";
        assert!(validate_patch(absolute).is_err());
        let parent = "diff --git a/a b/a\n--- a/../secret\n+++ b/../secret\n@@ -1 +1 @@\n-a\n+b\n";
        assert!(validate_patch(parent).is_err());
    }
}

#[cfg(test)]
mod revert_tests {
    use super::*;

    fn git_ok(root: &Path, args: &[&str]) {
        let status = Command::new("git")
            .args(args)
            .current_dir(root)
            .status()
            .unwrap();
        assert!(status.success(), "git {:?}", args);
    }

    #[tokio::test]
    async fn applies_reverse_patch_to_worktree() {
        let root = std::env::temp_dir().join(format!("mina-revert-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        git_ok(&root, &["init", "-q"]);
        git_ok(&root, &["config", "user.name", "mina"]);
        git_ok(&root, &["config", "user.email", "mina@localhost"]);
        fs::write(root.join("a.txt"), "old\n").unwrap();
        git_ok(&root, &["add", "a.txt"]);
        git_ok(&root, &["commit", "-q", "-m", "init"]);

        fs::write(root.join("a.txt"), "new\n").unwrap();
        let diff = Command::new("git")
            .args(["diff", "--no-color"])
            .current_dir(&root)
            .output()
            .unwrap();
        let patch = String::from_utf8_lossy(&diff.stdout).into_owned();
        let report = checkpoint_revert_patch(root.to_string_lossy().into_owned(), patch)
            .await
            .unwrap();
        assert_eq!(report.hunks, 1);
        assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "old\n");
        let _ = fs::remove_dir_all(&root);
    }
}
