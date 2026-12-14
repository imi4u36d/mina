//! Fast project file listing and text search for the quick-open UI.
//!
//! This deliberately uses `ignore` (the walker behind ripgrep) so `.gitignore`
//! and common vendor directories are respected without shelling out to `rg`.

use ignore::WalkBuilder;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const MAX_FILE_BYTES: u64 = 512 * 1024;
const MAX_FILE_SCAN: usize = 40_000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub path: String,
    pub name: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextMatch {
    pub path: String,
    pub line: usize,
    pub column: usize,
    pub preview: String,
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

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

#[tauri::command]
fn search_files_inner(root: String, limit: Option<usize>) -> Result<Vec<FileEntry>, String> {
    let root = resolve_root(&root)?;
    let cap = limit.unwrap_or(20_000).clamp(1, MAX_FILE_SCAN);
    let mut entries = Vec::new();
    let walker = WalkBuilder::new(&root)
        .standard_filters(true)
        .hidden(true)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .build();
    for result in walker {
        if entries.len() >= cap {
            break;
        }
        let Ok(entry) = result else { continue };
        if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        entries.push(FileEntry {
            path: relative(&root, path),
            name: path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_string(),
            size: meta.len(),
        });
    }
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(entries)
}

#[tauri::command]
fn search_text_inner(
    root: String,
    query: String,
    case_sensitive: Option<bool>,
    limit: Option<usize>,
) -> Result<Vec<TextMatch>, String> {
    let root = resolve_root(&root)?;
    let needle = query.trim().to_string();
    if needle.is_empty() {
        return Ok(Vec::new());
    }
    let case_sensitive = case_sensitive.unwrap_or(false);
    let cap = limit.unwrap_or(200).clamp(1, 2000);
    let lowered = needle.to_lowercase();
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut matches = Vec::new();
    let walker = WalkBuilder::new(&root)
        .standard_filters(true)
        .hidden(true)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .build();
    for result in walker {
        if matches.len() >= cap || Instant::now() > deadline {
            break;
        }
        let Ok(entry) = result else { continue };
        if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if meta.len() == 0 || meta.len() > MAX_FILE_BYTES {
            continue;
        }
        let Ok(text) = fs::read_to_string(entry.path()) else {
            continue;
        };
        if text.contains('\0') {
            continue;
        }
        for (line_index, line) in text.lines().enumerate() {
            let haystack = if case_sensitive {
                line.to_string()
            } else {
                line.to_lowercase()
            };
            let needle = if case_sensitive { &needle } else { &lowered };
            if let Some(byte_index) = haystack.find(needle) {
                let column = haystack[..byte_index].chars().count() + 1;
                let preview = line.trim();
                matches.push(TextMatch {
                    path: relative(&root, entry.path()),
                    line: line_index + 1,
                    column,
                    preview: preview.chars().take(240).collect(),
                });
                if matches.len() >= cap {
                    break;
                }
            }
        }
    }
    Ok(matches)
}

#[tauri::command]
pub async fn search_files(root: String, limit: Option<usize>) -> Result<Vec<FileEntry>, String> {
    tauri::async_runtime::spawn_blocking(move || search_files_inner(root, limit))
        .await
        .map_err(|e| format!("搜索文件任务失败: {e}"))?
}

#[tauri::command]
pub async fn search_text(
    root: String,
    query: String,
    case_sensitive: Option<bool>,
    limit: Option<usize>,
) -> Result<Vec<TextMatch>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        search_text_inner(root, query, case_sensitive, limit)
    })
    .await
    .map_err(|e| format!("搜索任务失败: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_normalizes_separators() {
        let root = Path::new("/tmp/root");
        let path = Path::new("/tmp/root/src/main.js");
        assert_eq!(relative(root, path), "src/main.js");
    }
}
