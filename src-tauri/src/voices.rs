// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

//! Voice presets for MINA.
//!
//! Stores built-in and user-defined voice presets in `voices.json`. Each
//! preset holds VoiceDesign style instructions plus optional built-in speaker
//! name (`voice`), fixed synthesis `seed`, and an audition `sampleText`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::chat::ToolCall;
use crate::logs::now_seconds;
use crate::paths::Paths;
use crate::settings::Settings;
use crate::state::AppState;

pub const TOOL_LIST: &str = "voice.list";
pub const TOOL_CREATE: &str = "voice.create";
pub const TOOL_UPDATE: &str = "voice.update";
pub const TOOL_SWITCH: &str = "voice.switch";
pub const TOOL_PREVIEW: &str = "voice.preview";

pub const DEFAULT_VOICE_ID: &str = "mina-official";
pub const DEFAULT_SAMPLE_TEXT: &str = "晚上好，今天想聊点什么？";
pub const VALID_GENDERS: &[&str] = &["female", "male", "other"];

const VOICE_DISK_VERSION: u32 = 2;
const MAX_NAME_CHARS: usize = 32;
const MAX_TAGLINE_CHARS: usize = 80;
const MAX_STYLE_CHARS: usize = 1200;
const MAX_VOICE_CHARS: usize = 64;
const MAX_SAMPLE_TEXT_CHARS: usize = 240;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct VoicePreset {
    pub id: String,
    pub name: String,
    pub gender: String,
    pub tagline: String,
    pub style: String,
    pub voice: Option<String>,
    pub seed: Option<u64>,
    pub sample_text: String,
    pub builtin: bool,
    pub created_at: f64,
    pub updated_at: f64,
}

