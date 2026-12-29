// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::paths::Paths;

pub const DEFAULT_GATEWAY_PORT: u16 = 9000;
const SETTINGS_VERSION: u32 = 1;
const LEGACY_DEFAULT_SPEECH_STYLE: &str =
    "体现四十岁左右成熟御姐的声音：女中音，音色低沉宽厚，胸腔共鸣明显，带一点沙哑烟嗓，语速缓慢从容，不要少女感。";

/// Default spoken voice for 米娜娘. VoiceDesign checkpoints take the timbre from
/// free-form instructions, so this text is both the fallback and what the
/// settings page edits.
pub const DEFAULT_SPEECH_STYLE: &str =
    "体现米娜娘的声音：年轻灵动的少女声线，音色清亮柔和、通透干净，带一点月夜星芒般的轻灵感和猫系俏皮；平时语速轻快自然，陪伴时温柔松弛，认真处理技术问题时吐字清晰利落，不要机械播音腔，不要过度幼态。";

#[derive(Debug, Clone, Serialize, Deserialize)]
// serde 默认忽略未知键：老设置文件里的 enabled_plugins 等已删字段不会导致整份拒绝。
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    #[serde(default)]
    pub settings_version: u32,
    pub appearance: String,
    pub accent_preset: String,
    pub accent_seed: Option<u32>,
    pub gateway_port: u16,
    pub auto_start_engine: bool,
    pub launch_at_login: bool,
    /// Where the app shows an icon outside its window: `"dock"` keeps only the
    /// Dock icon, `"dock+menubar"` also puts one in the macOS menu bar. The
    /// menu bar item is created either way and shown or hidden at runtime, so
    /// flipping this does not need a restart.
    pub tray_icon: String,
    pub default_engine: Option<String>,
    pub default_model: Option<String>,
    pub temperature: f64,
    pub top_p: f64,
    pub top_k: i64,
    pub min_p: f64,
    pub presence_penalty: f64,
    pub repetition_penalty: f64,
    pub max_tokens: i64,
    pub thinking_mode: String,
    pub reasoning_effort: String,
    pub system_prompt: String,
    pub hf_endpoint: String,
    pub hf_token: String,
    pub hub_source: String,
    pub chat_column_width: f64,
    /// 对话页侧边栏宽度（px）。右缘拖拽调整，读写都经过 clamp。
    pub sidebar_width: f64,
    pub last_page: String,
    pub reduce_motion: bool,
    /// 资源目录里被标为成人内容（18+）的生成产物是否打码显示。默认开启；
    /// 打标本身与此开关无关，始终按提示词关键词自动进行。
    pub mosaic_adult: bool,
    pub default_persona_id: Option<String>,
    pub active_voice_id: Option<String>,
    /// VoiceDesign instructions for the default spoken voice. Empty falls back
    /// to [`DEFAULT_SPEECH_STYLE`].
    pub speech_style: String,
}

/// midou-ui 的七套主题色；旧版预设与自定义 seed 迁移到对应主题，未知值回落品牌默认。
fn normalize_accent_preset(raw: &str) -> &'static str {
    match raw.trim() {
        "ember" | "peach" => "ember",
        "cobalt" | "indigo" => "cobalt",
        "emerald" | "teal" => "emerald",
        "rose" => "rose",
        "cyan" => "cyan",
        "graphite" => "graphite",
        _ => "violet",
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            settings_version: SETTINGS_VERSION,
            appearance: "system".into(),
            accent_preset: "violet".into(),
            accent_seed: None,
            gateway_port: DEFAULT_GATEWAY_PORT,
            auto_start_engine: false,
            launch_at_login: false,
            tray_icon: "dock+menubar".into(),
            default_engine: None,
            default_model: None,
            temperature: 1.0,
            top_p: 0.95,
            top_k: 20,
            min_p: 0.0,
            presence_penalty: 0.0,
            repetition_penalty: 1.0,
            max_tokens: 0,
            thinking_mode: "on".into(),
            reasoning_effort: "medium".into(),
            system_prompt: String::new(),
            hf_endpoint: String::new(),
            hf_token: String::new(),
            hub_source: "huggingFace".into(),
            chat_column_width: 780.0,
            sidebar_width: 220.0,
            last_page: "chat".into(),
            reduce_motion: false,
            mosaic_adult: true,
            default_persona_id: Some(crate::personas::DEFAULT_PERSONA_ID.into()),
            active_voice_id: Some(crate::voices::DEFAULT_VOICE_ID.into()),
            speech_style: DEFAULT_SPEECH_STYLE.into(),
        }
    }
}

