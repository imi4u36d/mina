//! Project-defined verification commands (tests, typecheck, lint).
//!
//! Commands come from `.mina/checks.json` or detected project manifests. They
//! run with the same user environment as the app and never through the agent.

use futures_util::future::join_all;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::time::timeout;

const MAX_OUTPUT_BYTES: usize = 256 * 1024;
const DEFAULT_TIMEOUT_MS: u64 = 180_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckSpec {
    pub id: String,
    pub name: String,
    pub command: String,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
}

fn default_timeout() -> u64 {
    DEFAULT_TIMEOUT_MS
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChecksFile {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub checks: Vec<CheckSpec>,
    #[serde(default)]
    pub auto_run: Vec<String>,
    #[serde(default)]
    pub done_gate: bool,
}

fn default_version() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChecksPayload {
    pub configured: bool,
    pub checks: Vec<CheckSpec>,
    pub auto_run: Vec<String>,
    pub done_gate: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckResult {
    pub id: String,
    pub name: String,
    pub command: String,
    pub status: String,
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    pub output: String,
    pub truncated: bool,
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

fn read_text(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > 2 * 1024 * 1024 {
        return None;
    }
    fs::read_to_string(path).ok()
}

fn detect_package_manager(root: &Path) -> &'static str {
    if root.join("pnpm-lock.yaml").is_file() {
        "pnpm"
    } else if root.join("yarn.lock").is_file() {
        "yarn"
    } else if root.join("bun.lockb").is_file() || root.join("bun.lock").is_file() {
        "bun"
    } else {
        "npm"
    }
}

fn package_checks(root: &Path) -> Vec<CheckSpec> {
    let manager = detect_package_manager(root);
    let Some(raw) = read_text(&root.join("package.json")) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return Vec::new();
    };
    let Some(scripts) = value.get("scripts").and_then(|v| v.as_object()) else {
        return Vec::new();
    };
    let candidates = [
        ("typecheck", "类型检查"),
        ("test", "测试"),
        ("lint", "Lint"),
        ("check", "检查"),
        ("build", "构建"),
    ];
    let mut checks = Vec::new();
    for (key, label) in candidates {
        if !scripts.contains_key(key) {
            continue;
        }
        let command = if key == "test" {
            match manager {
                "pnpm" => "pnpm test".to_string(),
                "yarn" => "yarn test".to_string(),
                "bun" => "bun test".to_string(),
                _ => "npm test".to_string(),
            }
        } else {
            format!("{manager} run {key}")
        };
        checks.push(CheckSpec {
            id: key.to_string(),
            name: format!("{label} ({key})"),
            command,
            timeout_ms: if key == "build" {
                600_000
            } else {
                DEFAULT_TIMEOUT_MS
            },
        });
    }
    checks
}

fn cargo_checks(root: &Path) -> Vec<CheckSpec> {
    if !root.join("Cargo.toml").is_file() {
        return Vec::new();
    }
    vec![
        CheckSpec {
            id: "cargo-test".to_string(),
            name: "Cargo 测试".to_string(),
            command: "cargo test --all-targets".to_string(),
            timeout_ms: 600_000,
        },
        CheckSpec {
            id: "cargo-check".to_string(),
            name: "Cargo 检查".to_string(),
            command: "cargo check --all-targets".to_string(),
            timeout_ms: 300_000,
        },
    ]
}

fn python_checks(root: &Path) -> Vec<CheckSpec> {
    let has_pyproject = root.join("pyproject.toml").is_file();
    let has_pytest = root.join("pytest.ini").is_file()
        || root.join("tests").is_dir()
        || read_text(&root.join("pyproject.toml"))
            .map(|text| text.contains("pytest"))
            .unwrap_or(false);
    if !has_pyproject && !has_pytest {
        return Vec::new();
    }
    let mut checks = Vec::new();
    if has_pytest {
        checks.push(CheckSpec {
            id: "pytest".to_string(),
            name: "Pytest".to_string(),
            command: "python -m pytest".to_string(),
            timeout_ms: 300_000,
        });
    }
    checks
}

fn go_checks(root: &Path) -> Vec<CheckSpec> {
    if !root.join("go.mod").is_file() {
        return Vec::new();
    }
    vec![CheckSpec {
        id: "go-test".to_string(),
        name: "Go 测试".to_string(),
        command: "go test ./...".to_string(),
        timeout_ms: 300_000,
    }]
}

#[tauri::command]
pub fn checks_get(root: String) -> Result<ChecksPayload, String> {
    let root = resolve_root(&root)?;
    let path = root.join(".mina").join("checks.json");
    if path.is_file() {
        let raw = fs::read_to_string(&path).map_err(|e| format!("无法读取检查配置: {e}"))?;
        let mut file: ChecksFile =
            serde_json::from_str(&raw).map_err(|e| format!("检查配置格式错误: {e}"))?;
        file.version = 1;
        for check in &mut file.checks {
            if check.timeout_ms == 0 {
                check.timeout_ms = DEFAULT_TIMEOUT_MS;
            }
        }
        return Ok(ChecksPayload {
            configured: true,
            checks: file.checks,
            auto_run: file.auto_run,
            done_gate: file.done_gate,
        });
    }
    Ok(ChecksPayload {
        configured: false,
        checks: Vec::new(),
        auto_run: Vec::new(),
        done_gate: false,
    })
}

#[tauri::command]
pub fn checks_detect(root: String) -> Result<Vec<CheckSpec>, String> {
    let root = resolve_root(&root)?;
    let mut checks = Vec::new();
    checks.extend(package_checks(&root));
    checks.extend(cargo_checks(&root));
    checks.extend(python_checks(&root));
    checks.extend(go_checks(&root));
    // Deduplicate by id while keeping the first, most specific suggestion.
    let mut seen = std::collections::HashSet::new();
    checks.retain(|check| seen.insert(check.id.clone()));
    Ok(checks)
}

#[tauri::command]
pub fn checks_save(
    root: String,
    checks: Vec<CheckSpec>,
    auto_run: Option<Vec<String>>,
    done_gate: Option<bool>,
) -> Result<ChecksPayload, String> {
    let root = resolve_root(&root)?;
    let dir = root.join(".mina");
    fs::create_dir_all(&dir).map_err(|e| format!("无法创建 .mina 目录: {e}"))?;
    let mut checks = checks;
    for (index, check) in checks.iter_mut().enumerate() {
        if check.id.trim().is_empty() {
            check.id = format!("check-{}", index + 1);
        }
        if check.name.trim().is_empty() {
            check.name = check.command.clone();
        }
        if check.command.trim().is_empty() {
            return Err("检查命令不能为空".to_string());
        }
        if check.timeout_ms == 0 {
            check.timeout_ms = DEFAULT_TIMEOUT_MS;
        }
    }
    let auto_run = auto_run.unwrap_or_default();
    let done_gate = done_gate.unwrap_or(false);
    let file = ChecksFile {
        version: 1,
        checks: checks.clone(),
        auto_run: auto_run.clone(),
        done_gate,
    };
    let json = serde_json::to_vec_pretty(&file).map_err(|e| format!("无法序列化检查配置: {e}"))?;
    let target = dir.join("checks.json");
    let tmp = dir.join(format!(".checks.tmp-{}", std::process::id()));
    fs::write(&tmp, json).map_err(|e| format!("无法写入检查配置: {e}"))?;
    fs::rename(&tmp, &target).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("无法替换检查配置: {e}")
    })?;
    Ok(ChecksPayload {
        configured: true,
        checks,
        auto_run,
        done_gate,
    })
}