impl Default for VoicePreset {
    fn default() -> Self {
        let now = now_seconds();
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: String::new(),
            gender: "female".into(),
            tagline: String::new(),
            style: String::new(),
            voice: None,
            seed: None,
            sample_text: DEFAULT_SAMPLE_TEXT.into(),
            builtin: false,
            created_at: now,
            updated_at: now,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct VoiceDraft {
    pub name: String,
    pub gender: String,
    pub tagline: String,
    pub style: String,
    pub voice: Option<String>,
    pub seed: Option<u64>,
    pub sample_text: String,
}

pub fn builtin_voices() -> Vec<VoicePreset> {
    let base_time = 1.0;
    vec![
        VoicePreset {
            id: DEFAULT_VOICE_ID.into(),
            name: "米娜娘".into(),
            gender: "female".into(),
            tagline: "清亮 · 灵动 · 星芒猫系".into(),
            style: crate::settings::DEFAULT_SPEECH_STYLE.into(),
            voice: None,
            seed: Some(7_000_127),
            sample_text: "星芒对齐好啦，今天想和我聊点什么？".into(),
            builtin: true,
            created_at: base_time,
            updated_at: base_time,
        },
        VoicePreset {
            id: "yujie".into(),
            name: "御姐".into(),
            gender: "female".into(),
            tagline: "低沉 · 沙哑 · 慢".into(),
            style: "体现四十岁左右成熟御姐的声音：女中音，音色低沉宽厚，胸腔共鸣明显，带一点沙哑烟嗓，语速缓慢从容，不要少女感。".into(),
            voice: None,
            seed: None,
            sample_text: DEFAULT_SAMPLE_TEXT.into(),
            builtin: true,
            created_at: base_time,
            updated_at: base_time,
        },
        VoicePreset {
            id: "loli".into(),
            name: "萝莉".into(),
            gender: "female".into(),
            tagline: "偏高 · 起伏明显 · 软萌".into(),
            style: "体现撒娇稚嫩的萝莉女声，音调偏高且起伏明显，营造出黏人、做作又刻意卖萌的听觉效果。".into(),
            voice: None,
            seed: None,
            sample_text: "哥哥，你今天怎么这么晚才来陪我聊天呀？".into(),
            builtin: true,
            created_at: base_time,
            updated_at: base_time,
        },
        VoicePreset {
            id: "gentle".into(),
            name: "温柔".into(),
            gender: "female".into(),
            tagline: "柔和 · 亲切 · 偏慢".into(),
            style: "体现温柔知性的成年女声，音色柔和干净，语气亲切自然，语速偏慢，像在耳边轻声聊天。".into(),
            voice: None,
            seed: None,
            sample_text: "别着急，慢慢说，我一直在听呢。".into(),
            builtin: true,
            created_at: base_time,
            updated_at: base_time,
        },
        VoicePreset {
            id: "cool".into(),
            name: "清冷".into(),
            gender: "female".into(),
            tagline: "偏冷 · 克制 · 利落".into(),
            style: "体现清冷干练的成年女声，音色偏冷、质感清晰，语调平稳克制，语速干净利落，不带多余的情绪起伏。".into(),
            voice: None,
            seed: None,
            sample_text: "重点只有三个，我直接跟你说。".into(),
            builtin: true,
            created_at: base_time,
            updated_at: base_time,
        },
        VoicePreset {
            id: "anchor-female".into(),
            name: "播报".into(),
            gender: "female".into(),
            tagline: "标准 · 清晰 · 大气".into(),
            style: "体现专业播音女声，标准普通话，吐字清晰、气息稳定，语调自然大气，适合新闻和旁白。".into(),
            voice: None,
            seed: None,
            sample_text: "欢迎收听，接下来为您带来今天的重点内容。".into(),
            builtin: true,
            created_at: base_time,
            updated_at: base_time,
        },
        VoicePreset {
            id: "deep-male".into(),
            name: "低沉".into(),
            gender: "male".into(),
            tagline: "厚实 · 磁性 · 慢".into(),
            style: "体现低沉磁性的成熟男声：低音区，音色厚实温暖，语速从容偏慢，语调平稳，吐字清晰自然。".into(),
            voice: None,
            seed: None,
            sample_text: "夜深了，坐下来歇口气吧。".into(),
            builtin: true,
            created_at: base_time,
            updated_at: base_time,
        },
        VoicePreset {
            id: "youth-male".into(),
            name: "青年".into(),
            gender: "male".into(),
            tagline: "清朗 · 自然 · 轻松".into(),
            style: "体现二十多岁的青年男性，男中音：音色清朗干净，语速适中，语气轻松自然，像日常聊天。".into(),
            voice: None,
            seed: None,
            sample_text: "嗨，今天过得怎么样？有什么新鲜事吗？".into(),
            builtin: true,
            created_at: base_time,
            updated_at: base_time,
        },
        VoicePreset {
            id: "anchor-male".into(),
            name: "播音".into(),
            gender: "male".into(),
            tagline: "标准 · 浑厚 · 稳重".into(),
            style: "体现专业播音男声：标准普通话，中低音区，气息稳定，吐字清晰，语调稳重自然，适合新闻和旁白。".into(),
            voice: None,
            seed: None,
            sample_text: "现在开始为您播报，请注意以下重要信息。".into(),
            builtin: true,
            created_at: base_time,
            updated_at: base_time,
        },
    ]
}

fn truncate_chars(text: &str, max: usize) -> String {
    text.trim().chars().take(max).collect()
}

fn normalize_gender(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    if VALID_GENDERS.contains(&trimmed.as_str()) {
        trimmed
    } else if raw.contains('男') {
        "male".into()
    } else if raw.contains('女') {
        "female".into()
    } else {
        "other".into()
    }
}

pub fn normalize_voice(mut preset: VoicePreset) -> VoicePreset {
    if preset.id.trim().is_empty() {
        preset.id = uuid::Uuid::new_v4().to_string();
    } else {
        preset.id = preset.id.trim().to_string();
    }
    preset.name = truncate_chars(&preset.name, MAX_NAME_CHARS);
    preset.gender = normalize_gender(&preset.gender);
    preset.tagline = truncate_chars(&preset.tagline, MAX_TAGLINE_CHARS);
    preset.style = truncate_chars(&preset.style, MAX_STYLE_CHARS);
    preset.voice = preset
        .voice
        .as_deref()
        .map(|value| truncate_chars(value, MAX_VOICE_CHARS))
        .filter(|value| !value.is_empty());
    preset.seed = preset.seed.filter(|seed| *seed > 0);
    let sample = truncate_chars(&preset.sample_text, MAX_SAMPLE_TEXT_CHARS);
    preset.sample_text = if sample.is_empty() {
        DEFAULT_SAMPLE_TEXT.into()
    } else {
        sample
    };
    preset
}

fn is_builtin_voice_id(id: &str) -> bool {
    builtin_voices().iter().any(|preset| preset.id == id)
}

fn insert_builtin_in_order(items: &mut Vec<VoicePreset>, preset: VoicePreset) {
    let order = builtin_voices();
    let Some(rank) = order.iter().position(|item| item.id == preset.id) else {
        items.push(preset);
        return;
    };
    let insert_at = items
        .iter()
        .position(|item| {
            order
                .iter()
                .position(|candidate| candidate.id == item.id)
                .is_none_or(|existing_rank| existing_rank > rank)
        })
        .unwrap_or(items.len());
    items.insert(insert_at, preset);
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct VoiceDisk {
    version: u32,
    items: Vec<VoicePreset>,
    /// Built-in ids the user deleted. Kept so `load` does not resurrect them.
    deleted_builtins: Vec<String>,
}

impl Default for VoiceDisk {
    fn default() -> Self {
        Self {
            version: VOICE_DISK_VERSION,
            items: Vec::new(),
            deleted_builtins: Vec::new(),
        }
    }
}

pub struct VoiceStore {
    items: Mutex<Vec<VoicePreset>>,
    deleted_builtins: Mutex<Vec<String>>,
    path: PathBuf,
}

impl VoiceStore {
    pub fn load(paths: &Paths) -> Self {
        let path = paths.voices_file();
        let builtins = builtin_voices();
        let (mut items, deleted_builtins, should_save) = match std::fs::read_to_string(&path) {
            Ok(raw) => match serde_json::from_str::<VoiceDisk>(&raw) {
                Ok(disk) => {
                    let mut deleted: Vec<String> = disk
                        .deleted_builtins
                        .into_iter()
                        .map(|id| id.trim().to_string())
                        .filter(|id| !id.is_empty())
                        .collect();
                    deleted.sort();
                    deleted.dedup();
                    let mut existing: Vec<VoicePreset> = disk
                        .items
                        .into_iter()
                        .map(normalize_voice)
                        .filter(|item| !item.name.is_empty())
                        .collect();
                    let mut changed = disk.version < VOICE_DISK_VERSION;
                    for item in &mut existing {
                        let builtin = is_builtin_voice_id(&item.id);
                        if item.builtin != builtin {
                            item.builtin = builtin;
                            changed = true;
                        }
                    }
                    for preset in &builtins {
                        let protected = preset.id == DEFAULT_VOICE_ID;
                        if protected && deleted.iter().any(|id| id == &preset.id) {
                            deleted.retain(|id| id != &preset.id);
                            changed = true;
                        }
                        if !existing.iter().any(|item| item.id == preset.id)
                            && (protected || !deleted.iter().any(|id| id == &preset.id))
                        {
                            insert_builtin_in_order(&mut existing, preset.clone());
                            changed = true;
                        }
                    }
                    (existing, deleted, changed)
                }
                Err(error) => {
                    // Keep the unparseable file (and any custom voices in it)
                    // instead of overwriting it with the built-ins.
                    quarantine_corrupt(&path, &error);
                    (builtins, Vec::new(), false)
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                (builtins, Vec::new(), true)
            }
            Err(error) => {
                eprintln!("读取音色预设文件失败（{}）：{error}", path.display());
                (builtins, Vec::new(), false)
            }
        };
        if items.is_empty() && deleted_builtins.is_empty() {
            items = builtin_voices();
        }
        let store = Self {
            items: Mutex::new(items),
            deleted_builtins: Mutex::new(deleted_builtins),
            path,
        };
        if should_save {
            let _ = store.save();
        }
        store
    }

    pub fn list(&self) -> Vec<VoicePreset> {
        self.items.lock().clone()
    }

    pub fn get(&self, id: &str) -> Option<VoicePreset> {
        self.items.lock().iter().find(|item| item.id == id).cloned()
    }

    pub fn find_by_id_or_name(&self, query: &str) -> Option<VoicePreset> {
        let needle = query.trim();
        if needle.is_empty() {
            return None;
        }
        let guard = self.items.lock();
        guard
            .iter()
            .find(|item| item.id == needle)
            .or_else(|| {
                guard
                    .iter()
                    .find(|item| item.id.eq_ignore_ascii_case(needle))
            })
            .or_else(|| guard.iter().find(|item| item.name == needle))
            .or_else(|| {
                guard
                    .iter()
                    .find(|item| item.name.eq_ignore_ascii_case(needle))
            })
            .cloned()
    }

    pub fn create(&self, draft: VoiceDraft) -> Result<VoicePreset, String> {
        let now = now_seconds();
        let candidate = normalize_voice(VoicePreset {
            id: uuid::Uuid::new_v4().to_string(),
            name: draft.name,
            gender: draft.gender,
            tagline: draft.tagline,
            style: draft.style,
            voice: draft.voice,
            seed: draft.seed,
            sample_text: draft.sample_text,
            builtin: false,
            created_at: now,
            updated_at: now,
        });
        if candidate.name.is_empty() {
            return Err("音色名称不能为空".into());
        }
        if candidate.style.is_empty() && candidate.voice.is_none() {
            return Err("请填写音色描述或内置音色名".into());
        }
        self.mutate(|items, _| {
            items.push(candidate.clone());
            Ok(candidate)
        })
    }

    pub fn update(&self, id: &str, draft: VoiceDraft) -> Result<VoicePreset, String> {
        let now = now_seconds();
        self.mutate(|items, _| {
            let Some(existing) = items.iter_mut().find(|item| item.id == id) else {
                return Err("音色预设不存在".into());
            };
            let next = normalize_voice(VoicePreset {
                id: existing.id.clone(),
                name: draft.name,
                gender: draft.gender,
                tagline: draft.tagline,
                style: draft.style,
                voice: draft.voice,
                seed: draft.seed,
                sample_text: draft.sample_text,
                builtin: existing.builtin || is_builtin_voice_id(&existing.id),
                created_at: existing.created_at,
                updated_at: now,
            });
            if next.name.is_empty() {
                return Err("音色名称不能为空".into());
            }
            if next.style.is_empty() && next.voice.is_none() {
                return Err("请填写音色描述或内置音色名".into());
            }
            *existing = next.clone();
            Ok(next)
        })
    }

    pub fn duplicate(&self, id: &str) -> Result<VoicePreset, String> {
        let now = now_seconds();
        self.mutate(|items, _| {
            let Some(source) = items.iter().find(|item| item.id == id).cloned() else {
                return Err("音色预设不存在".into());
            };
            let suffix = " 副本";
            let base: String = source
                .name
                .chars()
                .take(MAX_NAME_CHARS.saturating_sub(suffix.chars().count()))
                .collect();
            let duplicated = normalize_voice(VoicePreset {
                id: uuid::Uuid::new_v4().to_string(),
                name: format!("{base}{suffix}"),
                gender: source.gender,
                tagline: source.tagline,
                style: source.style,
                voice: source.voice,
                seed: source.seed,
                sample_text: source.sample_text,
                builtin: false,
                created_at: now,
                updated_at: now,
            });
            items.push(duplicated.clone());
            Ok(duplicated)
        })
    }

    pub fn delete(&self, id: &str) -> Result<(), String> {
        self.mutate(|items, _deleted| {
            let Some(pos) = items.iter().position(|item| item.id == id) else {
                return Err("音色预设不存在".into());
            };
            if items[pos].builtin || is_builtin_voice_id(id) {
                return Err("内置音色不可删除，可编辑或恢复默认".into());
            }
            items.remove(pos);
            Ok(())
        })
    }

    /// Restore every built-in voice the user deleted, keeping custom ones.
    pub fn restore_builtins(&self) -> Result<Vec<VoicePreset>, String> {
        self.mutate(|items, deleted| {
            for preset in builtin_voices() {
                if !items.iter().any(|item| item.id == preset.id) {
                    insert_builtin_in_order(items, preset);
                }
            }
            deleted.clear();
            Ok(())
        })?;
        Ok(self.list())
    }

    pub fn reset_builtin(&self, id: &str) -> Result<VoicePreset, String> {
        let Some(template) = builtin_voices().into_iter().find(|item| item.id == id) else {
            return Err("只有内置音色预设可以恢复默认".into());
        };
        let now = now_seconds();
        self.mutate(|items, deleted| {
            deleted.retain(|item| item.as_str() != id);
            let mut next = template;
            next.updated_at = now;
            if let Some(existing) = items.iter_mut().find(|item| item.id == id) {
                next.created_at = existing.created_at;
                *existing = next.clone();
            } else {
                insert_builtin_in_order(items, next.clone());
            }
            Ok(next)
        })
    }

    /// Runs `change` against a copy of the state, writes the copy to disk, and
    /// only then makes it the live state. The store locks stay held across the
    /// write, so a failed save leaves memory untouched and concurrent writers
    /// cannot interleave their snapshots.
    fn mutate<T>(
        &self,
        change: impl FnOnce(&mut Vec<VoicePreset>, &mut Vec<String>) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut items_guard = self.items.lock();
        let mut deleted_guard = self.deleted_builtins.lock();
        let mut items = Vec::clone(&items_guard);
        let mut deleted = Vec::clone(&deleted_guard);
        let value = change(&mut items, &mut deleted)?;
        self.persist(&items, &deleted)?;
        *items_guard = items;
        *deleted_guard = deleted;
        Ok(value)
    }

    fn save(&self) -> Result<(), String> {
        self.mutate(|_, _| Ok(()))
    }

    fn persist(&self, items: &[VoicePreset], deleted_builtins: &[String]) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let disk = VoiceDisk {
            version: VOICE_DISK_VERSION,
            items: items.to_vec(),
            deleted_builtins: deleted_builtins.to_vec(),
        };
        let text = serde_json::to_string_pretty(&disk).map_err(|error| error.to_string())?;
        let temp = self.path.with_extension("tmp");
        std::fs::write(&temp, text).map_err(|error| error.to_string())?;
        std::fs::rename(&temp, &self.path).map_err(|error| {
            let _ = std::fs::remove_file(&temp);
            error.to_string()
        })
    }
}

/// Moves an unparseable voices file aside so its contents stay recoverable.
fn quarantine_corrupt(path: &Path, error: &serde_json::Error) {
    let backup = path.with_extension("corrupt");
    match std::fs::rename(path, &backup) {
        Ok(()) => eprintln!(
            "音色预设文件解析失败（{error}），已备份到 {}",
            backup.display()
        ),
        Err(rename_error) => eprintln!(
            "音色预设文件解析失败（{error}），备份到 {} 也失败：{rename_error}",
            backup.display()
        ),
    }
}

/// Resolve the active voice preset when `settings.active_voice_id` still
/// matches `settings.speech_style` (or `speech_style` is empty). Manual edits
/// to `speechStyle` that diverge from the preset are respected without being
/// overridden by a stale preset's `voice` or `seed`.
pub fn resolve_active_voice(state: &AppState) -> Option<VoicePreset> {
    let (active_id, speech_style) = {
        let settings = state.settings.read();
        (
            settings.value.active_voice_id.clone(),
            settings.value.speech_style.trim().to_string(),
        )
    };
    let id = active_id?;
    let preset = state.voices.get(&id)?;
    if speech_style.is_empty() || preset.style.trim() == speech_style {
        Some(preset)
    } else {
        None
    }
}

pub fn apply_voice_in_settings(
    state: &Arc<AppState>,
    preset: &VoicePreset,
) -> Result<Settings, String> {
    let updated = {
        let mut store = state.settings.write();
        let mut next = store.value.clone();
        next.active_voice_id = Some(preset.id.clone());
        next.speech_style = preset.style.clone();
        store.update(next)?
    };
    state.emit("settings://changed", &updated);
    Ok(updated)
}

pub fn sync_active_voice_if_needed(
    state: &Arc<AppState>,
    updated: &VoicePreset,
) -> Result<(), String> {
    let is_active =
        state.settings.read().value.active_voice_id.as_deref() == Some(updated.id.as_str());
    if !is_active {
        return Ok(());
    }
    let saved = {
        let mut store = state.settings.write();
        let mut next = store.value.clone();
        next.speech_style = updated.style.clone();
        store.update(next)?
    };
    state.emit("settings://changed", &saved);
    Ok(())
}

pub fn is_voice_tool(name: &str) -> bool {
    matches!(
        name,
        TOOL_LIST | TOOL_CREATE | TOOL_UPDATE | TOOL_SWITCH | TOOL_PREVIEW
    )
}

pub fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "type": "function",
            "function": {
                "name": TOOL_LIST,
                "description": "查看 MINA 里已有的音色预设列表以及可用的语音模型信息（型号、架构与内置说话人）。创建或修改音色前先调用此工具。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "id": {
                            "type": "string",
                            "description": "可选：要查看的音色 id 或名称；省略则列出全部音色与模型信息"
                        }
                    }
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": TOOL_CREATE,
                "description": "在 MINA 中新建一个自定义音色预设，并可立即设为当前使用的声音。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "name": {
                            "type": "string",
                            "description": "音色名称（最多 32 字），如「深夜电台」「元气学妹」"
                        },
                        "gender": {
                            "type": "string",
                            "enum": ["female", "male", "other"],
                            "description": "音色分类：female（女声）、male（男声）或 other（其他），默认 female"
                        },
                        "tagline": {
                            "type": "string",
                            "description": "简短声线标签（最多 80 字），如「低沉 · 微哑 · 慢」"
                        },
                        "style": {
                            "type": "string",
                            "description": "写给 VoiceDesign / Ming 模型的声学指令（包含性别年龄、音色质感、语速节奏、情绪底色与负面约束）"
                        },
                        "voice": {
                            "type": "string",
                            "description": "可选：CustomVoice / Kokoro 模型的内置音色名（如 Serena、zf_xiaoni）"
                        },
                        "seed": {
                            "type": "integer",
                            "description": "可选：固定正整数随机种子，用来锁定同一说话人的声线稳定性"
                        },
                        "sampleText": {
                            "type": "string",
                            "description": "可选：该音色的试听台词（最多 240 字）"
                        },
                        "apply": {
                            "type": "boolean",
                            "description": "是否立即切换为当前默认音色（默认 true）"
                        }
                    },
                    "required": ["name", "style"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": TOOL_UPDATE,
                "description": "修改 MINA 中已有的音色预设（内置或自定义均可）。支持局部更新任意字段；传 voice: null 或 seed: null 可清除对应覆写。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "id": {
                            "type": "string",
                            "description": "要修改的音色 id 或名称"
                        },
                        "name": {"type": "string", "description": "新名称"},
                        "gender": {
                            "type": "string",
                            "enum": ["female", "male", "other"]
                        },
                        "tagline": {"type": "string", "description": "新特征标签"},
                        "style": {"type": "string", "description": "更新后的音色声学描述"},
                        "voice": {"type": ["string", "null"], "description": "内置音色名；传 null 可清除"},
                        "seed": {"type": ["integer", "null"], "description": "固定正整数种子；传 null 可清除"},
                        "sampleText": {"type": "string", "description": "试听台词"},
                        "apply": {
                            "type": "boolean",
                            "description": "更新后是否立即切换为当前默认音色（默认 false；若原本就是当前音色会自动同步）"
                        }
                    },
                    "required": ["id"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": TOOL_SWITCH,
                "description": "切换当前使用的语音音色预设，或恢复为默认米娜娘音色。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "id": {
                            "type": "string",
                            "description": "目标音色 id 或名称；传 \"default\" 表示恢复默认米娜娘音色"
                        }
                    },
                    "required": ["id"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": TOOL_PREVIEW,
                "description": "生成一条可播放的语音试听气泡并附在回复里，用来试听新建、修改或指定的音色效果。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "id": {
                            "type": "string",
                            "description": "可选：要试听的音色 id 或名称；省略时使用当前启用音色"
                        },
                        "text": {
                            "type": "string",
                            "description": "可选：要朗读的试听台词；省略时使用该音色的 sampleText 或默认台词"
                        },
                        "style": {
                            "type": "string",
                            "description": "可选：临时覆盖的音色描述（不保存，只用于这次试听）"
                        },
                        "voice": {
                            "type": "string",
                            "description": "可选：临时覆盖的内置音色名"
                        },
                        "seed": {
                            "type": "integer",
                            "description": "可选：临时覆盖的随机种子"
                        }
                    }
                }
            }
        }),
    ]
}

