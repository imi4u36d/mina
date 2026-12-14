//! Permission policy, project trust, and the local audit trail.
//!
//! The policy file is intentionally plain JSON: the bundled `mina-guard` Pi
//! extension reads the same file before every tool call, so the host UI and
//! the enforcement point never drift apart.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager};

const POLICY_VERSION: u32 = 1;
const MAX_AUDIT_ENTRIES: usize = 500;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PolicyRule {
    #[serde(default)]
    pub id: String,
    /// Tool name, or `*` for every tool.
    #[serde(default)]
    pub tool: String,
    /// Case-insensitive regular expression over the command, path, or summary.
    #[serde(default)]
    pub pattern: String,
    /// `allow`, `ask`, or `deny`.
    #[serde(default = "default_decision")]
    pub decision: String,
    /// `global`, `project`, or `session`.
    #[serde(default = "default_scope")]
    pub scope: String,
    #[serde(default)]
    pub note: String,
}

fn default_decision() -> String {
    "ask".to_string()
}

fn default_scope() -> String {
    "global".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PolicyConfig {
    #[serde(default = "policy_version")]
    pub version: u32,
    #[serde(default = "default_mode")]
    pub mode: String,
    #[serde(default)]
    pub rules: Vec<PolicyRule>,
    #[serde(default)]
    pub project_trust: HashMap<String, String>,
}

fn policy_version() -> u32 {
    POLICY_VERSION
}

fn default_mode() -> String {
    "standard".to_string()
}

impl Default for PolicyConfig {
    fn default() -> Self {
        Self {
            version: POLICY_VERSION,
            mode: default_mode(),
            rules: default_rules(),
            project_trust: HashMap::new(),
        }
    }
}

fn rule(id: &str, tool: &str, pattern: &str, decision: &str, note: &str) -> PolicyRule {
    PolicyRule {
        id: id.to_string(),
        tool: tool.to_string(),
        pattern: pattern.to_string(),
        decision: decision.to_string(),
        scope: "global".to_string(),
        note: note.to_string(),
    }
}

fn default_rules() -> Vec<PolicyRule> {
    vec![
        rule(
            "deny-rm-root",
            "bash",
            r"(^|\s)rm\s+(-[^\s]*\s+)*/(\s|$)",
            "deny",
            "拒绝删除根目录",
        ),
        rule(
            "deny-sudo",
            "bash",
            r"(^|\s)sudo(\s|$)",
            "ask",
            "sudo 需要显式确认",
        ),
        rule(
            "deny-force-push",
            "bash",
            r"git\s+push\s+.*--force",
            "ask",
            "force push 需要显式确认",
        ),
        rule(
            "deny-secrets",
            "write",
            r"(^|/)\.env($|\.)",
            "deny",
            "保护环境变量文件",
        ),
        rule(
            "deny-ssh",
            "write",
            r"(^|/)\.ssh(/|$)",
            "deny",
            "保护 SSH 配置",
        ),
        rule(
            "deny-keys",
            "read",
            r"(^|/)(id_rsa|id_ed25519|\.pem|\.p12|credentials)$",
            "deny",
            "保护密钥文件",
        ),
        rule(
            "allow-tests",
            "bash",
            r"^(npm|pnpm|yarn)\s+(run\s+)?(test|typecheck|lint)",
            "allow",
            "常规验证命令",
        ),
        rule(
            "allow-cargo-test",
            "bash",
            r"^cargo\s+(test|check|build|clippy)",
            "allow",
            "常规 Rust 验证命令",
        ),
    ]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEntry {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub timestamp: u64,
    #[serde(default)]
    pub tab_id: String,
    #[serde(default)]
    pub tool: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub level: u8,
    #[serde(default)]
    pub decision: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub note: String,
}

static POLICY_LOCK: Mutex<()> = Mutex::new(());

pub fn app_data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("无法定位应用数据目录: {e}"))?;
    fs::create_dir_all(&dir).map_err(|e| format!("无法创建应用数据目录: {e}"))?;
    Ok(dir)
}

pub fn policy_path(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app_data_dir(app)?.join("policy.json"))
}

pub fn audit_path(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app_data_dir(app)?.join("audit.jsonl"))
}

#[cfg(unix)]
fn set_private(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn set_private(_path: &Path) {}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "目标路径没有父目录".to_string())?;
    fs::create_dir_all(parent).map_err(|e| format!("无法创建目录: {e}"))?;
    let tmp = parent.join(format!(
        ".{}.tmp-{}",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("policy"),
        std::process::id()
    ));
    {
        let mut file = fs::File::create(&tmp).map_err(|e| format!("无法写入临时文件: {e}"))?;
        file.write_all(bytes)
            .map_err(|e| format!("无法写入临时文件: {e}"))?;
        file.sync_all().ok();
    }
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("无法替换策略文件: {e}")
    })?;
    set_private(path);
    Ok(())
}

