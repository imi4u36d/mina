//! Read-only release check against the public GitHub repository.
//!
//! Installing an update still requires the signed Tauri updater; this command
//! only removes the "go look manually" step.

use serde::Serialize;
use std::time::Duration;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseInfo {
    pub tag: String,
    pub name: String,
    pub url: String,
    pub published_at: String,
    pub body: String,
}

#[tauri::command]
pub async fn check_update() -> Result<ReleaseInfo, String> {
    let client = reqwest::Client::builder()
        .user_agent("mina-release-check")
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|e| format!("无法创建更新检查客户端: {e}"))?;
    let response = client
        .get("https://api.github.com/repos/imi4u36d/mina/releases/latest")
        .send()
        .await
        .map_err(|e| format!("检查更新失败: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("检查更新失败: HTTP {}", response.status()));
    }
    let value: serde_json::Value = response
        .json()
        .await
        .map_err(|e| format!("解析发布信息失败: {e}"))?;
    Ok(ReleaseInfo {
        tag: value
            .get("tag_name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        name: value
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        url: value
            .get("html_url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        published_at: value
            .get("published_at")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        body: value
            .get("body")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .chars()
            .take(2000)
            .collect(),
    })
}
