// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

//! oMLX's per-model settings, read and written through its own admin API.
//!
//! oMLX persists these in `~/.omlx/model_settings.json` and ships a web UI that
//! edits the same file. MINA reads and writes that file's owner rather than
//! keeping a second copy: a user who changes a setting in oMLX's own UI must see
//! it here, and a user who changes it here must see it there. Storing a parallel
//! copy would let the two drift, and once they drift there is no way to tell
//! which one is right.
//!
//! `PUT /admin/api/models/{id}/settings` takes a partial update: the upstream
//! request model uses `model_fields_set` to tell "field absent" (leave it) from
//! "field sent as null" (reset to the default). So a patch here sends only the
//! fields the user actually changed.

use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use crate::state::AppState;

/// One oMLX model with the settings MINA's model page shows.
///
/// oMLX's `GET /admin/api/models` returns far more than this — residency
/// ceilings, cluster state, benchmark compatibility rows. Only what a
/// single-model MINA can act on is carried across.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OmlxModelSettings {
    pub id: String,
    pub display_name: Option<String>,
    pub model_type: Option<String>,
    pub loaded: bool,
    /// The model's own defaults, which the UI shows beside a field the user has
    /// not set so "unset" is distinguishable from "set to the default".
    pub thinking_default: Option<bool>,
    pub preserve_thinking_default: Option<bool>,
    pub reasoning_efforts: Vec<String>,
    pub context_length: Option<u64>,
    /// Whether the model can use the speculative-decode settings at all, and
    /// why not when it cannot. oMLX computes this; guessing it here would show
    /// switches that the engine refuses at load time.
    pub dflash_compatible: bool,
    pub dflash_compatibility_reason: Option<String>,
    pub mtp_compatible: bool,
    pub mtp_compatibility_reason: Option<String>,
    /// Every per-model setting as oMLX stores it. The UI renders the fields it
    /// knows and ignores the rest, so an upstream addition shows up as an
    /// unknown key rather than a failed decode.
    pub settings: Value,
}

/// What a settings change did. oMLX applies most fields to a loaded model at
/// once, but the ones baked in at engine construction time (the speculative
/// settings, `trust_remote_code`, `index_cache_freq`, the model type) need the
/// model unloaded and loaded again — and a busy engine defers that unload.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OmlxSettingsResult {
    pub settings: Value,
    /// Whether the change needs the model reloaded to take effect.
    pub requires_reload: bool,
    /// Whether oMLX actually unloaded it.
    pub auto_unloaded: bool,
    /// Whether it reloaded afterwards because the model was resident.
    pub auto_reloaded: bool,
    /// Whether a reload was deferred because the engine was busy. When this is
    /// set the settings are saved but the running model still uses the old
    /// ones, which the UI must say.
    pub reload_deferred: bool,
}

impl OmlxSettingsResult {
    /// A line for the log, and the honest summary for the UI: saving is not the
    /// same as taking effect.
    pub fn summary(&self) -> String {
        match (self.requires_reload, self.reload_deferred) {
            (false, _) => "设置已生效".to_string(),
            (true, false) if self.auto_reloaded => "设置已保存，模型已按新参数重新加载".to_string(),
            (true, false) => "设置已保存，模型已卸载，下次使用时按新参数加载".to_string(),
            (true, true) => "设置已保存，但引擎正在忙，仍在使用旧参数".to_string(),
        }
    }
}

/// Read every installed model's settings.
pub async fn models(state: &AppState, port: u16) -> Result<Vec<OmlxModelSettings>, String> {
    let url = format!("http://127.0.0.1:{port}/admin/api/models");
    let value = get(state, &url).await?;
    let rows = value
        .get("models")
        .and_then(Value::as_array)
        .ok_or_else(|| "oMLX 没有返回模型列表".to_string())?;
    Ok(rows.iter().filter_map(row).collect())
}