fn normalize_policy(mut policy: PolicyConfig) -> PolicyConfig {
    policy.version = POLICY_VERSION;
    if !matches!(
        policy.mode.as_str(),
        "read-only" | "standard" | "auto" | "full"
    ) {
        policy.mode = default_mode();
    }
    for rule in &mut policy.rules {
        if rule.id.trim().is_empty() {
            rule.id = format!(
                "rule-{}",
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0)
            );
        }
        if rule.tool.trim().is_empty() {
            rule.tool = "*".to_string();
        }
        if !matches!(rule.decision.as_str(), "allow" | "ask" | "deny") {
            rule.decision = "ask".to_string();
        }
        if !matches!(rule.scope.as_str(), "global" | "project" | "session") {
            rule.scope = "global".to_string();
        }
    }
    policy
}

pub fn ensure_policy(app: &AppHandle) -> Result<PolicyConfig, String> {
    let path = policy_path(app)?;
    let _guard = POLICY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if !path.is_file() {
        let policy = PolicyConfig::default();
        let json =
            serde_json::to_vec_pretty(&policy).map_err(|e| format!("无法序列化默认策略: {e}"))?;
        atomic_write(&path, &json)?;
        return Ok(policy);
    }
    let raw = fs::read_to_string(&path).map_err(|e| format!("无法读取策略: {e}"))?;
    let parsed: PolicyConfig = serde_json::from_str(&raw).unwrap_or_default();
    let policy = normalize_policy(parsed);
    // Rewrite when normalization changed the file, so the extension always
    // sees a complete document.
    let json = serde_json::to_vec_pretty(&policy).map_err(|e| format!("无法序列化策略: {e}"))?;
    if raw.trim() != String::from_utf8_lossy(&json).trim() {
        atomic_write(&path, &json)?;
    }
    Ok(policy)
}

#[tauri::command]
pub fn policy_get(app: AppHandle) -> Result<PolicyConfig, String> {
    ensure_policy(&app)
}

#[tauri::command]
pub fn policy_set(app: AppHandle, policy: PolicyConfig) -> Result<PolicyConfig, String> {
    let policy = normalize_policy(policy);
    let path = policy_path(&app)?;
    let _guard = POLICY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let json = serde_json::to_vec_pretty(&policy).map_err(|e| format!("无法序列化策略: {e}"))?;
    atomic_write(&path, &json)?;
    Ok(policy)
}

#[tauri::command]
pub fn policy_audit_append(app: AppHandle, entry: AuditEntry) -> Result<(), String> {
    let path = audit_path(&app)?;
    let mut entry = entry;
    if entry.timestamp == 0 {
        entry.timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
    }
    let line = serde_json::to_string(&entry).map_err(|e| format!("无法序列化审计记录: {e}"))?;
    let _guard = POLICY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建审计目录: {e}"))?;
    }
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| format!("无法打开审计日志: {e}"))?;
    writeln!(file, "{line}").map_err(|e| format!("无法写入审计日志: {e}"))?;
    set_private(&path);
    Ok(())
}

#[tauri::command]
pub fn policy_audit_list(app: AppHandle, limit: Option<usize>) -> Result<Vec<AuditEntry>, String> {
    let path = audit_path(&app)?;
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let raw = fs::read_to_string(&path).map_err(|e| format!("无法读取审计日志: {e}"))?;
    let mut entries: Vec<AuditEntry> = raw
        .lines()
        .filter_map(|line| serde_json::from_str::<AuditEntry>(line).ok())
        .collect();
    let cap = limit.unwrap_or(MAX_AUDIT_ENTRIES).clamp(1, 2000);
    if entries.len() > cap {
        entries = entries.split_off(entries.len() - cap);
    }
    entries.reverse();
    Ok(entries)
}

#[tauri::command]
pub fn policy_audit_clear(app: AppHandle) -> Result<(), String> {
    let path = audit_path(&app)?;
    let _guard = POLICY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if path.is_file() {
        fs::remove_file(&path).map_err(|e| format!("无法清空审计日志: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_policy_is_valid() {
        let policy = PolicyConfig::default();
        assert_eq!(policy.version, POLICY_VERSION);
        assert_eq!(policy.mode, "standard");
        assert!(!policy.rules.is_empty());
    }

    #[test]
    fn unknown_mode_is_normalized() {
        let policy = normalize_policy(PolicyConfig {
            mode: "wat".into(),
            ..PolicyConfig::default()
        });
        assert_eq!(policy.mode, "standard");
    }

    #[test]
    fn invalid_decisions_are_normalized() {
        let mut policy = PolicyConfig::default();
        policy.rules[0].decision = "maybe".into();
        policy.rules[0].scope = "elsewhere".into();
        let policy = normalize_policy(policy);
        assert_eq!(policy.rules[0].decision, "ask");
        assert_eq!(policy.rules[0].scope, "global");
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PolicyPaths {
    pub data_dir: String,
    pub policy: String,
    pub audit: String,
    pub checkpoints: String,
}

#[tauri::command]
pub fn policy_paths(app: AppHandle) -> Result<PolicyPaths, String> {
    let data_dir = app_data_dir(&app)?;
    Ok(PolicyPaths {
        checkpoints: data_dir.join("checkpoints").to_string_lossy().into_owned(),
        policy: policy_path(&app)?.to_string_lossy().into_owned(),
        audit: audit_path(&app)?.to_string_lossy().into_owned(),
        data_dir: data_dir.to_string_lossy().into_owned(),
    })
}