pub fn guidance(native: bool) -> String {
    let mut lines = vec![
        "语音音色管理能力（voice.list / voice.create / voice.update / voice.switch / voice.preview）："
            .to_string(),
        "- 当用户想设计、创建、微调、切换或试听语音音色，或觉得当前声音太尖 / 太嫩 / 漂移 / 像播音腔时，直接用 voice.* 工具创建、修改、切换或试听音色。"
            .to_string(),
        "- 新建或修改音色前先调用 voice.list 查看当前音色和本机已装语音模型；创建或修改后，在未开启自动语音回复时可调用 voice.preview 附上试听气泡。"
            .to_string(),
    ];
    if !native {
        lines.push(
            "需要调用音色工具时输出一个 ```tool 代码块：\n```tool\n{\"name\":\"voice.list\",\"arguments\":{}}\n```"
                .to_string(),
        );
    }
    lines.join("\n")
}

pub struct VoiceToolOutcome {
    pub content: String,
    pub speech: Vec<String>,
    pub speech_note: Option<String>,
    pub speech_text: Option<String>,
}

impl VoiceToolOutcome {
    fn text(content: String) -> Self {
        Self {
            content,
            speech: Vec::new(),
            speech_note: None,
            speech_text: None,
        }
    }
}

fn str_field(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(ToString::to_string)
}

