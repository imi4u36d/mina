// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

//! A stdio MCP server over the same control API the app exposes.
//!
//! MCP clients (Claude Code, Codex, …) start `mina mcp` and speak
//! line-delimited JSON-RPC 2.0 on stdin/stdout. Every tool maps to one control
//! route, so the app remains the only process that touches engine state.

use std::io::{BufRead, Write};

use serde_json::{json, Value};

use crate::control::Client;

const LATEST_PROTOCOL: &str = "2025-06-18";
const SUPPORTED_PROTOCOLS: [&str; 3] = ["2024-11-05", "2025-03-26", "2025-06-18"];

pub fn serve() -> Result<(), String> {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    let lines = stdin.lock().lines();
    for line in lines {
        let line = line.map_err(|error| format!("读取 stdin 失败：{error}"))?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = handle_line(&line) {
            let text =
                serde_json::to_string(&reply).map_err(|error| format!("序列化失败：{error}"))?;
            writeln!(stdout, "{text}").map_err(|error| format!("写入 stdout 失败：{error}"))?;
            stdout
                .flush()
                .map_err(|error| format!("写入 stdout 失败：{error}"))?;
        }
    }
    Ok(())
}

/// One request line in, at most one response line out. Notifications return
/// `None`, as the protocol requires.
pub fn handle_line(line: &str) -> Option<Value> {
    let message: Value = match serde_json::from_str(line) {
        Ok(value) => value,
        Err(_) => return Some(error(Value::Null, -32700, "无法解析 JSON")),
    };
    let id = message.get("id").cloned().filter(|value| !value.is_null());
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let params = message.get("params").cloned().unwrap_or(Value::Null);

    match method {
        "initialize" => {
            let requested = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("");
            let version = if SUPPORTED_PROTOCOLS.contains(&requested) {
                requested
            } else {
                LATEST_PROTOCOL
            };
            Some(result(
                id.unwrap_or(Value::Null),
                json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": {} },
                    "serverInfo": {
                        "name": "mina",
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                }),
            ))
        }
        "ping" => id.map(|id| result(id, json!({}))),
        "tools/list" => id.map(|id| result(id, json!({ "tools": tools() }))),
        "tools/call" => {
            let id = id?;
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let response = match run_tool(name, &arguments) {
                Ok(value) => tool_result(&value, false),
                Err(message) => tool_result(&Value::String(message), true),
            };
            Some(result(id, response))
        }
        _ if method.starts_with("notifications/") => None,
        _ => id.map(|id| error(id, -32601, &format!("未知方法：{method}"))),
    }
}

fn result(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn tool_result(value: &Value, is_error: bool) -> Value {
    let text = match value {
        Value::String(text) => text.clone(),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    };
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": is_error,
    })
}

fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "mina_status",
            "description": "米娜 总体状态：应用版本与运行时长、当前引擎、网关、系统内存、下载任务。只读。",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
        }),
        json!({
            "name": "mina_metrics",
            "description": "概览页的请求指标：实时 tok/s、进行中的预填充/解码、最近 100 条请求、按天用量。只读。",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
        }),
        json!({
            "name": "mina_engines",
            "description": "列出所有推理引擎的安装版本、状态、端口、模型与运行读数。只读。",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
        }),
        json!({
            "name": "mina_engine",
            "description": "控制一个引擎：start 启动、stop 停止、restart 重启、use 设为当前引擎。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "引擎 id，例如 splash / mtplx / omlx / mlx-serve" },
                    "action": { "type": "string", "enum": ["start", "stop", "restart", "use"] },
                },
                "required": ["id", "action"],
                "additionalProperties": false,
            },
        }),
        json!({
            "name": "mina_models",
            "description": "列出本地模型与目录推荐项，含引擎、路径、大小、是否已加载。只读。",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
        }),
        json!({
            "name": "mina_use_model",
            "description": "加载/切换当前对话模型；不传 engine 时按模型所在引擎自动解析。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "model": { "type": "string", "description": "模型 id，和 mina_models 返回的 id 一致" },
                    "engine": { "type": "string", "description": "可选引擎 id；模型只装在一个引擎时可省略" },
                },
                "required": ["model"],
                "additionalProperties": false,
            },
        }),
        json!({
            "name": "mina_logs",
            "description": "读取引擎或应用日志（最新 N 行）。只读。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source": { "type": "string", "enum": ["engine", "gateway", "control", "app"], "description": "默认 engine" },
                    "engine": { "type": "string", "description": "source=engine 时的引擎 id，默认 splash" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 1000, "description": "默认 100" },
                },
                "additionalProperties": false,
            },
        }),
        json!({
            "name": "mina_doctor",
            "description": "运行环境自检：支持目录、已装引擎、本地模型、API 网关。只读。",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
        }),
        json!({
            "name": "mina_gateway",
            "description": "启动或停止本机 OpenAI/Anthropic 兼容网关。",
            "inputSchema": {
                "type": "object",
                "properties": { "action": { "type": "string", "enum": ["start", "stop"] } },
                "required": ["action"],
                "additionalProperties": false,
            },
        }),
        json!({
            "name": "mina_config",
            "description": "读取设置项；带 value 时写入一项（等同于设置页里的同名项）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "key": { "type": "string", "description": "例如 gatewayPort / temperature / maxTokens；只读全部可省略" },
                    "value": { "type": "string", "description": "写入时的新值（字符串形式，如 \"0.7\"）" },
                },
                "additionalProperties": false,
            },
        }),
    ]
}

