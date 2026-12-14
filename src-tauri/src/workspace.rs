//! Workspace directory listing, git inspection, file preview, and external opener.

use serde::Serialize;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

const MAX_DIR_ENTRIES: usize = 500;
const MAX_GIT_FILES: usize = 200;
const MAX_UNTRACKED_LINE_COUNT_BYTES: u64 = 256 * 1024;
const MAX_PREVIEW_BYTES: usize = 128 * 1024;
const MAX_DIFF_BYTES: usize = 200 * 1024;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceDirListing {
    pub path: String,
    pub name: String,
    pub parent: Option<String>,
    pub entries: Vec<WorkspaceEntry>,
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
}

fn expand_tilde(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~"
        && let Some(home) = home_dir()
    {
        return home;
    }
    if let Some(rest) = trimmed.strip_prefix("~/")
        && let Some(home) = home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(trimmed)
}

fn resolve_default_dir() -> Result<PathBuf, String> {
    let fallback = std::env::current_dir()
        .ok()
        .filter(|dir| dir != &PathBuf::from("/") && dir.is_dir())
        .or_else(|| home_dir().filter(|dir| dir.is_dir()));
    fallback.ok_or_else(|| "无法定位默认工作目录".to_string())
}

#[tauri::command]
pub fn workspace_default_dir() -> Result<String, String> {
    let dir = resolve_default_dir()?;
    let resolved = fs::canonicalize(&dir).unwrap_or(dir);
    Ok(resolved.to_string_lossy().into_owned())
}

fn list_dir_inner(raw_path: &str, show_hidden: bool) -> Result<WorkspaceDirListing, String> {
    let expanded = if raw_path.trim().is_empty() {
        resolve_default_dir()?
    } else {
        expand_tilde(raw_path)
    };

    if !expanded.exists() {
        return Err(format!("目录不存在: {}", expanded.display()));
    }
    if !expanded.is_dir() {
        return Err(format!("路径不是目录: {}", expanded.display()));
    }

    let canonical = fs::canonicalize(&expanded).unwrap_or(expanded);
    let display_name = canonical
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| canonical.to_string_lossy().into_owned());

    let parent = canonical
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.to_string_lossy().into_owned());

    let read_dir = fs::read_dir(&canonical)
        .map_err(|e| format!("无法读取目录 {}: {e}", canonical.display()))?;

    let mut entries: Vec<WorkspaceEntry> = Vec::new();
    for entry in read_dir.flatten() {
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        if name == ".DS_Store" {
            continue;
        }
        if !show_hidden && (name.starts_with('.') || name == ".git") {
            continue;
        }

        let entry_path = entry.path();
        let file_type = match entry.file_type() {
            Ok(ft) => ft,
            Err(_) => continue,
        };
        let is_symlink = file_type.is_symlink();
        let meta = fs::metadata(&entry_path).ok();
        let is_dir = meta
            .as_ref()
            .map(|m| m.is_dir())
            .unwrap_or_else(|| file_type.is_dir());
        let size = if is_dir {
            0
        } else {
            meta.as_ref().map(|m| m.len()).unwrap_or(0)
        };

        entries.push(WorkspaceEntry {
            name: name.to_string(),
            path: entry_path.to_string_lossy().into_owned(),
            is_dir,
            is_symlink,
            size,
        });
    }

    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });

    if entries.len() > MAX_DIR_ENTRIES {
        entries.truncate(MAX_DIR_ENTRIES);
    }

    Ok(WorkspaceDirListing {
        path: canonical.to_string_lossy().into_owned(),
        name: display_name,
        parent,
        entries,
    })
}

#[tauri::command]
pub fn workspace_list_dir(
    path: String,
    show_hidden: Option<bool>,
) -> Result<WorkspaceDirListing, String> {
    list_dir_inner(&path, show_hidden.unwrap_or(false))
}

fn normalize_picked_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed == "/" {
        return Some("/".to_string());
    }
    Some(trimmed.trim_end_matches('/').to_string())
}

