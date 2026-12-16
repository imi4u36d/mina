// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::descriptor::{Adapter, EngineDescriptor, ModelLayout};

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct LaunchProfile {
    pub args: Vec<String>,
    pub environment: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct HealthSpec {
    pub path: String,
    pub ready_status: i32,
    pub loading_status: Option<i32>,
}

impl HealthSpec {
    pub fn ready_status(&self) -> i32 {
        if self.ready_status == 0 {
            200
        } else {
            self.ready_status
        }
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct ModelsSpec {
    pub path: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct ManifestAction {
    pub method: String,
    pub path: String,
    pub body: Option<serde_json::Value>,
}

impl ManifestAction {
    pub fn method(&self) -> &str {
        if self.method.is_empty() {
            "POST"
        } else {
            &self.method
        }
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct ManifestModelControl {
    pub load: Option<ManifestAction>,
    pub unload: Option<ManifestAction>,
    pub rescan: Option<ManifestAction>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct TelemetrySource {
    pub role: String,
    pub path: String,
    pub format: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Warmup {
    pub precompiled: Vec<String>,
    pub cache_dir: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Manifest {
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    pub kind: String,
    pub arch: String,
    pub min_macos: String,
    pub entrypoint: String,
    pub working_directory: String,
    pub models_subdirectory: Option<String>,
    pub launch_profiles: BTreeMap<String, LaunchProfile>,
    pub health: Option<HealthSpec>,
    pub status: Vec<String>,
    pub models: Option<ModelsSpec>,
    pub default_port: Option<u16>,
    pub model_switch: Option<String>,
    pub model_argument: Option<String>,
    pub capabilities: Vec<String>,
    pub adapter: Option<String>,
    pub startup_timeout: Option<f64>,
    pub port_range_size: Option<usize>,
    pub model_layout: Option<String>,
    pub model_control: Option<ManifestModelControl>,
    pub telemetry: Vec<TelemetrySource>,
    pub license: Option<String>,
    pub warmup: Option<Warmup>,
}

impl Manifest {
    pub fn load(root: &Path) -> Result<Self, String> {
        let path = root.join("manifest.json");
        let text = std::fs::read_to_string(&path)
            .map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
        let manifest: Manifest = serde_json::from_str(&text)
            .map_err(|error| format!("解析 {} 失败：{error}", path.display()))?;
        if manifest.id.trim().is_empty() {
            return Err(format!("{} 缺少 id", path.display()));
        }
        Ok(manifest)
    }

    pub fn switch_mode(&self) -> super::descriptor::SwitchMode {
        match self.model_switch.as_deref() {
            Some("hot") => super::descriptor::SwitchMode::Hot,
            _ => super::descriptor::SwitchMode::Restart,
        }
    }

    pub fn model_layout(&self, fallback: ModelLayout) -> ModelLayout {
        match self.model_layout.as_deref() {
            Some("flat") => ModelLayout::Flat,
            Some("nested") => ModelLayout::Nested,
            Some("external") => ModelLayout::External,
            _ => fallback,
        }
    }

    pub fn model_argument(&self) -> &str {
        match self.model_argument.as_deref() {
            Some("path") => "path",
            Some("id") => "id",
            _ => "name",
        }
    }

    pub fn health_path(&self) -> &str {
        self.health
            .as_ref()
            .map(|health| health.path.as_str())
            .filter(|path| !path.is_empty())
            .unwrap_or("/health")
    }

    pub fn health_ready_status(&self) -> i32 {
        self.health
            .as_ref()
            .map(HealthSpec::ready_status)
            .unwrap_or(200)
    }

    pub fn health_loading_status(&self) -> Option<i32> {
        self.health
            .as_ref()
            .and_then(|health| health.loading_status)
    }

    pub fn models_path(&self) -> &str {
        self.models
            .as_ref()
            .map(|models| models.path.as_str())
            .filter(|path| !path.is_empty())
            .unwrap_or("/v1/models")
    }

    /// Splash ships two launch recipes: `hub` for a repository id its launcher
    /// resolves, `local` for a pre-assembled directory. This build always uses
    /// the hub path (the model ids in engines.json are hub ids), then falls back
    /// to the generic/default profile for every other pack.
    pub fn profile(&self, name: &str) -> Option<&LaunchProfile> {
        self.launch_profiles.get(name)
    }

    pub fn launch_profile(&self, adapter: Adapter) -> Option<(String, &LaunchProfile)> {
        let mut order: Vec<&str> = Vec::new();
        if matches!(adapter, Adapter::Splash) {
            order.extend(["hub", "default"]);
        } else {
            order.push("default");
        }
        for name in order {
            if let Some(profile) = self.launch_profiles.get(name) {
                return Some((name.to_string(), profile));
            }
        }
        self.launch_profiles
            .iter()
            .next()
            .map(|(name, profile)| (name.clone(), profile))
    }

    pub fn describe(&self, fallback: &EngineDescriptor) -> EngineDescriptor {
        let adapter = self
            .adapter
            .as_deref()
            .map(Adapter::parse)
            .unwrap_or(fallback.adapter);
        let mut descriptor = fallback.clone();
        descriptor.id = self.id.clone();
        descriptor.display_name = if self.name.is_empty() {
            fallback.display_name.clone()
        } else {
            self.name.clone()
        };
        descriptor.adapter = adapter;
        descriptor.default_port = self.default_port.unwrap_or(fallback.default_port);
        descriptor.min_macos = if self.min_macos.is_empty() {
            fallback.min_macos.clone()
        } else {
            self.min_macos.clone()
        };
        descriptor.port_range_size = self.port_range_size.unwrap_or(fallback.port_range_size);
        descriptor.startup_timeout = self.startup_timeout.unwrap_or(fallback.startup_timeout);
        descriptor.switch_mode = self.switch_mode();
        if !self.capabilities.is_empty() {
            let mut capabilities = normalize_capabilities(&self.capabilities);
            // Media support belongs to the binary, not to a launch profile, and
            // older mlx-serve packs never listed `image` or `speech` even though
            // the engine serves /v1/images/generations and /v1/audio/speech.
            // Keep the built-in media capabilities so the model-callable
            // drawing/voice tools do not disappear on those packs.
            for capability in &fallback.capabilities {
                if matches!(capability.as_str(), "image" | "video" | "speech")
                    && !capabilities.contains(capability)
                {
                    capabilities.push(capability.clone());
                }
            }
            descriptor.capabilities = capabilities;
        }
        descriptor.model_layout = self.model_layout(fallback.model_layout);
        descriptor.license = self.license.clone().or(fallback.license.clone());
        descriptor
    }
}

fn normalize_capabilities(values: &[String]) -> Vec<String> {
    let mut result: Vec<String> = Vec::new();
    for value in values {
        let lower = value.trim().to_ascii_lowercase();
        let normalized = match lower.as_str() {
            "multimodel" | "multi-model" => "multi-model",
            "hotload" | "hot-load" => "hot-load",
            "hotunload" | "hot-unload" => "hot-unload",
            "modelrescan" | "model-rescan" => "model-rescan",
            "singlemodel" | "single-model" => "single-model",
            "tooluse" | "tool-use" => "tool-use",
            other => other,
        };
        if !normalized.is_empty() && !result.iter().any(|item| item == normalized) {
            result.push(normalized.to_string());
        }
    }
    result
}

#[derive(Debug, Clone)]
pub struct LaunchPlan {
    pub profile: String,
    pub program: PathBuf,
    pub working_directory: PathBuf,
    pub args: Vec<String>,
    pub environment: BTreeMap<String, String>,
}

/// Per-engine knobs. Every field is optional: `None` means "leave it to the
/// pack", so a new field never needs a migration and an old engines.json keeps
/// decoding.
///
/// A field here must reach the engine's command line or an HTTP call. A field
/// that is only declared and merged is a switch the UI shows and nothing
/// honors — `thinkingBudget` and `mtpDepth` were exactly that until they were
/// removed. `every_tuning_field_reaches_an_argument` in this file fails if a
/// field stops reaching argv, so a new knob cannot be added without its
/// plumbing.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Tuning {
    pub mtp: Option<bool>,
    pub load_mtp: Option<bool>,
    pub mtp_quant_bits: Option<u32>,
    pub dflash: Option<bool>,
    pub draft_model: Option<String>,
    pub max_memory: Option<String>,
    pub max_context: Option<String>,
    pub language_only: Option<bool>,
    pub idle_release_off: Option<bool>,
    pub ple_memory: Option<String>,
    pub ple_ssd_offload: Option<bool>,
    pub extra_arguments: Option<String>,
    pub prefix_cache_disk_gb: Option<u32>,
}

impl Tuning {
    pub fn defaults_for(id: &str) -> Self {
        match id {
            "splash" => Self {
                dflash: Some(true),
                ple_ssd_offload: Some(true),
                prefix_cache_disk_gb: Some(20),
                ..Self::default()
            },
            "omlx" => Self {
                // oMLX has no speculative-decode flag on `serve` and no DFlash
                // head at all; these used to be defaulted on and shown as
                // switches that changed nothing.
                //
                // `trust_remote_code` used to live here too. oMLX keeps it as a
                // per-model security opt-in, so an engine-level copy gave the
                // user two switches that overwrote each other on every start.
                // The model page owns it now; see `docs/model-settings.md`.
                prefix_cache_disk_gb: Some(20),
                ..Self::default()
            },
            "mtplx" => Self {
                load_mtp: Some(true),
                prefix_cache_disk_gb: Some(20),
                ..Self::default()
            },
            "mlx-serve" => Self {
                prefix_cache_disk_gb: Some(20),
                ..Self::default()
            },
            _ => Self::default(),
        }
    }

    pub fn effective(id: &str, stored: Option<&Tuning>) -> Self {
        let mut merged = Self::defaults_for(id);
        if let Some(stored) = stored {
            macro_rules! fill {
                ($($field:ident),* $(,)?) => {
                    $( if stored.$field.is_some() { merged.$field = stored.$field.clone(); } )*
                };
            }
            fill!(
                mtp,
                load_mtp,
                mtp_quant_bits,
                dflash,
                draft_model,
                max_memory,
                max_context,
                language_only,
                idle_release_off,
                ple_memory,
                ple_ssd_offload,
                extra_arguments,
                prefix_cache_disk_gb,
            );
        }
        merged
    }

    /// The tuning fields as engine command-line arguments.
    ///
    /// Every field of [`Tuning`] must appear here or in a caller outside this
    /// module (`dflash` / `draft_model` go through `splash_launch_arguments`).
    /// A field that appears nowhere is a switch the settings page renders and
    /// nothing honors. `every_tuning_field_reaches_an_argument` below fails when
    /// that happens. A setting that belongs to a model rather than to the
    /// process does not belong here at all — see `docs/model-settings.md`.
    pub fn arguments(&self, id: &str, cache_dir: &Path) -> Vec<String> {
        let mut args = Vec::new();
        let gb = self.prefix_cache_disk_gb.filter(|value| *value > 0);
        match id {
            "splash" => {
                if let Some(value) = text(&self.max_memory) {
                    args.extend(["--max-memory".into(), value]);
                }
                if let Some(value) = text(&self.max_context) {
                    args.extend(["--max-context".into(), value]);
                }
                if self.language_only == Some(true) {
                    args.push("--language-only".into());
                }
                if self.idle_release_off == Some(true) {
                    args.extend(["--idle-release".into(), "off".into()]);
                }
                if let Some(value) = text(&self.ple_memory) {
                    args.extend(["--ple-memory".into(), value]);
                } else if let Some(offload) = self.ple_ssd_offload {
                    args.extend([
                        "--ple-memory".into(),
                        if offload { "auto" } else { "off" }.into(),
                    ]);
                }
                match gb {
                    Some(gb) => args.extend([
                        "--max-cache-disk".into(),
                        format!("{gb}G"),
                        "--persistent-cache".into(),
                        "--cache-dir".into(),
                        cache_dir.display().to_string(),
                    ]),
                    None => args.extend(["--max-cache-disk".into(), "0".into()]),
                }
            }
            "omlx" => match gb {
                Some(gb) => args.extend([
                    "--paged-ssd-cache-dir".into(),
                    cache_dir.display().to_string(),
                    "--paged-ssd-cache-max-size".into(),
                    format!("{gb}GB"),
                ]),
                None => args.push("--no-cache".into()),
            },
            "mtplx" => {
                if let Some(value) = self.mtp {
                    args.push(if value { "--mtp" } else { "--no-mtp" }.into());
                }
                if let Some(value) = self.load_mtp {
                    args.push(if value { "--load-mtp" } else { "--no-load-mtp" }.into());
                }
                if let Some(bits) = self.mtp_quant_bits.filter(|bits| *bits > 0) {
                    args.extend(["--mtp-quant-bits".into(), bits.to_string()]);
                }
                match gb {
                    Some(gb) => args.extend([
                        "--ssd-session-cache".into(),
                        "on".into(),
                        "--ssd-session-cache-dir".into(),
                        cache_dir.display().to_string(),
                        "--ssd-session-cache-max-size".into(),
                        format!("{gb}GB"),
                    ]),
                    None => args.extend(["--ssd-session-cache".into(), "off".into()]),
                }
            }
            "mlx-serve" => {
                if let Some(gb) = gb {
                    args.extend(["--prefix-cache-disk".into(), format!("{gb}GB")]);
                }
            }
            _ => {}
        }
        args.extend(split_arguments(self.extra_arguments.as_deref()));
        args
    }
}

fn text(value: &Option<String>) -> Option<String> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// Split a shell-ish extra-arguments string without invoking a shell. Quotes
/// group words; unknown escapes are kept verbatim.
pub fn split_arguments(value: Option<&str>) -> Vec<String> {
    let Some(value) = value else {
        return Vec::new();
    };
    let mut result = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in value.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' && quote != Some('\'') {
            escaped = true;
            continue;
        }
        if let Some(active) = quote {
            if ch == active {
                quote = None;
            } else {
                current.push(ch);
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            c if c.is_whitespace() => {
                if !current.is_empty() {
                    result.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(ch),
        }
    }
    if !current.is_empty() {
        result.push(current);
    }
    result
}

/// A conflict between two flags of the same engine's command line.
///
/// Upstream engines refuse these at argparse time and exit, which the app can
/// only report as "引擎进程已退出" plus the last log line — the user cannot tell
/// which of their own settings caused it. Checking the assembled argv before
/// spawn turns that into a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlagRule {
    /// The flag that is wrong on its own.
    pub flag: &'static str,
    /// The flag that has to be present (or absent) beside it.
    pub with: &'static str,
    /// `true` when `with` must be present, `false` when it must be absent.
    pub requires: bool,
    /// What to tell the user, naming both flags.
    pub message: &'static str,
}

/// The cross-flag rules each engine's own `serve` enforces, transcribed from
/// the upstream parser so a bad combination is caught before the process starts.
///
/// Splash's rules come from `server/serve_options.py:check_serve_arguments`.
/// oMLX, MTPLX and MLX-Serve have no multi-flag argparse checks of their own,
/// so they get none here rather than invented ones.
pub fn flag_rules(engine: &str) -> &'static [FlagRule] {
    match engine {
        "splash" => &[
            FlagRule {
                flag: "--announce-served-name",
                with: "--served-model-name",
                requires: true,
                message: "--announce-served-name 需要同时给出 --served-model-name",
            },
            FlagRule {
                flag: "--persistent-cache",
                with: "--max-cache-disk",
                requires: true,
                message: "--persistent-cache 需要落盘缓存；把「落盘前缀缓存」设为 0 会关掉它",
            },
            FlagRule {
                flag: "--cache-dir",
                with: "--persistent-cache",
                requires: true,
                message: "--cache-dir 需要 --persistent-cache",
            },
            FlagRule {
                flag: "--recalibrate-ane",
                with: "--disable-ane",
                requires: false,
                message: "--recalibrate-ane 需要神经网络引擎；--disable-ane 会把它关掉",
            },
            FlagRule {
                flag: "--reasoning-effort",
                with: "--default-reasoning-effort",
                requires: false,
                message: "--reasoning-effort 与 --default-reasoning-effort 不能同时给出：前者覆盖每个请求，后者只覆盖没有设置等级的请求",
            },
        ],
        _ => &[],
    }
}

/// Check an assembled command line against [`flag_rules`]. Returns the first
/// conflict's message, or `None` when the argv is consistent.
///
/// `args` is the whole argv the engine would be spawned with, so a rule sees
/// the flags the launch profile contributed as well as the tuning ones.
pub fn check_arguments(engine: &str, args: &[String]) -> Option<String> {
    let rules = flag_rules(engine);
    if rules.is_empty() {
        return None;
    }
    for rule in rules {
        let has = |flag: &str| args.iter().any(|arg| arg == flag);
        let present = has(rule.flag);
        let partner = has(rule.with);
        let broken = if rule.requires {
            present && !partner
        } else {
            present && partner
        };
        if broken {
            return Some(rule.message.to_string());
        }
    }
    None
}

pub struct TemplateContext<'a> {
    pub root: &'a Path,
    pub port: u16,
    pub models: &'a Path,
    pub model: &'a str,
    pub model_id: &'a str,
    pub model_path: &'a Path,
    pub support: &'a Path,
    pub home: &'a Path,
}

impl TemplateContext<'_> {
    pub fn expand(&self, value: &str) -> String {
        let replacements = [
            ("{root}", self.root.display().to_string()),
            ("{port}", self.port.to_string()),
            ("{models}", self.models.display().to_string()),
            ("{model}", self.model.to_string()),
            ("{modelID}", self.model_id.to_string()),
            ("{modelPath}", self.model_path.display().to_string()),
            ("{support}", self.support.display().to_string()),
            ("{home}", self.home.display().to_string()),
        ];
        let mut result = value.to_string();
        for (token, replacement) in replacements {
            result = result.replace(token, &replacement);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extra_arguments_respect_quotes() {
        assert_eq!(
            split_arguments(Some("--foo 'a b' --bar=2")),
            vec!["--foo", "a b", "--bar=2"]
        );
        assert_eq!(split_arguments(Some("  ")), Vec::<String>::new());
    }

    #[test]
    fn conflicting_splash_flags_are_caught_before_launch() {
        // The combination Splash's own check_serve_arguments refuses: a cache
        // directory without the persistent cache that would use it.
        let argv: Vec<String> = ["--cache-dir", "/tmp/cache"]
            .into_iter()
            .map(String::from)
            .collect();
        let conflict = check_arguments("splash", &argv).expect("a conflict");
        assert!(conflict.contains("--cache-dir"), "{conflict}");
        assert!(conflict.contains("--persistent-cache"), "{conflict}");
    }

    #[test]
    fn a_consistent_splash_command_line_passes() {
        // The argv MINA itself assembles for the default splash tuning:
        // --max-cache-disk with --persistent-cache and --cache-dir together.
        let tuning = Tuning {
            prefix_cache_disk_gb: Some(20),
            ..Tuning::default()
        };
        let argv = tuning.arguments("splash", Path::new("/tmp/cache"));
        assert_eq!(check_arguments("splash", &argv), None);

        // Turning the disk cache off is the case that breaks --persistent-cache,
        // and it is exactly what the settings page can produce.
        let off = Tuning {
            prefix_cache_disk_gb: Some(0),
            ..Tuning::default()
        };
        let argv = off.arguments("splash", Path::new("/tmp/cache"));
        assert!(argv.contains(&"--max-cache-disk".to_string()));
        assert!(!argv.contains(&"--persistent-cache".to_string()));
        assert_eq!(check_arguments("splash", &argv), None);
    }

    #[test]
    fn an_extra_argument_pair_can_still_break_the_launch() {
        // The rules see the whole argv, so a conflict introduced through
        // extraArguments is caught the same way as one from a tuning field.
        let tuning = Tuning {
            extra_arguments: Some("--cache-dir /tmp/cache".into()),
            ..Tuning::default()
        };
        let argv = tuning.arguments("splash", Path::new("/tmp/cache"));
        let conflict = check_arguments("splash", &argv).expect("a conflict");
        assert!(conflict.contains("--cache-dir"), "{conflict}");
    }

    #[test]
    fn engines_without_rules_are_never_blocked() {
        // oMLX, MTPLX and MLX-Serve have no multi-flag argparse checks, so
        // inventing rules for them would refuse launches upstream allows.
        for engine in ["omlx", "mtplx", "mlx-serve", "unknown-engine"] {
            assert!(flag_rules(engine).is_empty());
            assert_eq!(
                check_arguments(engine, &["--cache-dir".into(), "/tmp".into()]),
                None
            );
        }
    }

    #[test]
    fn tuning_merges_defaults_with_saved_fields() {
        let stored = Tuning {
            max_memory: Some("24G".into()),
            ..Tuning::default()
        };
        let merged = Tuning::effective("splash", Some(&stored));
        assert_eq!(merged.max_memory.as_deref(), Some("24G"));
        assert_eq!(merged.prefix_cache_disk_gb, Some(20));
        assert_eq!(merged.ple_ssd_offload, Some(true));
    }

    #[test]
    fn engine_tuning_carries_no_per_model_setting() {
        // `trust_remote_code` used to be here with a default of `true`, while
        // oMLX keeps it as a per-model opt-in defaulting to `false`. Two copies
        // meant the engine-level one overwrote the model's on every start.
        // oMLX's own settings store owns it now; an engines.json that still
        // carries the key decodes and is ignored.
        let stored: Tuning = serde_json::from_value(serde_json::json!({
            "trustRemoteCode": true,
            "prefixCacheDiskGb": 20,
        }))
        .expect("an old engines.json still decodes");
        assert_eq!(stored.prefix_cache_disk_gb, Some(20));
    }

    /// Every `Tuning` field must reach the engine, or the settings page offers
    /// a switch that changes nothing. `thinkingBudget` and `mtpDepth` were
    /// declared, merged, rendered and honored by nothing — the failure this
    /// test exists to prevent.
    ///
    /// `WIRING` names the flag each field produces, per engine, so a field that
    /// stops being read fails the second assertion. A field missing from
    /// `WIRING` and `NOT_A_FLAG` fails the first, which is what catches a knob
    /// added to the struct without its plumbing.
    #[test]
    fn every_tuning_field_reaches_an_argument() {
        /// (field, engine, flag) — a field may appear once per engine that
        /// reads it. The flags are the ones the upstream `serve` commands
        /// actually accept. Field keys are the JSON names, matching
        /// `NOT_A_FLAG` and the field list below.
        const WIRING: &[(&str, &str, &str)] = &[
            ("maxMemory", "splash", "--max-memory"),
            ("maxContext", "splash", "--max-context"),
            ("languageOnly", "splash", "--language-only"),
            ("idleReleaseOff", "splash", "--idle-release"),
            ("pleMemory", "splash", "--ple-memory"),
            ("pleSsdOffload", "splash", "--ple-memory"),
            ("prefixCacheDiskGb", "splash", "--max-cache-disk"),
            ("prefixCacheDiskGb", "omlx", "--paged-ssd-cache-dir"),
            ("prefixCacheDiskGb", "mtplx", "--ssd-session-cache"),
            ("prefixCacheDiskGb", "mlx-serve", "--prefix-cache-disk"),
            ("mtp", "mtplx", "--mtp"),
            ("loadMtp", "mtplx", "--load-mtp"),
            ("mtpQuantBits", "mtplx", "--mtp-quant-bits"),
            ("extraArguments", "splash", "--probe"),
            ("extraArguments", "omlx", "--probe"),
            ("extraArguments", "mtplx", "--probe"),
            ("extraArguments", "mlx-serve", "--probe"),
        ];
        /// Fields that reach the engine some other way, with where. Splash's
        /// draft head is a launch argument the model layer builds, not a tuning
        /// flag. Keys are the JSON names the struct serializes to
        /// (`rename_all = "camelCase"`), because that is what the field list
        /// below yields.
        const NOT_A_FLAG: &[(&str, &str)] = &[
            ("dflash", "models.rs:splash_launch_arguments"),
            ("draftModel", "models.rs:splash_launch_arguments"),
        ];

        let cache = Path::new("/tmp/flashcat-tuning-cache");
        // Every field set to a value its engine turns into an argument, so a
        // field that stops being read shows up as a missing flag.
        let tuning = Tuning {
            mtp: Some(true),
            load_mtp: Some(true),
            mtp_quant_bits: Some(4),
            dflash: Some(true),
            draft_model: Some("draft".into()),
            max_memory: Some("24G".into()),
            max_context: Some("256K".into()),
            language_only: Some(true),
            idle_release_off: Some(true),
            ple_memory: Some("2G".into()),
            ple_ssd_offload: Some(true),
            extra_arguments: Some("--probe".into()),
            prefix_cache_disk_gb: Some(20),
        };
        let value = serde_json::to_value(&tuning).unwrap();
        let fields: Vec<String> = value.as_object().unwrap().keys().cloned().collect();
        assert!(!fields.is_empty(), "Tuning has no fields");

        // 1. Every field is wired somewhere. A new knob that is only declared
        //    fails here, which is the case the old code got wrong twice.
        for field in &fields {
            let wired = WIRING.iter().any(|(name, _, _)| name == field);
            let other = NOT_A_FLAG.iter().any(|(name, _)| name == field);
            assert!(
                wired || other,
                "{field} is declared but wired to nothing: add it to WIRING \
                 with the flag it produces, or to NOT_A_FLAG with the call that \
                 carries it"
            );
        }

        // 2. Every wiring is real: the flag is in the argv that engine gets.
        for (field, engine, flag) in WIRING {
            let args = tuning.arguments(engine, cache);
            assert!(
                args.iter().any(|argument| argument == flag),
                "{field} no longer reaches {engine} as {flag}; argv was {args:?}"
            );
        }
    }

    #[test]
    fn engines_without_a_flag_do_not_default_it_on() {
        // oMLX `serve` has no speculative-decode flag and no DFlash head; a
        // default of `true` there was a switch the page showed and nothing
        // could turn off.
        let omlx = Tuning::defaults_for("omlx");
        assert_eq!(omlx.mtp, None);
        assert_eq!(omlx.dflash, None);
        let mlx_serve = Tuning::defaults_for("mlx-serve");
        assert_eq!(mlx_serve.mtp, None);
    }

    #[test]
    fn manifests_keep_builtin_image_capability() {
        let manifest: Manifest = serde_json::from_value(serde_json::json!({
            "id": "mlx-serve",
            "name": "MLX-Serve",
            "capabilities": ["chat", "tool-use"],
        }))
        .unwrap();
        let descriptor = manifest.describe(&crate::engine::descriptor::descriptor("mlx-serve"));
        assert!(descriptor
            .capabilities
            .iter()
            .any(|capability| capability == "image"));
        assert!(descriptor
            .capabilities
            .iter()
            .any(|capability| capability == "speech"));
        assert!(descriptor
            .capabilities
            .iter()
            .any(|capability| capability == "tool-use"));
    }
}