fn row(value: &Value) -> Option<OmlxModelSettings> {
    let id = value.get("id")?.as_str()?.to_string();
    let efforts = value
        .get("reasoning_efforts")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    Some(OmlxModelSettings {
        id,
        display_name: text(value, "display_name"),
        model_type: text(value, "model_type"),
        loaded: value
            .get("loaded")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        thinking_default: value.get("thinking_default").and_then(Value::as_bool),
        preserve_thinking_default: value
            .get("preserve_thinking_default")
            .and_then(Value::as_bool),
        reasoning_efforts: efforts,
        context_length: value.get("model_context_length").and_then(Value::as_u64),
        dflash_compatible: value
            .get("dflash_compatible")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        dflash_compatibility_reason: text(value, "dflash_compatibility_reason"),
        mtp_compatible: value
            .get("mtp_compatible")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        mtp_compatibility_reason: text(value, "mtp_compatibility_reason"),
        settings: value.get("settings").cloned().unwrap_or(Value::Null),
    })
}

/// Write a partial update. `patch` holds only the fields the user changed;
/// anything absent is left as oMLX has it.
pub async fn update(
    state: &AppState,
    port: u16,
    model: &str,
    patch: &Value,
) -> Result<OmlxSettingsResult, String> {
    if patch.as_object().map(|map| map.is_empty()).unwrap_or(true) {
        return Err("没有要保存的设置".into());
    }
    let url = format!(
        "http://127.0.0.1:{}/admin/api/models/{}/settings",
        port,
        encode(model)
    );
    let mut request = state
        .http
        .put(url)
        .json(patch)
        .timeout(Duration::from_secs(30));
    if let Some(key) = api_key(state) {
        request = request.header("Authorization", format!("Bearer {key}"));
    }
    let response = request.send().await.map_err(|error| error.to_string())?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(format!(
            "保存设置失败，HTTP {}：{}",
            status.as_u16(),
            body.chars().take(300).collect::<String>()
        ));
    }
    let value: Value = response
        .json()
        .await
        .map_err(|error| format!("解析 oMLX 响应失败：{error}"))?;
    Ok(OmlxSettingsResult {
        settings: value.get("settings").cloned().unwrap_or(Value::Null),
        requires_reload: flag(&value, "requires_reload"),
        auto_unloaded: flag(&value, "auto_unloaded"),
        auto_reloaded: flag(&value, "auto_reloaded"),
        reload_deferred: flag(&value, "reload_deferred"),
    })
}

/// Reset every setting of a model to the value it starts with.
pub async fn reset(state: &AppState, port: u16, model: &str) -> Result<OmlxSettingsResult, String> {
    let url = format!(
        "http://127.0.0.1:{}/admin/api/models/{}/settings/reset",
        port,
        encode(model)
    );
    let mut request = state.http.post(url).timeout(Duration::from_secs(30));
    if let Some(key) = api_key(state) {
        request = request.header("Authorization", format!("Bearer {key}"));
    }
    let response = request.send().await.map_err(|error| error.to_string())?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(format!(
            "恢复默认失败，HTTP {}：{}",
            status.as_u16(),
            body.chars().take(300).collect::<String>()
        ));
    }
    let value: Value = response
        .json()
        .await
        .map_err(|error| format!("解析 oMLX 响应失败：{error}"))?;
    Ok(OmlxSettingsResult {
        settings: value.get("settings").cloned().unwrap_or(Value::Null),
        requires_reload: flag(&value, "requires_reload"),
        auto_unloaded: flag(&value, "auto_unloaded"),
        auto_reloaded: flag(&value, "auto_reloaded"),
        reload_deferred: flag(&value, "reload_deferred"),
    })
}

async fn get(state: &AppState, url: &str) -> Result<Value, String> {
    let mut request = state.http.get(url).timeout(Duration::from_secs(15));
    if let Some(key) = api_key(state) {
        request = request.header("Authorization", format!("Bearer {key}"));
    }
    let response = request.send().await.map_err(|error| error.to_string())?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(format!(
            "读取 oMLX 设置失败，HTTP {}：{}",
            status.as_u16(),
            body.chars().take(300).collect::<String>()
        ));
    }
    response
        .json()
        .await
        .map_err(|error| format!("解析 oMLX 响应失败：{error}"))
}

fn text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn encode(model: &str) -> String {
    percent_encoding::utf8_percent_encode(model, percent_encoding::NON_ALPHANUMERIC).to_string()
}