fn non_empty_str_field(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
}

fn opt_string_create(args: &Value, key: &str) -> Option<String> {
    non_empty_str_field(args, key)
}

fn opt_u64_create(args: &Value, key: &str) -> Option<u64> {
    args.get(key).and_then(|value| {
        value.as_u64().filter(|seed| *seed > 0).or_else(|| {
            value
                .as_f64()
                .filter(|f| f.is_finite() && *f > 0.0)
                .map(|f| f.round() as u64)
        })
    })
}

fn opt_string_patch(args: &Value, key: &str, existing: Option<String>) -> Option<String> {
    match args.get(key) {
        None => existing,
        Some(Value::Null) => None,
        Some(Value::String(text)) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        Some(_) => existing,
    }
}

fn opt_u64_patch(args: &Value, key: &str, existing: Option<u64>) -> Option<u64> {
    match args.get(key) {
        None => existing,
        Some(Value::Null) => None,
        Some(value) => value
            .as_u64()
            .filter(|seed| *seed > 0)
            .or_else(|| {
                value
                    .as_f64()
                    .filter(|f| f.is_finite() && *f > 0.0)
                    .map(|f| f.round() as u64)
            })
            .or(existing),
    }
}

fn merge_update_draft(existing: &VoicePreset, args: &Value) -> VoiceDraft {
    let name = non_empty_str_field(args, "name").unwrap_or_else(|| existing.name.clone());
    let gender = non_empty_str_field(args, "gender").unwrap_or_else(|| existing.gender.clone());
    let tagline = match args.get("tagline") {
        Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text.clone(),
        _ => existing.tagline.clone(),
    };
    let style = match args.get("style") {
        Some(Value::String(text)) if !text.trim().is_empty() => text.clone(),
        _ => existing.style.clone(),
    };
    let sample_text = match args.get("sampleText") {
        Some(Value::Null) => DEFAULT_SAMPLE_TEXT.into(),
        Some(Value::String(text)) if !text.trim().is_empty() => text.clone(),
        _ => existing.sample_text.clone(),
    };
    VoiceDraft {
        name,
        gender,
        tagline,
        style,
        voice: opt_string_patch(args, "voice", existing.voice.clone()),
        seed: opt_u64_patch(args, "seed", existing.seed),
        sample_text,
    }
}