fn pick_folder_blocking(initial_dir: Option<String>) -> Result<Option<String>, String> {
    let valid_initial: Option<PathBuf> = initial_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(expand_tilde)
        .filter(|p| p.is_dir());

    #[cfg(target_os = "macos")]
    {
        let script = r#"on run argv
  if (count of argv) > 0 and item 1 of argv is not "" then
    set startPath to POSIX file (item 1 of argv)
    return POSIX path of (choose folder with prompt "选择工作目录" default location startPath)
  else
    return POSIX path of (choose folder with prompt "选择工作目录")
  end if
end run"#;
        let arg = valid_initial
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let output = Command::new("osascript")
            .arg("-e")
            .arg(script)
            .arg("--")
            .arg(arg)
            .output()
            .map_err(|e| format!("无法打开文件夹选择器: {e}"))?;

        if output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            return Ok(normalize_picked_path(&stdout));
        }

        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.contains("-128") || stderr.to_lowercase().contains("user canceled") {
            return Ok(None);
        }
        Err(format!("文件夹选择器返回错误: {}", stderr.trim()))
    }

    #[cfg(target_os = "windows")]
    {
        let initial = valid_initial
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let ps = r#"Add-Type -AssemblyName System.Windows.Forms
$d = New-Object System.Windows.Forms.FolderBrowserDialog
$d.Description = '选择工作目录'
if ($env:MINA_PICK_INIT -and (Test-Path $env:MINA_PICK_INIT)) { $d.SelectedPath = $env:MINA_PICK_INIT }
if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { Write-Output $d.SelectedPath }"#;
        let output = Command::new("powershell")
            .env("MINA_PICK_INIT", initial)
            .args(["-NoProfile", "-STA", "-Command", ps])
            .output()
            .map_err(|e| format!("无法打开文件夹选择器: {e}"))?;
        if output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            return Ok(normalize_picked_path(&stdout));
        }
        return Ok(None);
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let mut zenity = Command::new("zenity");
        zenity.args(["--file-selection", "--directory", "--title=选择工作目录"]);
        if let Some(dir) = &valid_initial {
            let mut arg = dir.to_string_lossy().into_owned();
            if !arg.ends_with('/') {
                arg.push('/');
            }
            zenity.arg(format!("--filename={arg}"));
        }
        if let Ok(output) = zenity.output() {
            if output.status.success() {
                return Ok(normalize_picked_path(&String::from_utf8_lossy(
                    &output.stdout,
                )));
            }
            return Ok(None);
        }

        let mut kdialog = Command::new("kdialog");
        kdialog.arg("--getexistingdirectory");
        if let Some(dir) = &valid_initial {
            kdialog.arg(dir);
        }
        if let Ok(output) = kdialog.output() {
            if output.status.success() {
                return Ok(normalize_picked_path(&String::from_utf8_lossy(
                    &output.stdout,
                )));
            }
            return Ok(None);
        }

        Err("未找到系统文件夹选择器（zenity / kdialog）".to_string())
    }
}