/// The admin API accepts the main oMLX key as a bearer token. `skip_api_key_verification`
/// defaults to off, so a loopback bind is not automatically exempt: read the key
/// and send it when there is one.
fn api_key(state: &AppState) -> Option<String> {
    let text =
        std::fs::read_to_string(state.paths.home.join(".omlx").join("settings.json")).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    value
        .get("auth")
        .and_then(|auth| auth.get("api_key"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_model_row_keeps_only_what_mina_acts_on() {
        let value = json!({
            "id": "Qwen3-8B-4bit",
            "display_name": "Qwen3 8B",
            "model_type": "llm",
            "loaded": true,
            "thinking_default": true,
            "preserve_thinking_default": null,
            "reasoning_efforts": ["low", "high"],
            "model_context_length": 32768,
            "dflash_compatible": false,
            "dflash_compatibility_reason": "needs embedded draft weights",
            "mtp_compatible": true,
            "mtp_compatibility_reason": "",
            "settings": {"temperature": 0.6, "trust_remote_code": false},
            // Everything below is upstream detail MINA does not surface.
            "estimated_size": 4_000_000_000u64,
            "cluster": {"peers": 2},
            "prefill_helper": {"supported": true},
        });
        let parsed = row(&value).expect("a row");
        assert_eq!(parsed.id, "Qwen3-8B-4bit");
        assert_eq!(parsed.display_name.as_deref(), Some("Qwen3 8B"));
        assert!(parsed.loaded);
        assert_eq!(parsed.thinking_default, Some(true));
        assert_eq!(parsed.context_length, Some(32768));
        assert!(!parsed.dflash_compatible);
        assert_eq!(
            parsed.dflash_compatibility_reason.as_deref(),
            Some("needs embedded draft weights")
        );
        assert_eq!(parsed.reasoning_efforts, vec!["low", "high"]);
        assert_eq!(parsed.settings["temperature"], json!(0.6));
    }

    #[test]
    fn a_row_missing_optionals_still_decodes() {
        // An older oMLX, or a builtin virtual model, carries none of the newer
        // compatibility fields. A failed decode would hide the whole model.
        let value = json!({"id": "markitdown", "loaded": true});
        let parsed = row(&value).expect("a row");
        assert_eq!(parsed.id, "markitdown");
        assert!(!parsed.dflash_compatible);
        assert!(parsed.dflash_compatibility_reason.is_none());
        assert!(parsed.reasoning_efforts.is_empty());
        assert!(parsed.settings.is_null());
    }

    #[test]
    fn a_blank_display_name_is_absent_not_empty() {
        let value = json!({"id": "x", "display_name": "   "});
        assert!(row(&value).expect("a row").display_name.is_none());
    }

    #[test]
    fn the_result_says_whether_the_change_took_effect() {
        // Saving is not applying: a speculative setting needs the model reloaded,
        // and a busy engine defers that. The UI has to be able to tell.
        let applied = OmlxSettingsResult {
            settings: Value::Null,
            requires_reload: false,
            auto_unloaded: false,
            auto_reloaded: false,
            reload_deferred: false,
        };
        assert_eq!(applied.summary(), "设置已生效");

        let deferred = OmlxSettingsResult {
            requires_reload: true,
            reload_deferred: true,
            ..applied.clone()
        };
        assert!(deferred.summary().contains("仍在使用旧参数"));

        let reloaded = OmlxSettingsResult {
            requires_reload: true,
            auto_reloaded: true,
            ..applied
        };
        assert!(reloaded.summary().contains("重新加载"));
    }

    #[test]
    fn model_ids_are_percent_encoded() {
        // oMLX model ids carry `/` and `:` in the wild; unencoded they would
        // change the path or be read as a separator. NON_ALPHANUMERIC also
        // escapes `-`, which the router decodes back, so the whole id stays
        // inside one path segment either way.
        assert_eq!(
            encode("mlx-community/Qwen3-8B"),
            "mlx%2Dcommunity%2FQwen3%2D8B"
        );
        assert_eq!(encode("a b:c"), "a%20b%3Ac");
        assert_eq!(encode("Qwen3"), "Qwen3");
    }
}
