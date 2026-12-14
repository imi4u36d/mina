//! Explicit Git write operations for the review panel.
//!
//! Every command validates paths against the project root and invokes git with
//! an argument array, never a shell string. Commit is intentionally selective:
//! only the paths the user checked are added and committed.

use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitBranch {
    pub name: String,
    pub current: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitCommitResult {
    pub sha: String,
    pub short_sha: String,
    pub branch: String,
    pub subject: String,
}

fn resolve_root(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("工作目录不能为空".to_string());
    }
    let path = PathBuf::from(trimmed);
    if !path.is_dir() {
        return Err(format!("工作目录不存在或不是目录: {}", path.display()));
    }
    fs::canonicalize(&path).map_err(|e| format!("无法解析工作目录: {e}"))
}

fn validate_paths(root: &Path, paths: &[String]) -> Result<Vec<String>, String> {
    let mut clean = Vec::new();
    for raw in paths {
        let path = Path::new(raw);
        if path.is_absolute() || raw.split('/').any(|part| part == "..") || raw.trim().is_empty() {
            return Err(format!("拒绝访问工作目录之外的路径: {raw}"));
        }
        let candidate = root.join(path);
        let parent = candidate
            .parent()
            .ok_or_else(|| format!("路径无效: {raw}"))?;
        let parent = fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
        if !parent.starts_with(root) {
            return Err(format!("拒绝访问工作目录之外的路径: {raw}"));
        }
        clean.push(raw.replace('\\', "/"));
    }
    Ok(clean)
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
pub fn git_stage(root: String, paths: Vec<String>) -> Result<(), String> {
    let root = resolve_root(&root)?;
    let paths = validate_paths(&root, &paths)?;
    if paths.is_empty() {
        return Err("没有选择文件".to_string());
    }
    let mut args = vec!["add", "--"];
    args.extend(paths.iter().map(String::as_str));
    git(&root, &args)?;
    Ok(())
}

#[tauri::command]
pub fn git_unstage(root: String, paths: Vec<String>) -> Result<(), String> {
    let root = resolve_root(&root)?;
    let paths = validate_paths(&root, &paths)?;
    if paths.is_empty() {
        return Err("没有选择文件".to_string());
    }
    let mut args = vec!["restore", "--staged", "--"];
    args.extend(paths.iter().map(String::as_str));
    git(&root, &args)?;
    Ok(())
}

#[tauri::command]
pub fn git_commit(
    root: String,
    message: String,
    paths: Vec<String>,
) -> Result<GitCommitResult, String> {
    let root = resolve_root(&root)?;
    let subject = message.trim();
    if subject.is_empty() {
        return Err("提交信息不能为空".to_string());
    }
    let paths = validate_paths(&root, &paths)?;
    if paths.is_empty() {
        return Err("请选择要提交的文件".to_string());
    }
    let mut add_args = vec!["add", "-A", "--"];
    add_args.extend(paths.iter().map(String::as_str));
    git(&root, &add_args)?;

    let mut commit_args = vec!["commit", "--only", "-m", subject, "--"];
    commit_args.extend(paths.iter().map(String::as_str));
    git(&root, &commit_args)?;

    let sha = git(&root, &["rev-parse", "HEAD"])?;
    let branch = git(&root, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    Ok(GitCommitResult {
        short_sha: sha.chars().take(8).collect(),
        sha,
        branch,
        subject: subject.to_string(),
    })
}

#[tauri::command]
pub fn git_branches(root: String) -> Result<Vec<GitBranch>, String> {
    let root = resolve_root(&root)?;
    let raw = git(&root, &["branch", "--format=%(refname:short)%09%(HEAD)"])?;
    let branches = raw
        .lines()
        .filter_map(|line| {
            let (name, head) = line.split_once('\t')?;
            Some(GitBranch {
                name: name.trim().to_string(),
                current: head.trim() == "*",
            })
        })
        .collect();
    Ok(branches)
}

#[tauri::command]
pub fn git_checkout(root: String, branch: String, create: Option<bool>) -> Result<(), String> {
    let root = resolve_root(&root)?;
    let branch = branch.trim();
    if branch.is_empty() || branch.starts_with('-') {
        return Err("分支名无效".to_string());
    }
    git(&root, &["check-ref-format", "--branch", branch])?;
    if create.unwrap_or(false) {
        git(&root, &["switch", "-c", branch])?;
    } else {
        git(&root, &["switch", branch])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_escaping_paths() {
        let root = std::env::temp_dir();
        assert!(validate_paths(&root, &["../etc/passwd".to_string()]).is_err());
        assert!(validate_paths(&root, &["/etc/passwd".to_string()]).is_err());
    }
}

#[tauri::command]
pub fn git_push(root: String) -> Result<String, String> {
    let root = resolve_root(&root)?;
    git(&root, &["push"])
}

#[cfg(test)]
mod commit_tests {
    use super::*;

    fn run(root: &Path, args: &[&str]) {
        let status = Command::new("git")
            .args(args)
            .current_dir(root)
            .status()
            .unwrap();
        assert!(status.success(), "git {:?}", args);
    }

    #[test]
    fn commits_only_selected_paths() {
        let root = std::env::temp_dir().join(format!("mina-git-commit-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        run(&root, &["init", "-q"]);
        run(&root, &["config", "user.name", "mina"]);
        run(&root, &["config", "user.email", "mina@localhost"]);
        fs::write(root.join("base.txt"), "base\n").unwrap();
        run(&root, &["add", "base.txt"]);
        run(&root, &["commit", "-q", "-m", "init"]);

        fs::write(root.join("a.txt"), "a\n").unwrap();
        fs::write(root.join("b.txt"), "b\n").unwrap();
        let result = git_commit(
            root.to_string_lossy().into_owned(),
            "only a".into(),
            vec!["a.txt".into()],
        )
        .unwrap();
        assert!(!result.short_sha.is_empty());
        let names = Command::new("git")
            .args(["show", "--pretty=", "--name-only", "HEAD"])
            .current_dir(&root)
            .output()
            .unwrap();
        let names = String::from_utf8_lossy(&names.stdout);
        assert!(names.contains("a.txt"));
        assert!(!names.contains("b.txt"));
        let _ = fs::remove_dir_all(&root);
    }
}
