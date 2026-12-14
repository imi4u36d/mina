//! Read and write Pi MCP configuration files without reimplementing MCP.
//!
//! Editing is intentionally raw JSON: Pi owns schema validation, OAuth, and
//! tool exposure. Mina provides a safe path to the two config locations and
//! lets the user restart the engine to apply changes.

use serde::Serialize;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpConfigPayload {
    pub user_path: String,
    pub project_path: String,
    pub user: Value,
    pub project: Value,
    pub project_exists: bool,
}

fn home_dir() -> Result<PathBuf, String> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
        .ok_or_else(|| "无法定位用户主目录".to_string())
}

fn user_config_path() -> Result<PathBuf, String> {
    Ok(home_dir()?.join(".pi").join("agent").join("mcp.json"))
}

fn project_config_path(root: &str) -> PathBuf {
    PathBuf::from(root.trim()).join(".pi").join("mcp.json")
}

fn read_config(path: &Path) -> Value {
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({ "mcpServers": {} }))
}

fn validate_config(config: &Value) -> Result<(), String> {
    if !config.is_object() {
        return Err("MCP 配置必须是 JSON 对象".to_string());
    }
    if let Some(servers) = config.get("mcpServers")
        && !servers.is_object()
    {
        return Err("mcpServers 必须是对象".to_string());
    }
    Ok(())
}

fn write_config(path: &Path, config: &Value) -> Result<(), String> {
    validate_config(config)?;
    let parent = path
        .parent()
        .ok_or_else(|| "MCP 配置路径无效".to_string())?;
    fs::create_dir_all(parent).map_err(|e| format!("无法创建配置目录: {e}"))?;
    let json =
        serde_json::to_vec_pretty(config).map_err(|e| format!("无法序列化 MCP 配置: {e}"))?;
    let tmp = parent.join(format!(".mcp.tmp-{}", std::process::id()));
    fs::write(&tmp, json).map_err(|e| format!("无法写入 MCP 配置: {e}"))?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("无法替换 MCP 配置: {e}")
    })
}

#[tauri::command]
pub fn mcp_config_get(root: String) -> Result<McpConfigPayload, String> {
    let user_path = user_config_path()?;
    let project_path = project_config_path(&root);
    let project_exists = project_path.is_file();
    Ok(McpConfigPayload {
        user: read_config(&user_path),
        project: read_config(&project_path),
        user_path: user_path.to_string_lossy().into_owned(),
        project_path: project_path.to_string_lossy().into_owned(),
        project_exists,
    })
}

#[tauri::command]
pub fn mcp_config_save(scope: String, root: String, config: Value) -> Result<(), String> {
    let path = if scope == "project" {
        let project = project_config_path(&root);
        if root.trim().is_empty() {
            return Err("未选择项目目录".to_string());
        }
        project
    } else {
        user_config_path()?
    };
    write_config(&path, &config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_server_object() {
        assert!(validate_config(&json!({ "mcpServers": {} })).is_ok());
        assert!(validate_config(&json!({ "mcpServers": [] })).is_err());
        assert!(validate_config(&json!([])).is_err());
    }
}

#[cfg(test)]
mod write_tests {
    use super::*;

    #[test]
    fn writes_and_reads_mcp_config() {
        let root = std::env::temp_dir().join(format!("mina-mcp-test-{}", std::process::id()));
        let path = root.join("mcp.json");
        let config = json!({ "mcpServers": { "demo": { "command": "echo" } } });
        write_config(&path, &config).unwrap();
        let read = read_config(&path);
        assert_eq!(read, config);
        let _ = fs::remove_dir_all(&root);
    }
}