#[tauri::command]
pub async fn workspace_pick_folder(initial_dir: Option<String>) -> Result<Option<String>, String> {
    tokio::task::spawn_blocking(move || pick_folder_blocking(initial_dir))
        .await
        .map_err(|e| format!("文件夹选择任务失败: {e}"))?
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitFileChange {
    pub path: String,
    pub status: String,
    pub staged: bool,
    pub additions: usize,
    pub deletions: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitSummary {
    pub is_repo: bool,
    pub root: Option<String>,
    pub branch: Option<String>,
    pub total_additions: usize,
    pub total_deletions: usize,
    pub files: Vec<GitFileChange>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFilePreview {
    pub path: String,
    pub name: String,
    pub content: String,
    pub line_count: usize,
    pub truncated: bool,
    pub binary: bool,
    pub size: u64,
}

fn resolve_dir_arg(raw_path: &str) -> Result<PathBuf, String> {
    let expanded = if raw_path.trim().is_empty() {
        resolve_default_dir()?
    } else {
        expand_tilde(raw_path)
    };
    if !expanded.exists() {
        return Err(format!("目录不存在: {}", expanded.display()));
    }
    if !expanded.is_dir() {
        return Err(format!("路径不是目录: {}", expanded.display()));
    }
    Ok(fs::canonicalize(&expanded).unwrap_or(expanded))
}

fn git_cmd(root: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(root)
        .arg("-c")
        .arg("core.quotepath=false");
    cmd
}

fn git_repo_root(dir: &Path) -> Option<PathBuf> {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if raw.is_empty() {
        return None;
    }
    let root = PathBuf::from(raw);
    Some(fs::canonicalize(&root).unwrap_or(root))
}

fn git_branch_name(root: &Path) -> Option<String> {
    if let Ok(output) = git_cmd(root)
        .args(["symbolic-ref", "--short", "HEAD"])
        .output()
        && output.status.success()
    {
        let name = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !name.is_empty() {
            return Some(name);
        }
    }
    if let Ok(output) = git_cmd(root)
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .output()
        && output.status.success()
    {
        let name = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !name.is_empty() {
            return Some(name);
        }
    }
    None
}

fn git_has_head(root: &Path) -> bool {
    git_cmd(root)
        .args(["rev-parse", "--verify", "HEAD"])
        .output()
        .is_ok_and(|o| o.status.success())
}

fn collect_numstat(root: &Path, cached: bool, map: &mut HashMap<String, (usize, usize)>) {
    let mut cmd = git_cmd(root);
    cmd.arg("diff");
    if cached {
        cmd.arg("--cached");
    }
    cmd.args(["--numstat"]);
    let Ok(output) = cmd.output() else {
        return;
    };
    if !output.status.success() {
        return;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        let mut parts = line.splitn(3, '\t');
        let Some(add_str) = parts.next() else {
            continue;
        };
        let Some(del_str) = parts.next() else {
            continue;
        };
        let Some(raw_path) = parts.next() else {
            continue;
        };
        let path = if let Some((_, new_part)) = raw_path.split_once(" => ") {
            new_part.trim_end_matches('}').trim().to_string()
        } else {
            raw_path.trim().to_string()
        };
        let adds = add_str.parse::<usize>().unwrap_or(0);
        let dels = del_str.parse::<usize>().unwrap_or(0);
        let entry = map.entry(path).or_insert((0, 0));
        entry.0 += adds;
        entry.1 += dels;
    }
}

fn count_untracked_lines(full_path: &Path) -> usize {
    let Ok(meta) = fs::metadata(full_path) else {
        return 0;
    };
    if !meta.is_file() || meta.len() > MAX_UNTRACKED_LINE_COUNT_BYTES {
        return 0;
    }
    let Ok(bytes) = fs::read(full_path) else {
        return 0;
    };
    if bytes.contains(&0) {
        return 0;
    }
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return 0;
    };
    if text.is_empty() {
        0
    } else {
        text.lines().count()
    }
}

fn parse_status_code(index_ch: char, worktree_ch: char) -> (&'static str, bool) {
    if index_ch == '?' && worktree_ch == '?' {
        return ("?", false);
    }
    if index_ch == 'R' || worktree_ch == 'R' {
        return ("R", index_ch == 'R');
    }
    if index_ch == 'D' || worktree_ch == 'D' {
        return ("D", index_ch == 'D' && worktree_ch == ' ');
    }
    if index_ch == 'A' {
        return ("A", worktree_ch == ' ');
    }
    if index_ch != ' ' && worktree_ch == ' ' {
        return ("M", true);
    }
    ("M", index_ch != ' ')
}

fn git_summary_inner(raw_path: &str) -> Result<GitSummary, String> {
    let dir = resolve_dir_arg(raw_path)?;
    let Some(root) = git_repo_root(&dir) else {
        return Ok(GitSummary {
            is_repo: false,
            root: None,
            branch: None,
            total_additions: 0,
            total_deletions: 0,
            files: Vec::new(),
        });
    };

    let branch = git_branch_name(&root);
    let mut numstat: HashMap<String, (usize, usize)> = HashMap::new();
    collect_numstat(&root, false, &mut numstat);
    collect_numstat(&root, true, &mut numstat);

    let status_out = git_cmd(&root)
        .args(["status", "--porcelain=v1", "-uall"])
        .output()
        .map_err(|e| format!("无法执行 git status: {e}"))?;

    let mut files: Vec<GitFileChange> = Vec::new();
    let mut total_additions = 0usize;
    let mut total_deletions = 0usize;

    if status_out.status.success() {
        let stdout = String::from_utf8_lossy(&status_out.stdout);
        for line in stdout.lines() {
            if line.len() < 4 {
                continue;
            }
            let mut chars = line.chars();
            let index_ch = chars.next().unwrap_or(' ');
            let worktree_ch = chars.next().unwrap_or(' ');
            let rest = line[3..].trim();
            if rest.is_empty() {
                continue;
            }
            let path = if let Some((_, new_path)) = rest.split_once(" -> ") {
                new_path.trim().to_string()
            } else {
                rest.to_string()
            };

            let (status, staged) = parse_status_code(index_ch, worktree_ch);
            let (additions, deletions) = if status == "?" {
                (count_untracked_lines(&root.join(&path)), 0)
            } else {
                numstat.get(&path).copied().unwrap_or((0, 0))
            };

            total_additions += additions;
            total_deletions += deletions;
            files.push(GitFileChange {
                path,
                status: status.to_string(),
                staged,
                additions,
                deletions,
            });
            if files.len() >= MAX_GIT_FILES {
                break;
            }
        }
    }

    Ok(GitSummary {
        is_repo: true,
        root: Some(root.to_string_lossy().into_owned()),
        branch,
        total_additions,
        total_deletions,
        files,
    })
}

#[tauri::command]
pub async fn workspace_git_summary(path: String) -> Result<GitSummary, String> {
    tokio::task::spawn_blocking(move || git_summary_inner(&path))
        .await
        .map_err(|e| format!("Git 状态检查失败: {e}"))?
}

fn cap_string_bytes(text: String, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n... (diff 已截断)\n", &text[..end])
}

fn synthesize_untracked_diff(root: &Path, rel: &str) -> Result<String, String> {
    let full = root.join(rel);
    let meta = fs::metadata(&full).map_err(|e| format!("无法读取文件 {rel}: {e}"))?;
    if !meta.is_file() {
        return Err(format!("路径不是常规文件: {rel}"));
    }
    let mut file = File::open(&full).map_err(|e| format!("无法打开文件 {rel}: {e}"))?;
    let mut buf = vec![0u8; MAX_PREVIEW_BYTES.min(meta.len() as usize + 1)];
    let n = file.read(&mut buf).map_err(|e| format!("读取失败: {e}"))?;
    buf.truncate(n);
    if buf.contains(&0) {
        return Ok("[二进制文件，无法显示文本 Diff]".to_string());
    }
    let Ok(text) = std::str::from_utf8(&buf) else {
        return Ok("[非 UTF-8 文件，无法显示文本 Diff]".to_string());
    };
    let lines: Vec<&str> = text.lines().collect();
    let count = lines.len();
    let mut out = format!("--- /dev/null\n+++ b/{rel}\n@@ -0,0 +1,{count} @@\n");
    for line in lines {
        out.push('+');
        out.push_str(line);
        out.push('\n');
    }
    if meta.len() as usize > MAX_PREVIEW_BYTES {
        out.push_str("... (未跟踪文件预览已截断)\n");
    }
    Ok(out)
}

fn git_diff_inner(raw_path: &str, file: Option<String>) -> Result<String, String> {
    let dir = resolve_dir_arg(raw_path)?;
    let Some(root) = git_repo_root(&dir) else {
        return Err("当前目录不是 Git 仓库".to_string());
    };
    let has_head = git_has_head(&root);
    let rel_file = file
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    if let Some(rel) = rel_file {
        let status_out = git_cmd(&root)
            .args(["status", "--porcelain=v1", "--", &rel])
            .output();
        if let Ok(out) = status_out {
            let s = String::from_utf8_lossy(&out.stdout);
            if s.lines().any(|l| l.starts_with("??")) {
                return synthesize_untracked_diff(&root, &rel);
            }
        }

        if has_head {
            let out = git_cmd(&root)
                .args(["diff", "HEAD", "--", &rel])
                .output()
                .map_err(|e| format!("执行 git diff 失败: {e}"))?;
            return Ok(cap_string_bytes(
                String::from_utf8_lossy(&out.stdout).into_owned(),
                MAX_DIFF_BYTES,
            ));
        }

        let staged = git_cmd(&root)
            .args(["diff", "--cached", "--", &rel])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        let unstaged = git_cmd(&root)
            .args(["diff", "--", &rel])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        let combined = if staged.is_empty() {
            unstaged
        } else if unstaged.is_empty() {
            staged
        } else {
            format!("{staged}\n{unstaged}")
        };
        return Ok(cap_string_bytes(combined, MAX_DIFF_BYTES));
    }

    if has_head {
        let out = git_cmd(&root)
            .args(["diff", "HEAD"])
            .output()
            .map_err(|e| format!("执行 git diff 失败: {e}"))?;
        return Ok(cap_string_bytes(
            String::from_utf8_lossy(&out.stdout).into_owned(),
            MAX_DIFF_BYTES,
        ));
    }

    let staged = git_cmd(&root)
        .args(["diff", "--cached"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let unstaged = git_cmd(&root)
        .arg("diff")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    Ok(cap_string_bytes(
        format!("{staged}{unstaged}"),
        MAX_DIFF_BYTES,
    ))
}

#[tauri::command]
pub async fn workspace_git_diff(path: String, file: Option<String>) -> Result<String, String> {
    tokio::task::spawn_blocking(move || git_diff_inner(&path, file))
        .await
        .map_err(|e| format!("读取 Git Diff 失败: {e}"))?
}

fn read_file_inner(raw_root: &str, raw_path: &str) -> Result<WorkspaceFilePreview, String> {
    let target_trimmed = raw_path.trim();
    if target_trimmed.is_empty() {
        return Err("文件路径不能为空".to_string());
    }

    let root_canon = if raw_root.trim().is_empty() {
        None
    } else {
        Some(resolve_dir_arg(raw_root)?)
    };

    let candidate = {
        let p = expand_tilde(target_trimmed);
        if p.is_absolute() {
            p
        } else if let Some(ref root) = root_canon {
            root.join(p)
        } else {
            resolve_default_dir()?.join(p)
        }
    };

    if !candidate.exists() {
        return Err(format!("文件不存在: {}", candidate.display()));
    }
    let canon = fs::canonicalize(&candidate)
        .map_err(|e| format!("无法访问文件 {}: {e}", candidate.display()))?;
    if let Some(ref root) = root_canon
        && !canon.starts_with(root)
    {
        return Err("拒绝访问工作目录之外的文件".to_string());
    }
    let meta = fs::metadata(&canon).map_err(|e| format!("无法读取文件信息: {e}"))?;
    if !meta.is_file() {
        return Err("所选路径不是常规文件".to_string());
    }

    let size = meta.len();
    let mut file = File::open(&canon).map_err(|e| format!("无法打开文件: {e}"))?;
    let mut buf = vec![0u8; MAX_PREVIEW_BYTES + 1];
    let n = file
        .read(&mut buf)
        .map_err(|e| format!("读取文件失败: {e}"))?;
    buf.truncate(n);

    let truncated = n > MAX_PREVIEW_BYTES || size as usize > MAX_PREVIEW_BYTES;
    if buf.len() > MAX_PREVIEW_BYTES {
        buf.truncate(MAX_PREVIEW_BYTES);
    }

    let name = canon
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file")
        .to_string();
    let display_path = if let Some(ref root) = root_canon {
        canon
            .strip_prefix(root)
            .ok()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| canon.to_string_lossy().into_owned())
    } else {
        canon.to_string_lossy().into_owned()
    };

    if buf.contains(&0) {
        return Ok(WorkspaceFilePreview {
            path: display_path,
            name,
            content: String::new(),
            line_count: 0,
            truncated,
            binary: true,
            size,
        });
    }

    let text = match String::from_utf8(buf) {
        Ok(s) => s,
        Err(err) => {
            // If truncated mid-UTF-8 char, trim up to 3 trailing bytes and retry.
            let mut bytes = err.into_bytes();
            let mut valid = None;
            for _ in 0..4 {
                if bytes.is_empty() {
                    break;
                }
                bytes.pop();
                if let Ok(s) = String::from_utf8(bytes.clone()) {
                    valid = Some(s);
                    break;
                }
            }
            match valid {
                Some(s) if truncated => s,
                _ => {
                    return Ok(WorkspaceFilePreview {
                        path: display_path,
                        name,
                        content: String::new(),
                        line_count: 0,
                        truncated,
                        binary: true,
                        size,
                    });
                }
            }
        }
    };

    let line_count = if text.is_empty() {
        0
    } else {
        text.lines().count()
    };

    Ok(WorkspaceFilePreview {
        path: display_path,
        name,
        content: text,
        line_count,
        truncated,
        binary: false,
        size,
    })
}

#[tauri::command]
pub async fn workspace_read_file(
    root: String,
    path: String,
) -> Result<WorkspaceFilePreview, String> {
    tokio::task::spawn_blocking(move || read_file_inner(&root, &path))
        .await
        .map_err(|e| format!("读取文件任务失败: {e}"))?
}

fn open_external_blocking(raw_path: &str, target: &str) -> Result<(), String> {
    let expanded = if raw_path.trim().is_empty() {
        resolve_default_dir()?
    } else {
        expand_tilde(raw_path)
    };
    if !expanded.exists() {
        return Err(format!("路径不存在: {}", expanded.display()));
    }
    let canon = fs::canonicalize(&expanded).unwrap_or(expanded);
    let dir_target = if canon.is_dir() {
        canon.clone()
    } else {
        canon
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or(canon.clone())
    };
    let path_str = canon.to_string_lossy().into_owned();
    let dir_str = dir_target.to_string_lossy().into_owned();
    let kind = target.trim().to_ascii_lowercase();

    #[cfg(target_os = "macos")]
    {
        let mut cmd = Command::new("open");
        match kind.as_str() {
            "finder" => {
                if canon.is_dir() {
                    cmd.arg(&path_str);
                } else {
                    cmd.args(["-R", &path_str]);
                }
            }
            "terminal" => {
                cmd.args(["-a", "Terminal", &dir_str]);
            }
            "cursor" => {
                cmd.args(["-a", "Cursor", &dir_str]);
            }
            "vscode" | "code" => {
                cmd.args(["-a", "Visual Studio Code", &dir_str]);
            }
            _ => return Err(format!("不支持的打开方式: {target}")),
        }
        let out = cmd.output().map_err(|e| format!("无法启动外部应用: {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(if err.is_empty() {
                format!("未找到应用或无法打开 ({target})")
            } else {
                err
            });
        }
        Ok(())
    }

    #[cfg(not(target_os = "macos"))]
    {
        let mut cmd = match kind.as_str() {
            "finder" => {
                #[cfg(target_os = "windows")]
                let mut c = {
                    let mut x = Command::new("explorer");
                    x.arg(&dir_str);
                    x
                };
                #[cfg(not(target_os = "windows"))]
                let mut c = {
                    let mut x = Command::new("xdg-open");
                    x.arg(&dir_str);
                    x
                };
                c
            }
            "cursor" => {
                let mut c = Command::new("cursor");
                c.arg(&dir_str);
                c
            }
            "vscode" | "code" => {
                let mut c = Command::new("code");
                c.arg(&dir_str);
                c
            }
            _ => return Err(format!("当前系统暂不支持外部打开方式: {target}")),
        };
        let status = cmd.status().map_err(|e| format!("无法启动外部应用: {e}"))?;
        if !status.success() {
            return Err(format!("打开失败 ({target})"));
        }
        Ok(())
    }
}

#[tauri::command]
pub async fn workspace_open_external(path: String, target: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || open_external_blocking(&path, &target))
        .await
        .map_err(|e| format!("打开外部应用失败: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_workspace(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "mina-workspace-test-{label}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn lists_and_sorts_directories_before_files() {
        let dir = temp_workspace("sort");
        fs::create_dir_all(dir.join("zeta")).unwrap();
        fs::create_dir_all(dir.join("Alpha")).unwrap();
        fs::write(dir.join("beta.rs"), "fn main() {}").unwrap();
        fs::write(dir.join("a.txt"), "hi").unwrap();
        fs::write(dir.join(".DS_Store"), "junk").unwrap();

        let listing = list_dir_inner(dir.to_str().unwrap(), false).unwrap();
        let names: Vec<(&str, bool)> = listing
            .entries
            .iter()
            .map(|e| (e.name.as_str(), e.is_dir))
            .collect();

        assert_eq!(
            names,
            vec![
                ("Alpha", true),
                ("zeta", true),
                ("a.txt", false),
                ("beta.rs", false),
            ]
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn hides_dotfiles_by_default_and_shows_when_enabled() {
        let dir = temp_workspace("hidden");
        fs::create_dir_all(dir.join(".git")).unwrap();
        fs::write(dir.join(".env"), "SECRET=1").unwrap();
        fs::write(dir.join(".DS_Store"), "junk").unwrap();
        fs::write(dir.join("README.md"), "# mina").unwrap();

        let without_hidden = list_dir_inner(dir.to_str().unwrap(), false).unwrap();
        let names_default: Vec<&str> = without_hidden
            .entries
            .iter()
            .map(|e| e.name.as_str())
            .collect();
        assert_eq!(names_default, vec!["README.md"]);

        let with_hidden = list_dir_inner(dir.to_str().unwrap(), true).unwrap();
        let names_all: Vec<&str> = with_hidden
            .entries
            .iter()
            .map(|e| e.name.as_str())
            .collect();
        assert_eq!(names_all, vec![".git", ".env", "README.md"]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn returns_error_for_nonexistent_directory() {
        let missing =
            std::env::temp_dir().join(format!("mina-workspace-missing-{}", std::process::id()));
        let _ = fs::remove_dir_all(&missing);
        let err = list_dir_inner(missing.to_str().unwrap(), false).unwrap_err();
        assert!(err.contains("目录不存在"));
    }

    #[test]
    fn git_summary_handles_non_repo_and_unborn_repo_with_utf8_paths() {
        let non_repo = temp_workspace("non-git");
        let summary = git_summary_inner(non_repo.to_str().unwrap()).unwrap();
        assert!(!summary.is_repo);
        assert!(summary.files.is_empty());
        let _ = fs::remove_dir_all(&non_repo);

        let repo = temp_workspace("git-unborn");
        let init = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["init", "-b", "main"])
            .output();
        if init.as_ref().is_ok_and(|o| o.status.success()) {
            fs::create_dir_all(repo.join("目录")).unwrap();
            fs::write(repo.join("目录/测试.txt"), "line1\nline2\n").unwrap();
            fs::write(repo.join("staged.txt"), "hello\n").unwrap();
            let _ = Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(["add", "staged.txt"])
                .output();

            let s = git_summary_inner(repo.to_str().unwrap()).unwrap();
            assert!(s.is_repo);
            assert_eq!(s.branch.as_deref(), Some("main"));
            assert!(
                s.files
                    .iter()
                    .any(|f| f.path == "目录/测试.txt" && f.status == "?" && f.additions == 2)
            );
            assert!(
                s.files
                    .iter()
                    .any(|f| f.path == "staged.txt" && f.status == "A" && f.additions == 1)
            );

            let untracked_diff =
                git_diff_inner(repo.to_str().unwrap(), Some("目录/测试.txt".into())).unwrap();
            assert!(untracked_diff.contains("+line1"));
            assert!(untracked_diff.contains("+line2"));

            let staged_diff =
                git_diff_inner(repo.to_str().unwrap(), Some("staged.txt".into())).unwrap();
            assert!(staged_diff.contains("+hello"));
        }
        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn reads_text_and_detects_binary_files() {
        let dir = temp_workspace("preview");
        fs::write(
            dir.join("hello.rs"),
            "fn main() {\n    println!(\"hi\");\n}\n",
        )
        .unwrap();
        fs::write(dir.join("bin.dat"), [0u8, 159, 146, 150]).unwrap();

        let text_preview = read_file_inner(dir.to_str().unwrap(), "hello.rs").unwrap();
        assert!(!text_preview.binary);
        assert_eq!(text_preview.line_count, 3);
        assert!(text_preview.content.contains("fn main()"));

        let bin_preview = read_file_inner(dir.to_str().unwrap(), "bin.dat").unwrap();
        assert!(bin_preview.binary);

        let outside = read_file_inner(dir.to_str().unwrap(), "../").unwrap_err();
        assert!(outside.contains("拒绝") || outside.contains("不是常规文件"));

        let _ = fs::remove_dir_all(&dir);
    }
}
