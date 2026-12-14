//! Probe OpenAI-compatible model services and safely merge them into
//! Pi's `~/.pi/agent/models.json` (respecting `PI_CODING_AGENT_DIR`).
//!
//! Only providers listed in `.mina-managed-providers.json` are owned by mina;
//! any manual entries in `models.json` are preserved untouched.

use futures_util::future::join_all;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

const DEFAULT_SCHEMA_URL: &str = "https://pi.dev/schemas/models.schema.json";
const MANAGED_MANIFEST_FILE: &str = ".mina-managed-providers.json";
const PROBE_TIMEOUT: Duration = Duration::from_millis(3500);

fn is_loopback_url(url: &str) -> bool {
    let trimmed = url.trim();
    let without_scheme = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .unwrap_or(trimmed);
    let authority = without_scheme.split('/').next().unwrap_or("");
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = if let Some(rest) = host_port.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    matches!(
        host.to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "::1"
    )
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackendConfig {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub api_key: Option<String>,
    pub headers: Option<HashMap<String, String>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackendSyncStatus {
    pub id: String,
    pub provider_key: Option<String>,
    pub reachable: bool,
    pub model_count: usize,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncBackendsResult {
    pub changed: bool,
    pub models_path: String,
    pub statuses: Vec<BackendSyncStatus>,
}

/// Normalize an OpenAI-compatible base URL so it always ends in `/v1` without
/// duplicating `/v1`.
pub fn normalize_v1_base(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.len() >= 3 && trimmed[trimmed.len() - 3..].eq_ignore_ascii_case("/v1") {
        // Return with canonical `/v1` suffix when case matches or preserve existing `/v1`.
        return trimmed.to_string();
    }
    format!("{trimmed}/v1")
}

fn agent_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("PI_CODING_AGENT_DIR") {
        let s = dir.to_string_lossy();
        if !s.trim().is_empty() {
            return Some(PathBuf::from(dir));
        }
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)?;
    Some(home.join(".pi").join("agent"))
}

fn slugify(input: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

fn build_probe_client(cfg: &BackendConfig) -> Result<reqwest::Client, String> {
    let mut headers = reqwest::header::HeaderMap::new();
    if let Some(key) = cfg.api_key.as_deref().filter(|k| !k.trim().is_empty()) {
        let value = reqwest::header::HeaderValue::from_str(&format!("Bearer {}", key.trim()))
            .map_err(|e| format!("invalid api key: {e}"))?;
        headers.insert(reqwest::header::AUTHORIZATION, value);
    }
    if let Some(extra) = &cfg.headers {
        for (k, v) in extra {
            let name = reqwest::header::HeaderName::from_bytes(k.as_bytes())
                .map_err(|e| format!("invalid header name '{k}': {e}"))?;
            let value = reqwest::header::HeaderValue::from_str(v)
                .map_err(|e| format!("invalid header value for '{k}': {e}"))?;
            headers.insert(name, value);
        }
    }
    let mut builder = reqwest::Client::builder()
        .timeout(PROBE_TIMEOUT)
        .default_headers(headers);
    if is_loopback_url(&cfg.base_url) {
        builder = builder.no_proxy();
    }
    builder
        .build()
        .map_err(|e| format!("failed to build http client: {e}"))
}

fn parse_model_ids(parsed: &Value) -> Option<Vec<String>> {
    let items: &Vec<Value> = if let Some(arr) = parsed.get("data").and_then(Value::as_array) {
        arr
    } else if let Some(arr) = parsed.as_array() {
        arr
    } else {
        parsed.get("models").and_then(Value::as_array)?
    };

    let mut seen = HashSet::new();
    let mut ids = Vec::new();
    for item in items {
        let raw_id = item
            .get("id")
            .and_then(Value::as_str)
            .or_else(|| item.get("name").and_then(Value::as_str))
            .or_else(|| item.as_str());
        let Some(id) = raw_id else {
            continue;
        };
        let id = id.trim();
        if id.is_empty() || !seen.insert(id.to_string()) {
            continue;
        }
        ids.push(id.to_string());
    }
    Some(ids)
}

async fn fetch_model_ids(client: &reqwest::Client, url: &str) -> Result<Vec<String>, String> {
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("无法连接 {url}: {e}"))?;
    let status = resp.status();
    let text = resp
        .text()
        .await
        .map_err(|e| format!("读取响应失败: {e}"))?;
    if !status.is_success() {
        return Err(format!("服务返回 {status}"));
    }
    let parsed: Value =
        serde_json::from_str(&text).map_err(|e| format!("解析模型列表失败: {e}"))?;
    parse_model_ids(&parsed).ok_or_else(|| "响应缺少模型列表".to_string())
}

async fn probe_backend_models(cfg: &BackendConfig) -> Result<Vec<String>, String> {
    let v1_base = normalize_v1_base(&cfg.base_url);
    if v1_base.is_empty() {
        return Err("Base URL 不能为空".to_string());
    }
    let client = build_probe_client(cfg)?;
    let url = format!("{v1_base}/models");
    let primary = fetch_model_ids(&client, &url).await;
    if let Ok(ref ids) = primary
        && !ids.is_empty()
    {
        return primary;
    }

    let trimmed = cfg.base_url.trim().trim_end_matches('/');
    if !trimmed.ends_with("/api/tags") {
        let origin =
            if trimmed.len() >= 3 && trimmed[trimmed.len() - 3..].eq_ignore_ascii_case("/v1") {
                &trimmed[..trimmed.len() - 3]
            } else {
                trimmed
            };
        if !origin.is_empty() {
            let tags_url = format!("{origin}/api/tags");
            if let Ok(ids) = fetch_model_ids(&client, &tags_url).await
                && !ids.is_empty()
            {
                return Ok(ids);
            }
        }
    }

    primary
}

fn read_managed_manifest(manifest_path: &Path) -> Vec<String> {
    let Ok(raw) = fs::read_to_string(manifest_path) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<String>>(&raw).unwrap_or_default()
}

fn write_atomic(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("创建目录 {} 失败: {e}", parent.display()))?;
    }
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp_path = path.with_file_name(format!(".{file_name}.tmp-{}", std::process::id()));
    fs::write(&tmp_path, content)
        .map_err(|e| format!("写入临时文件 {} 失败: {e}", tmp_path.display()))?;
    fs::rename(&tmp_path, path).map_err(|e| format!("保存文件 {} 失败: {e}", path.display()))?;
    Ok(())
}

