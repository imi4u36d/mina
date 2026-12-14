//! Project context files that Pi loads before a run.
//!
//! Mina only exposes the conventional files; it never invents a second rules
//! format. Saving is atomic and limited to these paths inside the project.

use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

const RULE_FILES: &[(&str, &str)] = &[
    ("AGENTS.md", "项目规则"),
    ("CLAUDE.md", "Claude 规则"),
    (".pi/SYSTEM.md", "Pi 系统提示"),
    (".pi/APPEND_SYSTEM.md", "Pi 追加系统提示"),
];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleFile {
    pub path: String,
    pub label: String,
    pub exists: bool,
    pub content: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RulesPayload {
    pub root: String,
    pub files: Vec<RuleFile>,
}

fn resolve_root(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("工作目录不能为空".to_string());
    }
    let path = PathBuf::from(trimmed);
    if !path.is_dir() {
        return Err(format!("工作目录不存在: {}", path.display()));
    }
    fs::canonicalize(&path).map_err(|e| format!("无法解析工作目录: {e}"))
}

fn allowed_path(root: &Path, rel: &str) -> Result<PathBuf, String> {
    if !RULE_FILES.iter().any(|(name, _)| *name == rel) {
        return Err(format!("不支持的规则文件: {rel}"));
    }
    let path = root.join(rel);
    if !path.starts_with(root) {
        return Err("规则文件必须位于项目内".to_string());
    }
    Ok(path)
}

#[tauri::command]
pub fn rules_get(root: String) -> Result<RulesPayload, String> {
    let root = resolve_root(&root)?;
    let files = RULE_FILES
        .iter()
        .map(|(path, label)| {
            let full = root.join(path);
            let content = if full.is_file() {
                fs::read_to_string(&full).unwrap_or_default()
            } else {
                String::new()
            };
            RuleFile {
                path: (*path).to_string(),
                label: (*label).to_string(),
                exists: full.is_file(),
                content,
            }
        })
        .collect();
    Ok(RulesPayload {
        root: root.to_string_lossy().into_owned(),
        files,
    })
}

#[tauri::command]
pub fn rules_save(root: String, path: String, content: String) -> Result<(), String> {
    let root = resolve_root(&root)?;
    let target = allowed_path(&root, path.trim())?;
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建规则目录: {e}"))?;
    }
    let tmp = target.with_extension(format!("tmp-{}", std::process::id()));
    fs::write(&tmp, content).map_err(|e| format!("无法写入规则文件: {e}"))?;
    fs::rename(&tmp, &target).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("无法替换规则文件: {e}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unknown_rule_files() {
        let root = std::env::temp_dir();
        assert!(allowed_path(&root, "../outside.md").is_err());
        assert!(allowed_path(&root, "README.md").is_err());
        assert!(allowed_path(&root, "AGENTS.md").is_ok());
    }
}

#[cfg(test)]
mod roundtrip_tests {
    use super::*;

    #[test]
    fn saves_and_reads_agents_md() {
        let root = std::env::temp_dir().join(format!("mina-rules-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        rules_save(
            root.to_string_lossy().into_owned(),
            "AGENTS.md".into(),
            "# rules\n".into(),
        )
        .unwrap();
        let payload = rules_get(root.to_string_lossy().into_owned()).unwrap();
        let file = payload
            .files
            .iter()
            .find(|file| file.path == "AGENTS.md")
            .unwrap();
        assert!(file.exists);
        assert_eq!(file.content, "# rules\n");
        let _ = fs::remove_dir_all(&root);
    }
}
