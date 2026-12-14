//! Create isolated Git worktrees for parallel agent threads.
//!
//! Worktrees live under the app data directory, so Mina never writes generated
//! directories into the user's project. The repository still tracks them in
//! `.git/worktrees`, and `git worktree list` can inspect them.

use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tauri::{AppHandle, Manager};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeResult {
    pub path: String,
    pub branch: String,
    pub root: String,
}

fn app_data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("无法定位应用数据目录: {e}"))?;
    fs::create_dir_all(&dir).map_err(|e| format!("无法创建应用数据目录: {e}"))?;
    Ok(dir)
}

fn project_key(root: &Path) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in root.to_string_lossy().as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

fn slugify(value: &str) -> String {
    let mut slug = value
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>();
    while slug.contains("--") {
        slug = slug.replace("--", "-");
    }
    slug.trim_matches('-').chars().take(32).collect()
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(root)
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
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

#[tauri::command]
pub async fn worktree_create(
    app: AppHandle,
    root: String,
    name: String,
) -> Result<WorktreeResult, String> {
    let root = PathBuf::from(root.trim());
    if !root.is_dir() {
        return Err("工作目录不存在".to_string());
    }
    let root = fs::canonicalize(&root).map_err(|e| format!("无法解析工作目录: {e}"))?;
    git(&root, &["rev-parse", "--show-toplevel"])?;
    if git(&root, &["rev-parse", "--verify", "HEAD"]).is_err() {
        return Err("仓库还没有提交，无法创建 worktree".to_string());
    }
    let base_slug = slugify(&name);
    let slug = if base_slug.is_empty() {
        format!(
            "task-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0)
        )
    } else {
        base_slug
    };
    let parent = app_data_dir(&app)?
        .join("worktrees")
        .join(project_key(&root))
        .join(&slug);
    if parent.exists() {
        return Err(format!("worktree 已存在: {}", parent.display()));
    }
    if let Some(parent_dir) = parent.parent() {
        fs::create_dir_all(parent_dir).map_err(|e| format!("无法创建 worktree 目录: {e}"))?;
    }
    let branch = format!("mina/{slug}");
    let path_str = parent.to_string_lossy().into_owned();
    git(
        &root,
        &["worktree", "add", "-b", &branch, &path_str, "HEAD"],
    )?;
    Ok(WorktreeResult {
        path: path_str,
        branch,
        root: root.to_string_lossy().into_owned(),
    })
}

#[tauri::command]
pub fn worktree_list(root: String) -> Result<Vec<String>, String> {
    let root = PathBuf::from(root.trim());
    if !root.is_dir() {
        return Err("工作目录不存在".to_string());
    }
    let raw = git(&root, &["worktree", "list", "--porcelain"])?;
    Ok(raw
        .lines()
        .filter_map(|line| line.strip_prefix("worktree ").map(str::to_string))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugifies_names() {
        assert_eq!(slugify("Fix Login!!"), "fix-login");
        assert_eq!(slugify("  "), "");
    }
}