fn gender_label(gender: &str) -> &'static str {
    match gender {
        "male" => "男声",
        "female" => "女声",
        _ => "其他",
    }
}

fn format_voice_summary(preset: &VoicePreset, active_id: Option<&str>) -> String {
    let mut badges = Vec::new();
    if active_id == Some(preset.id.as_str()) {
        badges.push("当前使用");
    }
    if preset.builtin {
        badges.push("内置");
    }
    let badge_text = if badges.is_empty() {
        String::new()
    } else {
        format!(" [{}]", badges.join(" · "))
    };
    let mut extras = Vec::new();
    if let Some(voice) = preset.voice.as_deref() {
        extras.push(format!("voice: {voice}"));
    }
    if let Some(seed) = preset.seed {
        extras.push(format!("seed: {seed}"));
    }
    let extra_line = if extras.is_empty() {
        String::new()
    } else {
        format!("\n  参数：{}", extras.join(", "))
    };
    format!(
        "- {} (id: {}, 分类: {}){}\n  标签：{}{}\n  style：{}\n  试听台词：{}",
        preset.name,
        preset.id,
        gender_label(&preset.gender),
        badge_text,
        if preset.tagline.is_empty() {
            "无"
        } else {
            &preset.tagline
        },
        extra_line,
        if preset.style.is_empty() {
            "（未填写）"
        } else {
            &preset.style
        },
        preset.sample_text,
    )
}

fn format_speech_models_section(state: &AppState) -> String {
    let models = crate::tts::speech_model_summary(state);
    if models.is_empty() {
        return "本机语音模型：当前尚未安装语音模型（可在「模型」页安装 VoiceDesign 等语音模型后试听；音色预设仍可先保存）。"
            .into();
    }
    let mut lines = vec![format!("本机已安装语音模型（{} 个）：", models.len())];
    for model in models {
        let mut line = format!(
            "- {}（架构：{}{}）",
            model.id,
            model.variant,
            if model.is_default {
                "，当前默认"
            } else {
                ""
            }
        );
        if !model.custom_voices.is_empty() {
            line.push_str(&format!(
                " · 可用说话人：{}",
                model.custom_voices.join("、")
            ));
        }
        lines.push(line);
    }
    lines.join("\n")
}

fn is_default_voice_token(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("default")
        || trimmed.eq_ignore_ascii_case("none")
        || trimmed == "默认"
        || trimmed == "默认音色"
}

fn emit_voices_changed(state: &Arc<AppState>) {
    let list = state.voices.list();
    state.emit("voices://changed", &list);
}