fn truncate_output(raw: String) -> (String, bool) {
    if raw.len() <= MAX_OUTPUT_BYTES {
        return (raw, false);
    }
    let half = MAX_OUTPUT_BYTES / 2;
    let mut start = half;
    while start > 0 && !raw.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = raw.len() - half;
    while end < raw.len() && !raw.is_char_boundary(end) {
        end += 1;
    }
    (
        format!(
            "{}\n…（输出过长，已省略中间部分）…\n{}",
            &raw[..start],
            &raw[end..]
        ),
        true,
    )
}

async fn run_one(root: PathBuf, spec: CheckSpec) -> CheckResult {
    let started = Instant::now();
    let timeout_ms = spec.timeout_ms.clamp(5_000, 1_800_000);
    let mut command = if cfg!(windows) {
        let mut cmd = tokio::process::Command::new("cmd");
        cmd.arg("/C").arg(&spec.command);
        cmd
    } else {
        let shell = std::env::var("SHELL")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "/bin/sh".to_string());
        let mut cmd = tokio::process::Command::new(shell);
        cmd.arg("-lc").arg(&spec.command);
        cmd
    };
    command
        .current_dir(&root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let result = timeout(Duration::from_millis(timeout_ms), command.output()).await;
    let duration_ms = started.elapsed().as_millis() as u64;
    match result {
        Err(_) => CheckResult {
            id: spec.id,
            name: spec.name,
            command: spec.command,
            status: "timeout".to_string(),
            exit_code: None,
            duration_ms,
            output: format!("检查超时（{} ms）", timeout_ms),
            truncated: false,
        },
        Ok(Err(error)) => CheckResult {
            id: spec.id,
            name: spec.name,
            command: spec.command,
            status: "error".to_string(),
            exit_code: None,
            duration_ms,
            output: format!("无法启动检查: {error}"),
            truncated: false,
        },
        Ok(Ok(output)) => {
            let mut text = String::new();
            text.push_str(&String::from_utf8_lossy(&output.stdout));
            if !output.stderr.is_empty() {
                if !text.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                }
                text.push_str(&String::from_utf8_lossy(&output.stderr));
            }
            let (text, truncated) = truncate_output(text);
            CheckResult {
                id: spec.id,
                name: spec.name,
                command: spec.command,
                status: if output.status.success() {
                    "passed".to_string()
                } else {
                    "failed".to_string()
                },
                exit_code: output.status.code(),
                duration_ms,
                output: text,
                truncated,
            }
        }
    }
}