impl Settings {
    pub fn effective_reasoning_effort(&self) -> Option<&'static str> {
        match self.thinking_mode.as_str() {
            "off" => Some("none"),
            _ => Some(match self.reasoning_effort.as_str() {
                "low" => "low",
                "high" => "high",
                "xhigh" => "xhigh",
                _ => "medium",
            }),
        }
    }

    pub fn hf_base(&self) -> &str {
        let trimmed = self.hf_endpoint.trim();
        if trimmed.is_empty() {
            "https://huggingface.co"
        } else {
            trimmed
        }
    }

    fn migrate_legacy_defaults(&mut self) {
        if self.settings_version >= SETTINGS_VERSION {
            return;
        }
        let used_legacy_voice = self
            .active_voice_id
            .as_deref()
            .map(str::trim)
            .is_some_and(|id| id == "yujie")
            && self.speech_style.trim() == LEGACY_DEFAULT_SPEECH_STYLE;
        if used_legacy_voice || self.speech_style.trim().is_empty() {
            self.active_voice_id = Some(crate::voices::DEFAULT_VOICE_ID.into());
            self.speech_style = DEFAULT_SPEECH_STYLE.into();
        }
        self.settings_version = SETTINGS_VERSION;
    }

    pub(crate) fn clamp(&mut self) {
        self.migrate_legacy_defaults();
        if !matches!(self.appearance.as_str(), "system" | "light" | "dark") {
            self.appearance = "system".into();
        }
        self.accent_preset = normalize_accent_preset(&self.accent_preset).into();
        if !matches!(self.tray_icon.as_str(), "dock" | "dock+menubar") {
            self.tray_icon = "dock+menubar".into();
        }
        if self.gateway_port == 0 {
            self.gateway_port = DEFAULT_GATEWAY_PORT;
        }
        self.temperature = self.temperature.clamp(0.0, 2.0);
        // Splash refuses a top_p of 0 and a repetition penalty of 0, so the
        // stored values stay inside what every installed engine accepts.
        self.top_p = self.top_p.clamp(0.01, 1.0);
        self.top_k = self.top_k.clamp(0, 1000);
        self.min_p = self.min_p.clamp(0.0, 1.0);
        self.presence_penalty = self.presence_penalty.clamp(-2.0, 2.0);
        self.repetition_penalty = self.repetition_penalty.clamp(0.1, 2.0);
        self.max_tokens = self.max_tokens.max(0);
        if self.thinking_mode != "off" {
            self.thinking_mode = "on".into();
        }
        if !matches!(
            self.reasoning_effort.as_str(),
            "low" | "medium" | "high" | "xhigh"
        ) {
            self.reasoning_effort = "medium".into();
        }
        self.chat_column_width = self.chat_column_width.clamp(560.0, 1100.0);
        self.sidebar_width = self.sidebar_width.clamp(180.0, 320.0);
        if self.hf_endpoint.trim().is_empty() {
            self.hf_endpoint = String::new();
        }
        self.hub_source = match crate::hub::normalized_source(&self.hub_source) {
            "hfMirror" => "hfMirror".into(),
            "modelScope" => "modelScope".into(),
            _ => "huggingFace".into(),
        };
        self.default_persona_id = self
            .default_persona_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(ToString::to_string)
            .or_else(|| Some(crate::personas::DEFAULT_PERSONA_ID.into()));
        self.active_voice_id = self
            .active_voice_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(ToString::to_string);
    }
}

#[derive(Debug, Clone)]
pub struct SettingsStore {
    path: PathBuf,
    pub value: Settings,
}

impl SettingsStore {
    pub fn load(paths: &Paths) -> Self {
        let path = paths.settings_file();
        // An unreadable or corrupt file keeps its bytes around under `.corrupt`
        // instead of being silently reset and later overwritten by the first save.
        let (mut value, should_save) = match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<Settings>(&text) {
                Ok(settings) => {
                    let needs_migration = settings.settings_version < SETTINGS_VERSION;
                    (settings, needs_migration)
                }
                Err(error) => {
                    quarantine_corrupt(&path, &error);
                    (Settings::default(), false)
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                (Settings::default(), false)
            }
            Err(error) => {
                eprintln!("读取设置文件失败（{}）：{error}", path.display());
                (Settings::default(), false)
            }
        };
        value.clamp();
        let store = Self { path, value };
        if should_save {
            if let Err(error) = store.persist(&store.value) {
                eprintln!("保存迁移后的设置失败：{error}");
            }
        }
        store
    }