fn allocate_provider_key(
    cfg: &BackendConfig,
    existing_providers: &Map<String, Value>,
    taken_in_sync: &HashSet<String>,
) -> String {
    let name_slug = slugify(&cfg.name);
    let id_slug = slugify(&cfg.id);
    let base_candidate = if !name_slug.is_empty() {
        name_slug.clone()
    } else if !id_slug.is_empty() {
        format!("mina-{id_slug}")
    } else {
        "mina-local".to_string()
    };

    if !existing_providers.contains_key(&base_candidate) && !taken_in_sync.contains(&base_candidate)
    {
        return base_candidate;
    }

    let prefixed = if base_candidate.starts_with("mina-") {
        base_candidate
    } else {
        format!("mina-{base_candidate}")
    };
    if !existing_providers.contains_key(&prefixed) && !taken_in_sync.contains(&prefixed) {
        return prefixed;
    }

    let mut suffix = 2usize;
    loop {
        let candidate = format!("{prefixed}-{suffix}");
        if !existing_providers.contains_key(&candidate) && !taken_in_sync.contains(&candidate) {
            return candidate;
        }
        suffix += 1;
    }
}

struct ProbedBackend<'a> {
    cfg: &'a BackendConfig,
    models: Result<Vec<String>, String>,
}

fn merge_into_agent_dir(
    agent_dir: &Path,
    probed: &[ProbedBackend<'_>],
) -> Result<SyncBackendsResult, String> {
    let models_path = agent_dir.join("models.json");
    let manifest_path = agent_dir.join(MANAGED_MANIFEST_FILE);

    let prev_models_raw = fs::read_to_string(&models_path).ok();
    let models_existed = prev_models_raw.is_some();

    let mut root_obj: Map<String, Value> = match prev_models_raw.as_deref() {
        Some(raw) if !raw.trim().is_empty() => match serde_json::from_str::<Value>(raw) {
            Ok(Value::Object(map)) => map,
            _ => {
                return Err(format!(
                    "无法解析现有 {}，请检查 JSON 语法",
                    models_path.display()
                ));
            }
        },
        _ => {
            let mut map = Map::new();
            map.insert("$schema".to_string(), json!(DEFAULT_SCHEMA_URL));
            map.insert("providers".to_string(), json!({}));
            map
        }
    };

    if !root_obj.contains_key("$schema") {
        root_obj.insert("$schema".to_string(), json!(DEFAULT_SCHEMA_URL));
    }

    let mut providers_map: Map<String, Value> = match root_obj.remove("providers") {
        Some(Value::Object(map)) => map,
        Some(Value::Null) | None => Map::new(),
        Some(_) => {
            return Err(format!(
                "{} 中的 providers 必须是 JSON 对象",
                models_path.display()
            ));
        }
    };

    let prev_managed = read_managed_manifest(&manifest_path);
    let mut removed_stale = false;
    for key in &prev_managed {
        if providers_map.remove(key).is_some() {
            removed_stale = true;
        }
    }

    let mut new_managed: Vec<String> = Vec::new();
    let mut taken: HashSet<String> = HashSet::new();
    let mut statuses: Vec<BackendSyncStatus> = Vec::with_capacity(probed.len());

    for item in probed {
        match &item.models {
            Ok(model_ids) if !model_ids.is_empty() => {
                let provider_key = allocate_provider_key(item.cfg, &providers_map, &taken);
                taken.insert(provider_key.clone());
                new_managed.push(provider_key.clone());

                let v1_base = normalize_v1_base(&item.cfg.base_url);
                let api_key = item
                    .cfg
                    .api_key
                    .as_deref()
                    .map(str::trim)
                    .filter(|k| !k.is_empty())
                    .unwrap_or("local");

                let models_json: Vec<Value> = model_ids
                    .iter()
                    .map(|id| json!({ "id": id, "name": id }))
                    .collect();

                let mut entry = Map::new();
                entry.insert("baseUrl".to_string(), json!(v1_base));
                entry.insert("api".to_string(), json!("openai-completions"));
                entry.insert("apiKey".to_string(), json!(api_key));
                entry.insert(
                    "compat".to_string(),
                    json!({
                        "supportsDeveloperRole": false,
                        "supportsStrictMode": false,
                        "supportsStore": false,
                        "maxTokensField": "max_tokens"
                    }),
                );
                if let Some(headers) = item.cfg.headers.as_ref().filter(|h| !h.is_empty()) {
                    entry.insert("headers".to_string(), json!(headers));
                }
                entry.insert("models".to_string(), Value::Array(models_json));

                providers_map.insert(provider_key.clone(), Value::Object(entry));

                statuses.push(BackendSyncStatus {
                    id: item.cfg.id.clone(),
                    provider_key: Some(provider_key),
                    reachable: true,
                    model_count: model_ids.len(),
                    error: None,
                });
            }
            Ok(_) => {
                statuses.push(BackendSyncStatus {
                    id: item.cfg.id.clone(),
                    provider_key: None,
                    reachable: true,
                    model_count: 0,
                    error: Some("服务已响应但未返回任何模型".to_string()),
                });
            }
            Err(err) => {
                statuses.push(BackendSyncStatus {
                    id: item.cfg.id.clone(),
                    provider_key: None,
                    reachable: false,
                    model_count: 0,
                    error: Some(err.clone()),
                });
            }
        }
    }

    root_obj.insert("providers".to_string(), Value::Object(providers_map));

    let next_models_raw = format!(
        "{}\n",
        serde_json::to_string_pretty(&Value::Object(root_obj))
            .map_err(|e| format!("序列化 models.json 失败: {e}"))?
    );

    let changed = if !models_existed && new_managed.is_empty() {
        false
    } else {
        prev_models_raw.as_deref() != Some(next_models_raw.as_str())
    };

    if changed || removed_stale {
        if models_existed || !new_managed.is_empty() {
            write_atomic(&models_path, &next_models_raw)?;
        }
        if !new_managed.is_empty() || manifest_path.exists() {
            let manifest_raw = format!(
                "{}\n",
                serde_json::to_string_pretty(&new_managed)
                    .map_err(|e| format!("序列化 managed manifest 失败: {e}"))?
            );
            write_atomic(&manifest_path, &manifest_raw)?;
        }
    }

    Ok(SyncBackendsResult {
        changed,
        models_path: models_path.to_string_lossy().into_owned(),
        statuses,
    })
}

/// Probe all configured OpenAI-compatible backends concurrently and merge their
/// live models into `~/.pi/agent/models.json`.
#[tauri::command]
pub async fn sync_pi_backends(backends: Vec<BackendConfig>) -> Result<SyncBackendsResult, String> {
    let dir = agent_dir().ok_or_else(|| "无法定位 Pi 配置目录（未找到主目录）".to_string())?;

    let futures = backends.iter().map(|cfg| async move {
        let models = probe_backend_models(cfg).await;
        ProbedBackend { cfg, models }
    });
    let probed = join_all(futures).await;

    merge_into_agent_dir(&dir, &probed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "mina-pi-models-test-{label}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn normalizes_v1_base_urls() {
        assert_eq!(
            normalize_v1_base("http://127.0.0.1:1234"),
            "http://127.0.0.1:1234/v1"
        );
        assert_eq!(
            normalize_v1_base("http://127.0.0.1:1234/"),
            "http://127.0.0.1:1234/v1"
        );
        assert_eq!(
            normalize_v1_base("http://127.0.0.1:1234/v1"),
            "http://127.0.0.1:1234/v1"
        );
        assert_eq!(
            normalize_v1_base("http://127.0.0.1:1234/v1/"),
            "http://127.0.0.1:1234/v1"
        );
        assert_eq!(
            normalize_v1_base("  https://api.example.com/proxy/v1/  "),
            "https://api.example.com/proxy/v1"
        );
    }

    #[test]
    fn preserves_manual_providers_and_cleans_stale_managed() {
        let dir = temp_dir("merge");
        let models_path = dir.join("models.json");
        fs::write(
            &models_path,
            r#"{
  "$schema": "https://pi.dev/schemas/models.schema.json",
  "providers": {
    "ollama": {
      "baseUrl": "http://localhost:11434/v1",
      "api": "openai-completions",
      "apiKey": "manual-key",
      "models": [{ "id": "manual-model" }]
    }
  }
}
"#,
        )
        .unwrap();

        let b1 = BackendConfig {
            id: "default-2".into(),
            name: "Ollama".into(),
            base_url: "http://127.0.0.1:11434".into(),
            api_key: None,
            headers: None,
        };
        let b2 = BackendConfig {
            id: "default-1".into(),
            name: "LM Studio".into(),
            base_url: "http://127.0.0.1:1234/v1".into(),
            api_key: Some("secret".into()),
            headers: None,
        };

        let first = merge_into_agent_dir(
            &dir,
            &[
                ProbedBackend {
                    cfg: &b1,
                    models: Ok(vec!["qwen3:8b".into()]),
                },
                ProbedBackend {
                    cfg: &b2,
                    models: Ok(vec!["llama-3.2".into()]),
                },
            ],
        )
        .unwrap();

        assert!(first.changed);
        assert_eq!(
            first.statuses[0].provider_key.as_deref(),
            Some("mina-ollama")
        );
        assert_eq!(first.statuses[1].provider_key.as_deref(), Some("lm-studio"));

        let saved: Value =
            serde_json::from_str(&fs::read_to_string(&models_path).unwrap()).unwrap();
        assert_eq!(saved["providers"]["ollama"]["apiKey"], "manual-key");
        assert_eq!(
            saved["providers"]["mina-ollama"]["models"][0]["id"],
            "qwen3:8b"
        );
        assert_eq!(saved["providers"]["lm-studio"]["apiKey"], "secret");

        // Second sync with LM Studio offline removes lm-studio, keeps manual ollama
        let second = merge_into_agent_dir(
            &dir,
            &[
                ProbedBackend {
                    cfg: &b1,
                    models: Ok(vec!["qwen3:8b".into()]),
                },
                ProbedBackend {
                    cfg: &b2,
                    models: Err("offline".into()),
                },
            ],
        )
        .unwrap();

        assert!(second.changed);
        let saved2: Value =
            serde_json::from_str(&fs::read_to_string(&models_path).unwrap()).unwrap();
        assert!(saved2["providers"].get("lm-studio").is_none());
        assert!(saved2["providers"].get("ollama").is_some());
        assert!(saved2["providers"].get("mina-ollama").is_some());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn skips_creating_models_json_when_nothing_reachable() {
        let dir = temp_dir("empty");
        let b1 = BackendConfig {
            id: "default-0".into(),
            name: "Splash".into(),
            base_url: "http://127.0.0.1:8000".into(),
            api_key: None,
            headers: None,
        };
        let res = merge_into_agent_dir(
            &dir,
            &[ProbedBackend {
                cfg: &b1,
                models: Err("connection refused".into()),
            }],
        )
        .unwrap();
        assert!(!res.changed);
        assert!(!dir.join("models.json").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn detects_loopback_urls() {
        assert!(is_loopback_url("http://127.0.0.1:8000"));
        assert!(is_loopback_url("http://localhost:11434/v1"));
        assert!(is_loopback_url("https://[::1]:1234/v1"));
        assert!(!is_loopback_url("https://api.openai.com/v1"));
        assert!(!is_loopback_url("http://192.168.1.10:8000"));
    }

    #[test]
    fn parses_openai_array_and_ollama_model_lists() {
        let openai =
            json!({ "data": [{ "id": "qwen3:8b" }, { "id": "qwen3:8b" }, { "id": "llama" }] });
        assert_eq!(
            parse_model_ids(&openai),
            Some(vec!["qwen3:8b".into(), "llama".into()])
        );

        let bare_array = json!([{ "id": "m1" }, { "id": "m2" }]);
        assert_eq!(
            parse_model_ids(&bare_array),
            Some(vec!["m1".into(), "m2".into()])
        );

        let ollama =
            json!({ "models": [{ "name": "qwen2.5-coder:7b" }, { "name": "deepseek-r1:8b" }] });
        assert_eq!(
            parse_model_ids(&ollama),
            Some(vec!["qwen2.5-coder:7b".into(), "deepseek-r1:8b".into()])
        );
    }
}
