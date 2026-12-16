// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

//! Per-model settings for the engines that have no settings API of their own.
//!
//! oMLX keeps its own per-model store and exposes it over HTTP, so it reads and
//! writes that instead (see `omlx_admin.rs`). Splash, MTPLX and MLX-Serve take
//! these as `serve` arguments, which means a per-model value is only applied at
//! launch: Splash and MTPLX restart to change models, so the value lands on the
//! next start, and MLX-Serve picks it up when the model is loaded.
//!
//! Values live in `engines.json` under each engine's `modelSettings`, keyed by
//! model id, in the same shape as the existing `draft_assignments`.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{json, Value};

/// A setting the model page can change, and how it reaches the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelSetting {
    /// The key stored in `engines.json` and sent by the UI.
    pub key: &'static str,
    pub title: &'static str,
    pub detail: &'static str,
    /// `true` for a switch, `false` for a number or text.
    pub boolean: bool,
    /// The flag this becomes on the engine's command line, or `None` when the
    /// engine has no such argument (the field is then shown read-only).
    pub flag: Option<&'static str>,
}

/// The settings every supported engine can act on, in the order the page shows
/// them. Sampling defaults are deliberately absent: every engine resolves them
/// as "the request wins", and MINA's gateway sends all six on every
/// request, so a per-model value could never take effect. See
/// `docs/model-settings.md`.
pub const SETTINGS: &[ModelSetting] = &[
    ModelSetting {
        key: "contextWindow",
        title: "上下文窗口",
        detail: "超出这个长度的提示会被拒绝；留空跟随模型",
        boolean: false,
        flag: Some("--max-context"),
    },
    ModelSetting {
        key: "maxTokens",
        title: "最大输出",
        detail: "单轮生成上限；留空跟随模型",
        boolean: false,
        flag: Some("--max-tokens"),
    },
    ModelSetting {
        key: "reasoningEffort",
        title: "默认推理强度",
        detail: "请求没有指定强度时使用",
        boolean: false,
        flag: Some("--default-reasoning-effort"),
    },
    ModelSetting {
        key: "thinkingBudget",
        title: "思考预算",
        detail: "思考 token 上限；留空不限制",
        boolean: false,
        flag: Some("--thinking-token-budget"),
    },
];

/// The flag a setting becomes on one engine, or `None` when that engine has no
/// such argument.
///
/// Transcribed from each upstream's own parser: Splash
/// `server/serve_options.py`, MTPLX `cli.py`'s `serve` subcommand, and the
/// MLX-Serve CLI's `--help`. A setting an engine lacks is reported to the UI as
/// unavailable rather than silently dropped, because a switch that does nothing
/// is what this whole module exists to prevent.
pub fn flag_for(engine: &str, key: &str) -> Option<&'static str> {
    let setting = SETTINGS.iter().find(|item| item.key == key)?;
    match engine {
        // Splash's launcher takes `--max-context`; the thinking pair belongs to
        // the server, which the launcher forwards unchanged.
        "splash" => setting.flag,
        // MTPLX names its context flag `--context-window`, and has no
        // thinking-budget flag on `serve`: its reasoning is chosen by
        // `--reasoning-parser`, not by a token count.
        "mtplx" => match key {
            "contextWindow" => Some("--context-window"),
            "maxTokens" => Some("--max-tokens"),
            "reasoningEffort" => None,
            "thinkingBudget" => None,
            _ => None,
        },
        // MLX-Serve takes `--ctx-size` and `--reasoning-budget`; it has no
        // per-model reasoning-effort flag.
        "mlx-serve" => match key {
            "contextWindow" => Some("--ctx-size"),
            "maxTokens" => Some("--max-tokens"),
            "reasoningEffort" => None,
            "thinkingBudget" => Some("--reasoning-budget"),
            _ => None,
        },
        // oMLX keeps these in its own store; nothing is assembled here.
        "omlx" => None,
        _ => None,
    }
}

/// The settings the page offers for one engine, each with the flag it becomes
/// or a reason it is not available.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelSettingView {
    pub key: &'static str,
    pub title: &'static str,
    pub detail: &'static str,
    pub boolean: bool,
    /// The stored value, or `null` to follow the model.
    pub value: Value,
    /// `None` when this engine has no argument for it.
    pub flag: Option<&'static str>,
}

/// Read one model's settings for an engine that stores them here.
pub fn read(config: &BTreeMap<String, Value>, model: &str) -> Value {
    config.get(model).cloned().unwrap_or_else(|| json!({}))
}

/// The rows the page renders for one engine and model.
pub fn views(engine: &str, stored: &Value) -> Vec<ModelSettingView> {
    SETTINGS
        .iter()
        .map(|setting| ModelSettingView {
            key: setting.key,
            title: setting.title,
            detail: setting.detail,
            boolean: setting.boolean,
            value: stored.get(setting.key).cloned().unwrap_or(Value::Null),
            flag: flag_for(engine, setting.key),
        })
        .collect()
}