    pub fn update(&mut self, next: Settings) -> Result<Settings, String> {
        let mut next = next;
        next.clamp();
        // Persist first: a failed write must not leave the in-memory value ahead
        // of the file, or the next successful save would leak it to disk.
        self.persist(&next)?;
        self.value = next.clone();
        Ok(next)
    }

    fn persist(&self, value: &Settings) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let text = serde_json::to_string_pretty(value).map_err(|error| error.to_string())?;
        let temp = self.path.with_extension("tmp");
        std::fs::write(&temp, text).map_err(|error| error.to_string())?;
        std::fs::rename(&temp, &self.path).map_err(|error| {
            let _ = std::fs::remove_file(&temp);
            error.to_string()
        })
    }
}

/// Moves an unparseable settings file aside so its contents stay recoverable.
fn quarantine_corrupt(path: &Path, error: &serde_json::Error) {
    let backup = path.with_extension("corrupt");
    match std::fs::rename(path, &backup) {
        Ok(()) => eprintln!(
            "设置文件解析失败（{error}），已备份到 {} 并改用默认设置",
            backup.display()
        ),
        Err(rename_error) => eprintln!(
            "设置文件解析失败（{error}），备份到 {} 也失败：{rename_error}",
            backup.display()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Settings, SettingsStore, DEFAULT_SPEECH_STYLE, LEGACY_DEFAULT_SPEECH_STYLE,
        SETTINGS_VERSION,
    };

    #[test]
    fn default_thinking_mode_is_on_medium() {
        let settings = Settings::default();
        assert_eq!(settings.thinking_mode, "on");
        assert_eq!(settings.reasoning_effort, "medium");
        assert_eq!(settings.effective_reasoning_effort(), Some("medium"));
    }

    #[test]
    fn mosaic_adult_defaults_on() {
        // 安全默认：18+ 标记产物默认打码，用户可在设置或资源目录关闭。
        assert!(Settings::default().mosaic_adult);
    }

    #[test]
    fn sidebar_width_defaults_and_clamps() {
        assert_eq!(Settings::default().sidebar_width, 220.0);
        let mut low = Settings {
            sidebar_width: 100.0,
            ..Default::default()
        };
        low.clamp();
        assert_eq!(low.sidebar_width, 180.0);
        let mut high = Settings {
            sidebar_width: 500.0,
            ..Default::default()
        };
        high.clamp();
        assert_eq!(high.sidebar_width, 320.0);
        // 旧设置文件缺键时走容器级 serde 默认，而不是 0。
        let parsed: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed.sidebar_width, 220.0);
    }

    #[test]
    fn sampling_defaults_follow_the_published_values() {
        let settings = Settings::default();
        assert_eq!(settings.temperature, 1.0);
        assert_eq!(settings.top_p, 0.95);
        assert_eq!(settings.top_k, 20);
        assert_eq!(settings.min_p, 0.0);
        assert_eq!(settings.presence_penalty, 0.0);
        assert_eq!(settings.repetition_penalty, 1.0);
    }

    #[test]
    fn legacy_settings_gain_the_new_sampling_defaults() {
        let legacy: Settings =
            serde_json::from_str(r#"{"temperature":0.7,"topP":0.95,"maxTokens":0}"#).unwrap();
        // A value the file already holds is kept; only the new fields default.
        assert_eq!(legacy.temperature, 0.7);
        assert_eq!(legacy.top_k, 20);
        assert_eq!(legacy.min_p, 0.0);
        assert_eq!(legacy.presence_penalty, 0.0);
        assert_eq!(legacy.repetition_penalty, 1.0);
        assert_eq!(
            legacy.default_persona_id.as_deref(),
            Some(crate::personas::DEFAULT_PERSONA_ID)
        );
        assert_eq!(
            legacy.active_voice_id.as_deref(),
            Some(crate::voices::DEFAULT_VOICE_ID)
        );
        assert_eq!(legacy.speech_style, DEFAULT_SPEECH_STYLE);
        assert_eq!(legacy.settings_version, 0);
    }

    #[test]
    fn clamp_accepts_only_the_two_tray_icon_modes() {
        let mut settings = Settings {
            tray_icon: "menubar-only".into(),
            ..Default::default()
        };
        settings.clamp();
        assert_eq!(settings.tray_icon, "dock+menubar");

        let dock = Settings {
            tray_icon: "dock".into(),
            ..Default::default()
        };
        assert_eq!(dock.tray_icon, "dock");
        assert_eq!(Settings::default().tray_icon, "dock+menubar");
    }

    #[test]
    fn clamp_accepts_midou_accents_and_migrates_legacy_presets() {
        for accent in [
            "ember", "cobalt", "emerald", "violet", "rose", "cyan", "graphite",
        ] {
            let mut settings = Settings {
                accent_preset: accent.into(),
                ..Default::default()
            };
            settings.clamp();
            assert_eq!(settings.accent_preset, accent);
        }
        for (legacy, expected) in [
            ("peach", "ember"),
            ("teal", "emerald"),
            ("indigo", "cobalt"),
            ("custom", "violet"),
            ("unknown", "violet"),
        ] {
            let mut settings = Settings {
                accent_preset: legacy.into(),
                ..Default::default()
            };
            settings.clamp();
            assert_eq!(settings.accent_preset, expected);
        }
    }

    #[test]
    fn clamp_keeps_sampling_values_servable() {
        let mut settings = Settings {
            temperature: 9.0,
            top_p: 0.0,
            top_k: -4,
            min_p: 2.0,
            presence_penalty: -5.0,
            repetition_penalty: 0.0,
            ..Default::default()
        };
        settings.clamp();
        assert_eq!(settings.temperature, 2.0);
        assert_eq!(settings.top_p, 0.01);
        assert_eq!(settings.top_k, 0);
        assert_eq!(settings.min_p, 1.0);
        assert_eq!(settings.presence_penalty, -2.0);
        assert_eq!(settings.repetition_penalty, 0.1);
    }

    #[test]
    fn clamp_migrates_automatic_and_normalizes_effort() {
        let mut legacy = Settings {
            thinking_mode: "automatic".into(),
            reasoning_effort: "unknown".into(),
            ..Default::default()
        };
        legacy.clamp();
        assert_eq!(legacy.thinking_mode, "on");
        assert_eq!(legacy.reasoning_effort, "medium");

        let mut off = Settings {
            thinking_mode: "off".into(),
            reasoning_effort: "high".into(),
            ..Default::default()
        };
        off.clamp();
        assert_eq!(off.thinking_mode, "off");
        assert_eq!(off.reasoning_effort, "high");
    }

    #[test]
    fn effective_reasoning_effort_maps_all_levels() {
        let mut settings = Settings {
            thinking_mode: "off".into(),
            ..Default::default()
        };
        assert_eq!(settings.effective_reasoning_effort(), Some("none"));

        settings.thinking_mode = "on".into();
        for effort in ["low", "medium", "high", "xhigh"] {
            settings.reasoning_effort = effort.into();
            assert_eq!(settings.effective_reasoning_effort(), Some(effort));
        }
    }

    #[test]
    fn default_persona_id_always_falls_back_to_mina() {
        let defaults = Settings::default();
        assert_eq!(
            defaults.default_persona_id.as_deref(),
            Some(crate::personas::DEFAULT_PERSONA_ID)
        );

        let legacy: Settings = serde_json::from_str(r#"{"temperature":0.8}"#).unwrap();
        assert_eq!(
            legacy.default_persona_id.as_deref(),
            Some(crate::personas::DEFAULT_PERSONA_ID)
        );

        let mut blank = Settings {
            default_persona_id: Some("   ".into()),
            ..Default::default()
        };
        blank.clamp();
        assert_eq!(
            blank.default_persona_id.as_deref(),
            Some(crate::personas::DEFAULT_PERSONA_ID)
        );

        let mut valid = Settings {
            default_persona_id: Some(" custom-persona ".into()),
            ..Default::default()
        };
        valid.clamp();
        assert_eq!(valid.default_persona_id.as_deref(), Some("custom-persona"));
    }

    #[test]
    fn active_voice_id_defaults_to_mina_and_clamps_blank() {
        let defaults = Settings::default();
        assert_eq!(
            defaults.active_voice_id.as_deref(),
            Some(crate::voices::DEFAULT_VOICE_ID)
        );

        let legacy: Settings = serde_json::from_str(r#"{"speechStyle":"custom"}"#).unwrap();
        assert_eq!(
            legacy.active_voice_id.as_deref(),
            Some(crate::voices::DEFAULT_VOICE_ID)
        );

        let mut blank = Settings {
            active_voice_id: Some("   ".into()),
            ..Default::default()
        };
        blank.clamp();
        assert_eq!(blank.active_voice_id, None);

        let mut valid = Settings {
            active_voice_id: Some(" gentle ".into()),
            ..Default::default()
        };
        valid.clamp();
        assert_eq!(valid.active_voice_id.as_deref(), Some("gentle"));
    }

    #[test]
    fn legacy_defaults_migrate_once_and_custom_choices_survive() {
        let legacy = serde_json::json!({
            "defaultPersonaId": null,
            "activeVoiceId": "yujie",
            "speechStyle": LEGACY_DEFAULT_SPEECH_STYLE,
            "settingsVersion": 0,
        });
        let mut migrated: Settings = serde_json::from_value(legacy).unwrap();
        migrated.clamp();
        assert_eq!(
            migrated.default_persona_id.as_deref(),
            Some(crate::personas::DEFAULT_PERSONA_ID)
        );
        assert_eq!(
            migrated.active_voice_id.as_deref(),
            Some(crate::voices::DEFAULT_VOICE_ID)
        );
        assert_eq!(migrated.speech_style, DEFAULT_SPEECH_STYLE);
        assert_eq!(migrated.settings_version, SETTINGS_VERSION);

        // Once migrated, explicitly choosing the old preset must stick.
        migrated.active_voice_id = Some("yujie".into());
        migrated.speech_style = LEGACY_DEFAULT_SPEECH_STYLE.into();
        migrated.clamp();
        assert_eq!(migrated.active_voice_id.as_deref(), Some("yujie"));
        assert_eq!(migrated.speech_style, LEGACY_DEFAULT_SPEECH_STYLE);

        let legacy_custom = serde_json::json!({
            "defaultPersonaId": "custom-persona",
            "activeVoiceId": "loli",
            "speechStyle": "萝莉音色",
            "settingsVersion": 0,
        });
        let mut custom: Settings = serde_json::from_value(legacy_custom).unwrap();
        custom.clamp();
        assert_eq!(custom.default_persona_id.as_deref(), Some("custom-persona"));
        assert_eq!(custom.active_voice_id.as_deref(), Some("loli"));
        assert_eq!(custom.speech_style, "萝莉音色");
    }

    #[test]
    fn loading_legacy_settings_persists_the_migration_and_drops_old_assistant() {
        let paths = temp_paths();
        std::fs::create_dir_all(&paths.support).unwrap();
        let legacy = serde_json::json!({
            "defaultPersonaId": null,
            "activeVoiceId": "yujie",
            "speechStyle": LEGACY_DEFAULT_SPEECH_STYLE,
            "assistantIdentity": {
                "name": "小闪",
                "imageSeed": 20260421,
                "referenceImages": ["/missing/old.png"]
            }
        });
        std::fs::write(
            paths.settings_file(),
            serde_json::to_string_pretty(&legacy).unwrap(),
        )
        .unwrap();

        let store = SettingsStore::load(&paths);
        assert_eq!(
            store.value.default_persona_id.as_deref(),
            Some(crate::personas::DEFAULT_PERSONA_ID)
        );
        assert_eq!(
            store.value.active_voice_id.as_deref(),
            Some(crate::voices::DEFAULT_VOICE_ID)
        );
        assert_eq!(store.value.settings_version, SETTINGS_VERSION);

        let persisted: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(paths.settings_file()).unwrap()).unwrap();
        assert_eq!(persisted["settingsVersion"], SETTINGS_VERSION);
        assert!(persisted.get("assistantIdentity").is_none());

        let _ = std::fs::remove_dir_all(paths.home);
    }

    fn temp_paths() -> crate::paths::Paths {
        let root = std::env::temp_dir().join(format!("flashcat-settings-{}", uuid::Uuid::new_v4()));
        crate::paths::Paths {
            home: root.clone(),
            support: root.join("support"),
            logs: root.join("logs"),
        }
    }

    #[test]
    fn corrupt_settings_file_is_quarantined_instead_of_reset_in_place() {
        let paths = temp_paths();
        std::fs::create_dir_all(&paths.support).unwrap();
        let path = paths.settings_file();
        let broken = r#"{"temperature":0.7,"topP":"#;
        std::fs::write(&path, broken).unwrap();

        let store = SettingsStore::load(&paths);
        assert_eq!(store.value.temperature, Settings::default().temperature);
        // The unparseable bytes stay recoverable and the live file is gone, so
        // no later save can overwrite what the user had.
        assert!(!path.exists());
        assert_eq!(
            std::fs::read_to_string(path.with_extension("corrupt")).unwrap(),
            broken
        );

        let _ = std::fs::remove_dir_all(paths.home);
    }

    #[test]
    fn update_keeps_memory_when_the_write_fails() {
        let paths = temp_paths();
        // A file where the support directory belongs makes every write fail.
        std::fs::create_dir_all(&paths.home).unwrap();
        std::fs::write(&paths.support, b"not a directory").unwrap();

        let mut store = SettingsStore::load(&paths);
        let before = store.value.temperature;
        let next = Settings {
            temperature: before + 0.5,
            ..store.value.clone()
        };
        assert!(store.update(next).is_err());
        assert_eq!(store.value.temperature, before);

        let _ = std::fs::remove_dir_all(paths.home);
    }
}
