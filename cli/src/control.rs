// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

//! Client for MINA's local control API.
//!
//! The app writes `control.json` under its support directory on every launch:
//! the loopback port, a fresh token, and the version. The CLI reads that file
//! each time it connects so an app restart (new port or token) never strands a
//! long-running `top` or an MCP session.

use std::path::PathBuf;
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Clone)]
pub struct Credentials {
    pub base_url: String,
    pub token: String,
}

#[derive(Debug, Clone)]
pub struct ApiError {
    pub status: u16,
    pub message: String,
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.status == 0 || self.message == format!("HTTP {}", self.status) {
            write!(formatter, "{}", self.message)
        } else {
            write!(formatter, "HTTP {}：{}", self.status, self.message)
        }
    }
}

impl std::error::Error for ApiError {}

#[derive(Debug, Deserialize)]
struct ControlFile {
    port: u16,
    token: String,
}

pub fn support_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("MINA_SUPPORT_DIR") {
        return PathBuf::from(dir);
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
        .join("Library/Application Support/MINA")
}

fn read_control_file() -> Option<ControlFile> {
    let path = support_dir().join("control.json");
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

/// Resolve the endpoint from `control.json`, with environment overrides so a
/// test harness (or a non-default support directory) can point elsewhere.
pub fn discover() -> Result<Credentials, String> {
    let file = read_control_file();
    let env_url = std::env::var("MINA_CONTROL_URL")
        .ok()
        .filter(|value| !value.trim().is_empty());
    let env_token = std::env::var("MINA_CONTROL_TOKEN")
        .ok()
        .filter(|value| !value.trim().is_empty());

    let base_url = env_url
        .or_else(|| file.as_ref().map(|file| format!("http://127.0.0.1:{}", file.port)))
        .ok_or_else(|| {
            format!(
                "找不到 米娜 控制接口：{} 不存在。先打开 米娜 应用，或设置 MINA_CONTROL_URL/MINA_CONTROL_TOKEN。",
                support_dir().join("control.json").display()
            )
        })?;
    let token = env_token
        .or_else(|| file.as_ref().map(|file| file.token.clone()))
        .ok_or_else(|| {
            "control.json 里没有 token；请重启 米娜，或设置 MINA_CONTROL_TOKEN。".to_string()
        })?;

    Ok(Credentials {
        base_url: base_url.trim_end_matches('/').to_string(),
        token,
    })
}

pub struct Client {
    agent: ureq::Agent,
    creds: Credentials,
}

impl Client {
    pub fn discover() -> Result<Self, String> {
        Ok(Self::new(discover()?))
    }

    pub fn new(creds: Credentials) -> Self {
        let config = ureq::Agent::config_builder()
            // The overview's requests are small; a stalled app should surface
            // as an error in the footer, not freeze the dashboard.
            .timeout_global(Some(Duration::from_secs(8)))
            // Read the JSON error body rather than ureq's status error.
            .http_status_as_error(false)
            .build();
        Self {
            agent: config.into(),
            creds,
        }
    }

    pub fn base_url(&self) -> &str {
        &self.creds.base_url
    }

    pub fn get(&self, path: &str) -> Result<Value, ApiError> {
        self.request(false, path, None)
    }

    pub fn post(&self, path: &str, body: &Value) -> Result<Value, ApiError> {
        self.request(true, path, Some(body))
    }

    fn request(&self, post: bool, path: &str, body: Option<&Value>) -> Result<Value, ApiError> {
        let url = format!("{}{}", self.creds.base_url, path);
        let auth = format!("Bearer {}", self.creds.token);
        let response = if post {
            let body = body.cloned().unwrap_or(Value::Null);
            self.agent
                .post(&url)
                .header("Authorization", auth)
                .send_json(body)
        } else {
            self.agent.get(&url).header("Authorization", auth).call()
        };
        let response = match response {
            Ok(response) => response,
            Err(error) => {
                return Err(ApiError {
                    status: 0,
                    message: error.to_string(),
                })
            }
        };
        let status = response.status().as_u16();
        let text = response
            .into_body()
            .read_to_string()
            .map_err(|error| ApiError {
                status,
                message: error.to_string(),
            })?;
        if status >= 400 {
            return Err(ApiError {
                status,
                message: message_from_body(&text, status),
            });
        }
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&text).map_err(|error| ApiError {
            status,
            message: format!("响应不是 JSON：{error}"),
        })
    }
}

fn message_from_body(text: &str, status: u16) -> String {
    let message = serde_json::from_str::<Value>(text)
        .ok()
        .and_then(|value| {
            value
                .pointer("/error/message")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| text.trim().chars().take(240).collect::<String>());
    if message.is_empty() {
        format!("HTTP {status}")
    } else {
        message
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_body_message_wins() {
        let text = r#"{"ok":false,"error":{"code":"unauthorized","message":"控制令牌无效"}}"#;
        assert_eq!(message_from_body(text, 401), "控制令牌无效");
    }

    #[test]
    fn plain_error_body_is_kept() {
        assert_eq!(message_from_body("boom", 500), "boom");
        assert_eq!(message_from_body("", 502), "HTTP 502");
    }
}