#[allow(clippy::too_many_arguments)]
pub async fn execute_tool(
    state: &Arc<AppState>,
    thread_id: &str,
    turn_id: &str,
    speech_allowance: usize,
    voice_replies: bool,
    call: &ToolCall,
    cancel: &CancellationToken,
) -> VoiceToolOutcome {
    let args: Value = serde_json::from_str(&call.arguments).unwrap_or(Value::Null);
    match call.name.as_str() {
        TOOL_LIST => {
            let active_id = state.settings.read().value.active_voice_id.clone();
            let speech_style = state.settings.read().value.speech_style.clone();
            if let Some(query) = non_empty_str_field(&args, "id") {
                return match state.voices.find_by_id_or_name(&query) {
                    Some(preset) => VoiceToolOutcome::text(format!(
                        "{}\n\n{}",
                        format_voice_summary(&preset, active_id.as_deref()),
                        format_speech_models_section(state)
                    )),
                    None => {
                        let available: Vec<String> = state
                            .voices
                            .list()
                            .into_iter()
                            .map(|item| format!("{} ({})", item.name, item.id))
                            .collect();
                        VoiceToolOutcome::text(format!(
                            "未找到音色「{query}」。当前可用：{}",
                            available.join("、")
                        ))
                    }
                };
            }
            let list = state.voices.list();
            let active_label = active_id
                .as_deref()
                .and_then(|id| state.voices.get(id))
                .map(|preset| format!("{} ({})", preset.name, preset.id))
                .unwrap_or_else(|| "自定义自由描述".into());
            let mut rows = vec![
                format!(
                    "共有 {} 个音色预设（当前使用：{active_label}）：",
                    list.len()
                ),
                format!("当前设置里的音色描述：{speech_style}"),
            ];
            for item in &list {
                rows.push(format_voice_summary(item, active_id.as_deref()));
            }
            rows.push(String::new());
            rows.push(format_speech_models_section(state));
            VoiceToolOutcome::text(rows.join("\n"))
        }
        TOOL_CREATE => {
            let Some(name) = non_empty_str_field(&args, "name") else {
                return VoiceToolOutcome::text("创建失败：缺少音色名称 name。".into());
            };
            let style = str_field(&args, "style").unwrap_or_default();
            let voice = opt_string_create(&args, "voice");
            if style.trim().is_empty() && voice.is_none() {
                return VoiceToolOutcome::text(
                    "创建失败：缺少音色描述 style（或内置音色 voice）。".into(),
                );
            }
            let draft = VoiceDraft {
                name,
                gender: non_empty_str_field(&args, "gender").unwrap_or_else(|| "female".into()),
                tagline: str_field(&args, "tagline").unwrap_or_default(),
                style,
                voice,
                seed: opt_u64_create(&args, "seed"),
                sample_text: str_field(&args, "sampleText").unwrap_or_default(),
            };
            match state.voices.create(draft) {
                Ok(created) => {
                    emit_voices_changed(state);
                    let apply = args.get("apply").and_then(Value::as_bool).unwrap_or(true);
                    if apply {
                        if let Err(error) = apply_voice_in_settings(state, &created) {
                            return VoiceToolOutcome::text(format!(
                                "已创建音色「{}」（id: {}），但设为当前音色失败：{error}",
                                created.name, created.id
                            ));
                        }
                        return VoiceToolOutcome::text(format!(
                            "已创建音色「{}」（id: {}），并已切换为当前默认音色。",
                            created.name, created.id
                        ));
                    }
                    VoiceToolOutcome::text(format!(
                        "已创建音色「{}」（id: {}）。",
                        created.name, created.id
                    ))
                }
                Err(error) => VoiceToolOutcome::text(format!("创建音色失败：{error}")),
            }
        }
        TOOL_UPDATE => {
            let Some(query) = non_empty_str_field(&args, "id") else {
                return VoiceToolOutcome::text("修改失败：缺少要修改的音色 id。".into());
            };
            let Some(existing) = state.voices.find_by_id_or_name(&query) else {
                return VoiceToolOutcome::text(format!(
                    "修改失败：未找到音色「{query}」，请先调用 voice.list 确认。"
                ));
            };
            let draft = merge_update_draft(&existing, &args);
            match state.voices.update(&existing.id, draft) {
                Ok(updated) => {
                    emit_voices_changed(state);
                    let apply = args.get("apply").and_then(Value::as_bool).unwrap_or(false);
                    if apply {
                        if let Err(error) = apply_voice_in_settings(state, &updated) {
                            return VoiceToolOutcome::text(format!(
                                "已更新音色「{}」（id: {}），但应用到当前设置失败：{error}",
                                updated.name, updated.id
                            ));
                        }
                        return VoiceToolOutcome::text(format!(
                            "已更新音色「{}」（id: {}），并已切换为当前默认音色。",
                            updated.name, updated.id
                        ));
                    }
                    if let Err(error) = sync_active_voice_if_needed(state, &updated) {
                        return VoiceToolOutcome::text(format!(
                            "已更新音色「{}」（id: {}），但同步当前设置失败：{error}",
                            updated.name, updated.id
                        ));
                    }
                    VoiceToolOutcome::text(format!(
                        "已更新音色「{}」（id: {}）。",
                        updated.name, updated.id
                    ))
                }
                Err(error) => VoiceToolOutcome::text(format!("修改音色失败：{error}")),
            }
        }
        TOOL_SWITCH => {
            let Some(raw_id) = str_field(&args, "id") else {
                return VoiceToolOutcome::text("切换失败：缺少目标音色 id。".into());
            };
            let target = if is_default_voice_token(&raw_id) {
                state.voices.get(DEFAULT_VOICE_ID)
            } else {
                state.voices.find_by_id_or_name(&raw_id)
            };
            let Some(target) = target else {
                let available: Vec<String> = state
                    .voices
                    .list()
                    .into_iter()
                    .map(|item| format!("{} ({})", item.name, item.id))
                    .collect();
                return VoiceToolOutcome::text(format!(
                    "切换失败：未找到音色「{}」。当前可用：{}",
                    raw_id.trim(),
                    available.join("、")
                ));
            };
            match apply_voice_in_settings(state, &target) {
                Ok(_) => VoiceToolOutcome::text(format!(
                    "已切换为音色「{}」（id: {}）。",
                    target.name, target.id
                )),
                Err(error) => VoiceToolOutcome::text(format!("切换音色失败：{error}")),
            }
        }
        TOOL_PREVIEW => {
            if voice_replies {
                return VoiceToolOutcome::text(
                    "本对话已开启自动语音回复，最终正文会直接使用已切换的新音色合成播放，不需要调用 voice.preview。直接写出简短的确认或问候语即可。"
                        .into(),
                );
            }
            let target = non_empty_str_field(&args, "id")
                .and_then(|query| state.voices.find_by_id_or_name(&query))
                .or_else(|| resolve_active_voice(state));
            let explicit_id = non_empty_str_field(&args, "id");
            if let Some(query) = explicit_id.as_deref() {
                if target.is_none() {
                    return VoiceToolOutcome::text(format!(
                        "试听失败：未找到音色「{query}」，请先调用 voice.list 确认。"
                    ));
                }
            }
            let text = non_empty_str_field(&args, "text")
                .or_else(|| target.as_ref().map(|item| item.sample_text.clone()))
                .unwrap_or_else(|| DEFAULT_SAMPLE_TEXT.into());
            let style = non_empty_str_field(&args, "style")
                .or_else(|| target.as_ref().map(|item| item.style.clone()));
            let voice = non_empty_str_field(&args, "voice")
                .or_else(|| target.as_ref().and_then(|item| item.voice.clone()));
            let seed = opt_u64_create(&args, "seed")
                .or_else(|| target.as_ref().and_then(|item| item.seed));

            match crate::tts::synthesize_preview(
                state,
                &text,
                style.as_deref(),
                voice.as_deref(),
                seed,
                speech_allowance,
                thread_id,
                turn_id,
                cancel,
            )
            .await
            {
                Ok(generated) => VoiceToolOutcome {
                    content: format!(
                        "试听语音已生成（{}），已作为可播放的语音气泡附在你的回复里。不要重复朗读同一段文字。",
                        generated.note
                    ),
                    speech: generated.paths,
                    speech_note: Some(generated.note),
                    speech_text: Some(generated.text),
                },
                Err(error) => VoiceToolOutcome::text(format!(
                    "试听生成失败：{error}（音色设定已保存在音色库中，安装并启用语音模型后即可播放。）"
                )),
            }
        }
        other => VoiceToolOutcome::text(format!("未知的音色工具：{other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_paths() -> Paths {
        let root = std::env::temp_dir().join(format!("flashcat-voices-{}", uuid::Uuid::new_v4()));
        Paths {
            home: root.clone(),
            support: root.join("support"),
            logs: root.join("logs"),
        }
    }

    #[test]
    fn load_seeds_builtins_and_merges_missing_presets() {
        let paths = temp_paths();
        let store = VoiceStore::load(&paths);
        let list = store.list();
        assert_eq!(list.len(), 9);
        assert!(list.iter().all(|item| item.builtin));
        let default_voice = store.get(DEFAULT_VOICE_ID).unwrap();
        assert_eq!(default_voice.name, "米娜娘");
        assert_eq!(default_voice.style, crate::settings::DEFAULT_SPEECH_STYLE);
        assert_eq!(default_voice.seed, Some(7_000_127));
        assert_eq!(list.first().unwrap().id, DEFAULT_VOICE_ID);
        assert!(paths.voices_file().exists());

        let custom = VoicePreset {
            id: "custom-voice".into(),
            name: "自定义音色".into(),
            style: "测试声线".into(),
            ..Default::default()
        };
        let only_one = builtin_voices().into_iter().take(1).collect::<Vec<_>>();
        let mut partial = only_one;
        partial.push(custom);
        let disk = VoiceDisk {
            version: VOICE_DISK_VERSION,
            items: partial,
            deleted_builtins: Vec::new(),
        };
        std::fs::write(
            paths.voices_file(),
            serde_json::to_string_pretty(&disk).unwrap(),
        )
        .unwrap();

        let reloaded = VoiceStore::load(&paths);
        let reloaded_list = reloaded.list();
        assert_eq!(reloaded_list.len(), 10);
        assert!(reloaded_list.iter().any(|item| item.id == "custom-voice"));
        assert!(reloaded_list.iter().any(|item| item.id == "deep-male"));

        let _ = std::fs::remove_dir_all(paths.home);
    }

    #[test]
    fn crud_duplicate_and_reset_lifecycle() {
        let paths = temp_paths();
        let store = VoiceStore::load(&paths);

        assert!(store.create(VoiceDraft::default()).is_err());

        let created = store
            .create(VoiceDraft {
                name: "深夜电台".into(),
                gender: "男声".into(),
                tagline: "磁性 · 低沉".into(),
                style: "成熟低沉男声".into(),
                voice: Some("Eric".into()),
                seed: Some(20260421),
                sample_text: "晚上好".into(),
            })
            .unwrap();
        assert!(!created.builtin);
        assert_eq!(created.gender, "male");
        assert_eq!(created.voice.as_deref(), Some("Eric"));
        assert_eq!(created.seed, Some(20260421));

        let updated = store
            .update(
                &created.id,
                VoiceDraft {
                    name: "新电台".into(),
                    gender: "other".into(),
                    tagline: "新标签".into(),
                    style: "新的描述".into(),
                    voice: None,
                    seed: None,
                    sample_text: String::new(),
                },
            )
            .unwrap();
        assert_eq!(updated.name, "新电台");
        assert_eq!(updated.gender, "other");
        assert_eq!(updated.voice, None);
        assert_eq!(updated.seed, None);
        assert_eq!(updated.sample_text, DEFAULT_SAMPLE_TEXT);

        let copy = store.duplicate("yujie").unwrap();
        assert!(!copy.builtin);
        assert!(copy.name.ends_with("副本"));

        store
            .update(
                "yujie",
                VoiceDraft {
                    name: "改过的御姐".into(),
                    gender: "female".into(),
                    tagline: "自定义".into(),
                    style: "自定义描述".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(store.get("yujie").unwrap().name, "改过的御姐");

        let reset = store.reset_builtin("yujie").unwrap();
        assert_eq!(reset.name, "御姐");
        assert!(reset.builtin);

        assert!(store.delete("yujie").is_err());
        assert!(store.delete(DEFAULT_VOICE_ID).is_err());
        assert!(store.get("yujie").is_some());
        assert!(store.get(DEFAULT_VOICE_ID).is_some());

        let reloaded = VoiceStore::load(&paths);
        assert!(reloaded.get("yujie").is_some());

        store.delete(&created.id).unwrap();
        store.delete(&copy.id).unwrap();
        assert!(store.get(&created.id).is_none());

        let _ = std::fs::remove_dir_all(paths.home);
    }

    #[test]
    fn default_voice_is_restored_from_tombstone_without_reordering_other_items() {
        let paths = temp_paths();
        std::fs::create_dir_all(&paths.support).unwrap();
        let old_builtin = builtin_voices()
            .into_iter()
            .find(|item| item.id == "yujie")
            .unwrap();
        let custom = VoicePreset {
            id: "custom-voice".into(),
            name: "自定义".into(),
            style: "测试".into(),
            ..Default::default()
        };
        let disk = VoiceDisk {
            version: 1,
            items: vec![old_builtin, custom],
            deleted_builtins: vec!["loli".into(), DEFAULT_VOICE_ID.into()],
        };
        std::fs::write(
            paths.voices_file(),
            serde_json::to_string_pretty(&disk).unwrap(),
        )
        .unwrap();

        let store = VoiceStore::load(&paths);
        let list = store.list();
        let ids: Vec<&str> = list.iter().map(|item| item.id.as_str()).collect();
        assert_eq!(ids.first().copied(), Some(DEFAULT_VOICE_ID));
        assert!(!ids.contains(&"loli"));
        assert!(ids.contains(&"yujie"));
        assert_eq!(ids.last().copied(), Some("custom-voice"));

        let on_disk: VoiceDisk =
            serde_json::from_str(&std::fs::read_to_string(paths.voices_file()).unwrap()).unwrap();
        assert_eq!(on_disk.deleted_builtins, vec!["loli"]);
        assert!(store.delete(DEFAULT_VOICE_ID).is_err());
        assert!(store.delete("yujie").is_err());
        assert!(store.delete("custom-voice").is_ok());

        store.restore_builtins().unwrap();
        assert!(store.get("loli").is_some());
        assert!(store.delete("loli").is_err());
        let _ = std::fs::remove_dir_all(paths.home);
    }

    #[test]
    fn find_by_id_or_name_matches_exact_and_case_insensitive() {
        let paths = temp_paths();
        let store = VoiceStore::load(&paths);

        assert_eq!(store.find_by_id_or_name("yujie").unwrap().id, "yujie");
        assert_eq!(store.find_by_id_or_name("YUJIE").unwrap().id, "yujie");
        assert_eq!(store.find_by_id_or_name(" 御姐 ").unwrap().id, "yujie");
        assert_eq!(
            store.find_by_id_or_name("anchor-female").unwrap().name,
            "播报"
        );
        assert_eq!(store.find_by_id_or_name("播音").unwrap().id, "anchor-male");
        assert!(store.find_by_id_or_name("不存在").is_none());
        assert!(store.find_by_id_or_name("   ").is_none());

        let _ = std::fs::remove_dir_all(paths.home);
    }

    #[test]
    fn merge_update_draft_preserves_omitted_fields_and_clears_nulls() {
        let existing = VoicePreset {
            id: "test".into(),
            name: "原名".into(),
            gender: "female".into(),
            tagline: "原标签".into(),
            style: "原描述".into(),
            voice: Some("Serena".into()),
            seed: Some(123456),
            sample_text: "原台词".into(),
            builtin: false,
            created_at: 1.0,
            updated_at: 1.0,
        };

        let partial = merge_update_draft(&existing, &json!({"name": "新名"}));
        assert_eq!(partial.name, "新名");
        assert_eq!(partial.style, "原描述");
        assert_eq!(partial.voice.as_deref(), Some("Serena"));
        assert_eq!(partial.seed, Some(123456));
        assert_eq!(partial.sample_text, "原台词");

        let cleared = merge_update_draft(
            &existing,
            &json!({"voice": null, "seed": null, "sampleText": null}),
        );
        assert_eq!(cleared.voice, None);
        assert_eq!(cleared.seed, None);
        assert_eq!(cleared.sample_text, DEFAULT_SAMPLE_TEXT);
    }

    #[test]
    fn tool_definitions_and_guidance_expose_all_voice_tools() {
        let defs = tool_definitions();
        let names: Vec<&str> = defs
            .iter()
            .filter_map(|item| item["function"]["name"].as_str())
            .collect();
        assert_eq!(
            names,
            vec![
                TOOL_LIST,
                TOOL_CREATE,
                TOOL_UPDATE,
                TOOL_SWITCH,
                TOOL_PREVIEW
            ]
        );
        assert!(is_voice_tool(TOOL_LIST));
        assert!(is_voice_tool(TOOL_CREATE));
        assert!(is_voice_tool(TOOL_UPDATE));
        assert!(is_voice_tool(TOOL_SWITCH));
        assert!(is_voice_tool(TOOL_PREVIEW));
        assert!(!is_voice_tool("persona.list"));

        let native_guide = guidance(true);
        assert!(native_guide.contains("voice.list"));
        assert!(!native_guide.contains("```tool"));

        let text_guide = guidance(false);
        assert!(text_guide.contains("```tool"));
        assert!(text_guide.contains("voice.list"));
    }

    #[test]
    fn corrupt_voices_file_is_quarantined_instead_of_reseeded() {
        let paths = temp_paths();
        std::fs::create_dir_all(&paths.support).unwrap();
        let path = paths.voices_file();
        let broken = r#"{"version":1,"items":[{"id":"custom-voice","name":"我的"#;
        std::fs::write(&path, broken).unwrap();

        let store = VoiceStore::load(&paths);
        // Built-ins still serve in memory, but the file (and the custom voices
        // inside it) is not overwritten by the seed set.
        assert_eq!(store.list().len(), 9);
        assert!(!path.exists());
        assert_eq!(
            std::fs::read_to_string(path.with_extension("corrupt")).unwrap(),
            broken
        );

        let _ = std::fs::remove_dir_all(paths.home);
    }
}