/// Merge a patch into a model's stored settings. A value sent as `null` is
/// removed, so "clear the field" returns the model to following its default
/// rather than storing an empty string.
pub fn apply(stored: &mut Value, patch: &Value) {
    let Some(patch) = patch.as_object() else {
        return;
    };
    let Some(target) = stored.as_object_mut() else {
        *stored = json!({});
        return;
    };
    for (key, value) in patch {
        // Only keys the page can show are accepted; an unknown key would sit in
        // engines.json forever with nothing reading it.
        if !SETTINGS.iter().any(|setting| setting.key == key) {
            continue;
        }
        if value.is_null() {
            target.remove(key);
        } else {
            target.insert(key.clone(), value.clone());
        }
    }
    if target.is_empty() {
        *stored = json!({});
    }
}

/// The command-line arguments one model's settings become on one engine.
///
/// Numbers are written as given. Splash reads a context length as `100K` / `1M`
/// and a bare token count, so both forms work; MTPLX and MLX-Serve take plain
/// integers.
pub fn arguments(engine: &str, stored: &Value) -> Vec<String> {
    let Some(map) = stored.as_object() else {
        return Vec::new();
    };
    let mut args = Vec::new();
    for setting in SETTINGS {
        let Some(flag) = flag_for(engine, setting.key) else {
            continue;
        };
        let Some(value) = map.get(setting.key) else {
            continue;
        };
        let text = match value {
            Value::String(text) => text.trim().to_string(),
            other if other.is_string() => String::new(),
            other => other.to_string(),
        };
        if text.is_empty() {
            continue;
        }
        args.extend([flag.into(), text]);
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_setting_resolves_to_a_flag_or_is_reported_missing() {
        // A setting no engine can act on would be a field the page renders and
        // nothing honors — the failure this module exists to prevent. Splash is
        // the engine with the widest coverage, so it proves the whole table.
        for setting in SETTINGS {
            assert!(
                flag_for("splash", setting.key).is_some(),
                "{} reaches no splash argument",
                setting.key
            );
        }
    }

    #[test]
    fn engines_without_a_flag_say_so_instead_of_dropping_it() {
        assert_eq!(flag_for("mtplx", "thinkingBudget"), None);
        assert_eq!(flag_for("mtplx", "reasoningEffort"), None);
        assert_eq!(flag_for("mlx-serve", "reasoningEffort"), None);
        // oMLX owns its own store, so nothing is assembled here at all.
        assert_eq!(flag_for("omlx", "contextWindow"), None);
        assert_eq!(flag_for("unknown-engine", "contextWindow"), None);
    }

    #[test]
    fn each_engine_names_its_own_context_flag() {
        // The same setting is spelled differently upstream; getting one wrong
        // makes the engine exit at argparse time.
        assert_eq!(flag_for("splash", "contextWindow"), Some("--max-context"));
        assert_eq!(flag_for("mtplx", "contextWindow"), Some("--context-window"));
        assert_eq!(flag_for("mlx-serve", "contextWindow"), Some("--ctx-size"));
    }

    #[test]
    fn a_null_clears_the_field_instead_of_storing_empty() {
        let mut stored = json!({"contextWindow": 32768, "maxTokens": 4096});
        apply(&mut stored, &json!({"contextWindow": null}));
        assert_eq!(stored, json!({"maxTokens": 4096}));
        // Clearing the last one leaves an empty object, which reads as "all
        // defaults" and stores nothing.
        apply(&mut stored, &json!({"maxTokens": null}));
        assert_eq!(stored, json!({}));
    }

    #[test]
    fn an_unknown_key_is_refused() {
        // A key nothing reads would sit in engines.json forever.
        let mut stored = json!({});
        apply(&mut stored, &json!({"thinkingBudget": 2048, "nonsense": 1}));
        assert_eq!(stored, json!({"thinkingBudget": 2048}));
    }

    #[test]
    fn arguments_carry_only_what_the_engine_has() {
        let stored = json!({"contextWindow": 32768, "maxTokens": 4096, "thinkingBudget": 2048});
        // MTPLX has no thinking budget, so it must not receive one.
        let mtplx = arguments("mtplx", &stored);
        assert_eq!(
            mtplx,
            vec!["--context-window", "32768", "--max-tokens", "4096"]
        );
        let mlx_serve = arguments("mlx-serve", &stored);
        assert_eq!(
            mlx_serve,
            vec![
                "--ctx-size",
                "32768",
                "--max-tokens",
                "4096",
                "--reasoning-budget",
                "2048"
            ]
        );
        // oMLX assembles nothing here; its own store carries these.
        assert!(arguments("omlx", &stored).is_empty());
    }

    #[test]
    fn an_empty_value_is_skipped_not_passed_blank() {
        // A blank flag value makes argparse exit; the field means "unset".
        let stored = json!({"contextWindow": "", "maxTokens": 512});
        assert_eq!(arguments("splash", &stored), vec!["--max-tokens", "512"]);
    }

    #[test]
    fn views_report_the_stored_value_and_availability() {
        let stored = json!({"contextWindow": 32768});
        let rows = views("mtplx", &stored);
        assert_eq!(rows.len(), SETTINGS.len());
        let context = rows.iter().find(|row| row.key == "contextWindow").unwrap();
        assert_eq!(context.value, json!(32768));
        assert_eq!(context.flag, Some("--context-window"));
        // MTPLX has no budget flag, so the UI can grey it out and say why.
        let budget = rows.iter().find(|row| row.key == "thinkingBudget").unwrap();
        assert!(budget.flag.is_none());
        assert_eq!(budget.value, Value::Null);
    }
}