#[tauri::command]
pub async fn checks_run(root: String, checks: Vec<CheckSpec>) -> Result<Vec<CheckResult>, String> {
    let root = resolve_root(&root)?;
    if checks.is_empty() {
        return Ok(Vec::new());
    }
    if checks.len() > 8 {
        return Err("一次最多运行 8 个检查".to_string());
    }
    let futures = checks.into_iter().map(|spec| run_one(root.clone(), spec));
    Ok(join_all(futures).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_detection_prefers_pnpm() {
        let root = std::env::temp_dir().join(format!("mina-checks-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("pnpm-lock.yaml"), "").unwrap();
        assert_eq!(detect_package_manager(&root), "pnpm");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn truncates_long_output() {
        let raw = "a".repeat(MAX_OUTPUT_BYTES + 100);
        let (text, truncated) = truncate_output(raw);
        assert!(truncated);
        assert!(text.len() < MAX_OUTPUT_BYTES + 100);
    }
}

#[cfg(test)]
mod save_tests {
    use super::*;

    #[test]
    fn saves_and_reads_project_checks() {
        let root = std::env::temp_dir().join(format!("mina-checks-save-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let checks = vec![CheckSpec {
            id: "test".into(),
            name: "测试".into(),
            command: "npm test".into(),
            timeout_ms: 1000,
        }];
        let payload = checks_save(
            root.to_string_lossy().into_owned(),
            checks,
            Some(vec!["test".into()]),
            Some(true),
        )
        .unwrap();
        assert!(payload.configured);
        assert!(root.join(".mina").join("checks.json").is_file());
        let read = checks_get(root.to_string_lossy().into_owned()).unwrap();
        assert_eq!(read.checks.len(), 1);
        assert_eq!(read.auto_run, vec!["test".to_string()]);
        assert!(read.done_gate);
        let _ = fs::remove_dir_all(&root);
    }
}