fn run_tool(name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "mina_status" => get("/v1/status"),
        "mina_metrics" => get("/v1/metrics"),
        "mina_engines" => get("/v1/engines"),
        "mina_models" => get("/v1/models"),
        "mina_doctor" => get("/v1/doctor"),
        "mina_engine" => {
            let id = slug(argument(args, "id")?, "id")?;
            let action = argument(args, "action")?;
            match action {
                "start" | "stop" | "restart" | "use" => {
                    post(&format!("/v1/engines/{id}/{action}"), &json!({}))
                }
                _ => Err(format!(
                    "action 只能是 start/stop/restart/use，收到 {action}"
                )),
            }
        }
        "mina_use_model" => {
            let model = argument(args, "model")?;
            let engine = args.get("engine").and_then(Value::as_str);
            let mut body = json!({ "model": model });
            if let Some(engine) = engine {
                body["engine"] = json!(slug(engine, "engine")?);
            }
            post("/v1/models/use", &body)
        }
        "mina_logs" => {
            let source = args
                .get("source")
                .and_then(Value::as_str)
                .unwrap_or("engine");
            if !matches!(source, "engine" | "gateway" | "control" | "app") {
                return Err(format!(
                    "source 只能是 engine/gateway/control/app，收到 {source}"
                ));
            }
            let engine = slug(
                args.get("engine")
                    .and_then(Value::as_str)
                    .unwrap_or("splash"),
                "engine",
            )?;
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(100)
                .clamp(1, 1000);
            get(&format!(
                "/v1/logs?source={source}&engine={engine}&limit={limit}"
            ))
        }
        "mina_gateway" => {
            let action = argument(args, "action")?;
            match action {
                "start" | "stop" => post(&format!("/v1/gateway/{action}"), &json!({})),
                _ => Err(format!("action 只能是 start/stop，收到 {action}")),
            }
        }
        "mina_config" => {
            if let Some(value) = args.get("value") {
                let key = argument(args, "key")?;
                let text = match value {
                    Value::String(text) => text.clone(),
                    other => other.to_string(),
                };
                post("/v1/config", &json!({ "key": key, "value": text }))
            } else {
                let config = get("/v1/config")?;
                match args.get("key").and_then(Value::as_str) {
                    Some(key) => config
                        .get("entries")
                        .and_then(Value::as_array)
                        .and_then(|entries| {
                            entries
                                .iter()
                                .find(|entry| entry.get("key").and_then(Value::as_str) == Some(key))
                                .cloned()
                        })
                        .ok_or_else(|| format!("没有这个设置项：{key}")),
                    None => Ok(config),
                }
            }
        }
        _ => Err(format!("没有这个工具：{name}")),
    }
}

fn get(path: &str) -> Result<Value, String> {
    let client = Client::discover()?;
    client.get(path).map_err(|error| error.to_string())
}

fn post(path: &str, body: &Value) -> Result<Value, String> {
    let client = Client::discover()?;
    client.post(path, body).map_err(|error| error.to_string())
}

fn argument<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("缺少参数 {key}"))
}

/// Engine ids and log sources end up in path and query segments; refuse
/// anything that could escape them.
fn slug(value: &str, label: &str) -> Result<String, String> {
    let ok = !value.is_empty()
        && value.len() <= 64
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'));
    if ok {
        Ok(value.to_string())
    } else {
        Err(format!(
            "{label} 只能包含字母、数字、点、横线与下划线：{value}"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(line: &str) -> Value {
        handle_line(line).expect("a response")
    }

    #[test]
    fn initialize_echoes_a_supported_version() {
        let reply = request(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#,
        );
        assert_eq!(reply["id"], 1);
        assert_eq!(reply["result"]["protocolVersion"], "2024-11-05");
        assert_eq!(reply["result"]["capabilities"]["tools"], json!({}));
    }

    #[test]
    fn initialize_falls_back_to_latest_for_unknown_versions() {
        let reply = request(
            r#"{"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"1999-01-01"}}"#,
        );
        assert_eq!(reply["result"]["protocolVersion"], LATEST_PROTOCOL);
    }

    #[test]
    fn tools_are_well_formed() {
        let reply = request(r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#);
        let tools = reply["result"]["tools"].as_array().expect("tools array");
        assert!(tools.len() >= 9);
        for tool in tools {
            assert!(tool["name"]
                .as_str()
                .is_some_and(|name| name.starts_with("mina_")));
            assert!(tool["description"].as_str().is_some());
            assert_eq!(tool["inputSchema"]["type"], "object");
        }
    }

    #[test]
    fn notifications_have_no_response() {
        assert!(handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).is_none());
    }

    #[test]
    fn unknown_method_is_an_error() {
        let reply = request(r#"{"jsonrpc":"2.0","id":4,"method":"resources/list"}"#);
        assert_eq!(reply["error"]["code"], -32601);
    }

    #[test]
    fn invalid_json_is_a_parse_error() {
        let reply = request("{not json");
        assert_eq!(reply["id"], Value::Null);
        assert_eq!(reply["error"]["code"], -32700);
    }

    #[test]
    fn unknown_tool_is_reported_as_tool_error() {
        let reply = request(
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"nope","arguments":{}}}"#,
        );
        assert_eq!(reply["result"]["isError"], true);
        assert!(reply["result"]["content"][0]["text"]
            .as_str()
            .is_some_and(|text| text.contains("没有这个工具")));
    }

    #[test]
    fn slugs_reject_path_escapes() {
        assert!(slug("splash", "id").is_ok());
        assert!(slug("mlx-serve", "id").is_ok());
        assert!(slug("../etc", "id").is_err());
        assert!(slug("a/b", "id").is_err());
    }
}
