// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

//! Text-to-speech through a dedicated MLX-Serve helper process.
//!
//! The chat model asks for `generate_speech`; the WAV lands next to images and
//! travels on the assistant message, so the transcript shows a playable voice
//! bubble. The helper owns its own port and resident weights: speaking never
//! unloads the foreground chat model, and drawing never unloads the voice.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::models::ModelRow;
use crate::state::AppState;

/// Built-in tool every chat model can call when a speech model is installed.
pub const TOOL_NAME: &str = "generate_speech";

/// The engine that owns the speech capability. MLX-Serve is the only catalog
/// engine with `/v1/audio/speech`.
pub const TTS_ENGINE: &str = "mlx-serve";

/// One turn can ask for a few separate lines; more than this is almost always
/// a tool loop, not a conversation.
pub const MAX_SPEECH_PER_CALL: usize = 4;

/// Built-in fallback voice when the user has not written one in Settings.
/// VoiceDesign checkpoints take the timbre from free-form instructions, so the
/// stored `speechStyle` wins and this only covers an empty setting.
pub const DEFAULT_STYLE: &str = crate::settings::DEFAULT_SPEECH_STYLE;

pub const DEFAULT_LANGUAGE: &str = "Chinese";
pub const DEFAULT_SEED: u64 = 42;
const MAX_SPEECH_CHARS: usize = 3000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneratedSpeech {
    pub paths: Vec<String>,
    pub note: String,
    /// The text actually spoken. The caller uses it as the visible transcript
    /// when the model only called the tool and wrote no prose.
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Variant {
    VoiceDesign,
    CustomVoice,
    Base,
    Kokoro,
    Ming,
    Unknown,
}

/// The installed speech engine, or `None` when its runtime pack is missing.
pub fn tts_engine(state: &AppState) -> Option<String> {
    let packs = state.packs.read();
    let pack = packs.latest(TTS_ENGINE)?;
    pack.descriptor()
        .capabilities
        .iter()
        .any(|capability| capability == "speech")
        .then(|| pack.id.clone())
}

/// Installed speech models, sorted so the default pick is stable across
/// launches (directory read order is not).
pub fn speech_models(state: &AppState) -> Vec<ModelRow> {
    let mut rows = Vec::new();
    if let Some(engine) = tts_engine(state) {
        let layout = crate::models::pack_layout(&state.paths, &engine);
        rows.extend(
            crate::models::installed_models(&state.paths, &engine, layout)
                .into_iter()
                .filter(|row| {
                    row.capabilities
                        .iter()
                        .any(|capability| capability == "speech" || capability == "audio")
                }),
        );
        rows.sort_by(|left, right| left.id.cmp(&right.id));
    }
    rows.extend(provider_speech_models(state));
    rows
}

fn provider_speech_models(state: &AppState) -> Vec<ModelRow> {
    state
        .providers
        .media_models("speech")
        .into_iter()
        .map(|model| ModelRow {
            id: model.model_id,
            engine: format!("provider:{}", model.provider_id),
            name: model.model_name,
            path: String::new(),
            bytes: 0,
            modified: 0.0,
            quantization: None,
            family: None,
            capabilities: model.capabilities,
            shared: false,
        })
        .collect()
}

#[derive(Debug, Clone)]
pub struct SpeechModelInfo {
    pub id: String,
    pub variant: &'static str,
    pub custom_voices: Vec<String>,
    pub is_default: bool,
}

fn variant_label(value: Variant) -> &'static str {
    match value {
        Variant::VoiceDesign => "VoiceDesign",
        Variant::CustomVoice => "CustomVoice",
        Variant::Base => "Base",
        Variant::Kokoro => "Kokoro",
        Variant::Ming => "Ming",
        Variant::Unknown => "Unknown",
    }
}

pub fn speech_model_summary(state: &AppState) -> Vec<SpeechModelInfo> {
    let models = speech_models(state);
    let default_id = default_speech_model(state, &models).map(|row| row.id);
    models
        .into_iter()
        .map(|row| {
            let provider_model = row.engine.starts_with("provider:");
            let kind = variant(&row);
            let custom_voices = if !provider_model && kind == Variant::CustomVoice {
                custom_voices(&row)
            } else {
                Vec::new()
            };
            let is_default = default_id.as_deref() == Some(row.id.as_str());
            SpeechModelInfo {
                id: row.id,
                variant: if provider_model {
                    "Provider"
                } else {
                    variant_label(kind)
                },
                custom_voices,
                is_default,
            }
        })
        .collect()
}

/// The speech model a call should use when it did not name one. The last
/// model served by the helper wins, so a restart reuses the user's choice.
pub fn default_speech_model(state: &AppState, models: &[ModelRow]) -> Option<ModelRow> {
    if let Some(target) = state.providers.defaults().speech {
        let provider_engine = format!("provider:{}", target.provider_id);
        if let Some(row) = models
            .iter()
            .find(|row| row.id == target.model_id && row.engine == provider_engine)
        {
            return Some(row.clone());
        }
    }
    if tts_engine(state).is_some() {
        let slot = crate::engine::runtime::tts_slot(TTS_ENGINE);
        let stored = state.config.read().config(&slot).last_model;
        let resident = state
            .runtime
            .tts_view(TTS_ENGINE)
            .filter(|view| view.is_running())
            .and_then(|view| view.model);
        if let Some(row) = stored
            .and_then(|id| {
                models
                    .iter()
                    .find(|row| row.id == id && !row.engine.starts_with("provider:"))
                    .cloned()
            })
            .or_else(|| {
                resident.and_then(|id| {
                    models
                        .iter()
                        .find(|row| row.id == id && !row.engine.starts_with("provider:"))
                        .cloned()
                })
            })
        {
            return Some(row);
        }
    }
    models
        .iter()
        .find(|row| row.engine.starts_with("provider:"))
        .cloned()
        .or_else(|| models.first().cloned())
}

/// The voice instructions every caller falls back to: the user's Settings
/// value, or the default 米娜娘 description when the field is empty.
pub fn configured_style(state: &AppState) -> String {
    let stored = state.settings.read().value.speech_style.trim().to_string();
    if stored.is_empty() {
        DEFAULT_STYLE.to_string()
    } else {
        stored
    }
}

/// Whether separate sentence requests keep one voice. VoiceDesign designs a
/// voice from the text and description on every request, so a split answer
/// changes timbre between sentences; CustomVoice/Kokoro/Ming pin the speaker,
/// and a Base checkpoint clones the same reference clip each time.
pub fn supports_sentence_streaming(state: &AppState, model: &ModelRow) -> bool {
    let variant = variant(model);
    if variant == Variant::VoiceDesign {
        return false;
    }
    if model.engine.starts_with("provider:") {
        return true;
    }
    match variant {
        Variant::CustomVoice | Variant::Kokoro | Variant::Ming => true,
        Variant::Base => state
            .paths
            .support
            .join("audio")
            .join("voice.wav")
            .is_file(),
        Variant::VoiceDesign | Variant::Unknown => false,
    }
}

/// Function schema handed to models with `tool-use`. `None` means there is no
/// installed speech model, so the tool is not advertised at all.
pub fn tool_definition(models: &[ModelRow], default: Option<&str>) -> Option<Value> {
    let ids = models.iter().map(|row| row.id.clone()).collect::<Vec<_>>();
    let default = default
        .map(str::to_string)
        .or_else(|| ids.first().cloned())?;
    Some(json!({
        "type": "function",
        "function": {
            "name": TOOL_NAME,
            "description": format!(
                "把一段文字合成为本机语音，并作为可播放的语音消息附在你的回复里。只在用户明确要求用语音回答、发语音、读出来或用声音说时调用；普通聊天、写作、代码和解释不要调用，也不要为了展示能力而调用。调用时语音就是主回答：把答案本身完整放进 text；正文只写一句很短的提示（例如“给你语音～”），不要把答案写在正文里却让语音说另一段话。可用模型：{}。",
                ids.join("、")
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "text": {
                        "type": "string",
                        "description": "要朗读的完整回复正文，只放要说出口的话；动作、表情、旁白放进（）或 *...* 会被自动跳过。代码块、链接和 Markdown 也会由本机清理。"
                    },
                    "instructions": {
                        "type": "string",
                        "description": "音色和语气描述，例如“更开心一点、语速稍慢”。省略时使用设置里的默认音色。"
                    },
                    "voice": {
                        "type": "string",
                        "description": "CustomVoice / Kokoro 的内置音色名。省略时用模型默认音色。"
                    },
                    "seed": {
                        "type": "integer",
                        "description": "固定种子可让同一句话的发音更稳定；省略时使用默认种子。"
                    },
                    "model": {
                        "type": "string",
                        "enum": ids,
                        "description": format!("语音模型，默认 {default}")
                    }
                },
                "required": ["text"]
            }
        }
    }))
}

/// System-prompt block. Native engines get the schema above, but the catalog
/// line is still what tells the model the capability exists before the user
/// asks; engines without `tool-use` also need the ```tool wire format.
pub fn guidance(models: &[ModelRow], native: bool) -> String {
    let ids = models
        .iter()
        .map(|row| row.id.as_str())
        .collect::<Vec<_>>()
        .join("、");
    let mut lines = vec![
        "你拥有本机语音能力 generate_speech（已装语音模型）：它会把文字合成为语音消息，直接附在你的回复里。"
            .to_string(),
        "只有用户明确要求「用语音回答 / 发语音 / 读给我听 / 用声音说」时才调用；普通聊天、写作、代码和解释都不要调用，也不要为了展示能力而调用。"
            .to_string(),
        "决定用语音时，先在心里写好要说的完整回复，再把全文放进 text；不要只在正文里说「好的」而不调用，也不要先问「要不要语音」。"
            .to_string(),
        "语音就是主回答：把答案本身放进 text，正文只写一句很短的提示；不要把答案写在正文里，却让语音说另一段话。"
            .to_string(),
        "调用后语音会自动附在回复里；正文不要重复同一段话，最多补一句很短的非语音说明。"
            .to_string(),
        format!("可用语音模型：{ids}。"),
        "默认音色跟随设置里的「语音」音色描述；用户要求换音色、更开心、更软、更慢或换一种语气时，把描述放进 instructions。"
            .to_string(),
        "语音由本机独立的语音引擎生成，不会打断你正在使用的对话模型；第一次调用会加载语音模型，需要更久一些。"
            .to_string(),
    ];
    if !native {
        lines.push(
            "调用格式：```tool\n{\"name\":\"generate_speech\",\"arguments\":{\"text\":\"...\"}}\n```"
                .to_string(),
        );
    }
    lines.join("\n")
}

/// Added to the system prompt while the current conversation's voice switch is
/// on. It keeps the spoken text clean without hiding actions from the reader:
/// stage directions belong in annotations, which `prepare_text` skips.
pub fn voice_reply_guidance() -> String {
    "本对话开启了语音回复：你的正文会边生成边合成为语音，并自动连续播放。不要调用 generate_speech——正文本身就是朗读稿。为了让朗读自然，正文只写要说出口的话，用短句和口语，少用 Markdown（列表、表格、代码块会被语音跳过）；动作、表情、旁白、心理活动不要写成正文叙述，需要展示时放进全角括号（）或星号 *...* 里——语音合成会自动跳过这些标注。需要生成图片时正常调用 generate_images，图片会直接出现在回复里；不要在正文里描述思考过程或工具调用。不要为了语音改变回答内容或语气。"
        .to_string()
}

/// One tool call: resolve the model, synthesize one WAV and report its path.
#[allow(clippy::too_many_arguments)]
pub async fn run_tool(
    state: &Arc<AppState>,
    args: &Value,
    allowance: usize,
    thread_id: &str,
    turn_id: &str,
    cancel: &CancellationToken,
) -> Result<GeneratedSpeech, String> {
    if allowance == 0 {
        return Err(format!(
            "这一轮已经生成 {MAX_SPEECH_PER_CALL} 条语音了，先把语音交给用户。"
        ));
    }
    let raw = args
        .get("text")
        .or_else(|| args.get("input"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "generate_speech 需要 text".to_string())?;
    let text = prepare_text(raw);
    if text.is_empty() {
        return Err("要朗读的文字是空的".into());
    }
    let instructions = args
        .get("instructions")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let voice = args
        .get("voice")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let seed = args.get("seed").and_then(Value::as_u64);
    let hint = args
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());

    synthesize(
        state,
        &text,
        hint,
        instructions,
        voice,
        seed,
        Some((thread_id, turn_id)),
        cancel,
    )
    .await
}

/// Speak the final assistant answer for a conversation with the voice switch
/// on. The caller owns the turn's cancellation token so 停止 also aborts a
/// long synthesis.
pub async fn synthesize_reply(
    state: &Arc<AppState>,
    text: &str,
    cancel: &CancellationToken,
) -> Result<GeneratedSpeech, String> {
    let text = prepare_text(text);
    if text.is_empty() {
        return Err("这条回复没有可朗读的正文".into());
    }
    synthesize(state, &text, None, None, None, None, None, cancel).await
}

/// On-demand synthesis for the per-message speaker button. It uses the same
/// helper/default model as the tool and returns the saved WAV path.
pub async fn synthesize_now(
    state: &Arc<AppState>,
    text: &str,
    instructions: Option<&str>,
    voice: Option<&str>,
    seed: Option<u64>,
) -> Result<String, String> {
    let text = prepare_text(text);
    if text.is_empty() {
        return Err("这段回复没有可朗读的正文".into());
    }
    let cancel = CancellationToken::new();
    let generated =
        synthesize(state, &text, None, instructions, voice, seed, None, &cancel).await?;
    generated
        .paths
        .into_iter()
        .next()
        .ok_or_else(|| "语音没有返回文件".to_string())
}

/// Synthesize a voice preset preview clip for the `voice.preview` tool.
#[allow(clippy::too_many_arguments)]
pub async fn synthesize_preview(
    state: &Arc<AppState>,
    text: &str,
    instructions: Option<&str>,
    voice: Option<&str>,
    seed: Option<u64>,
    allowance: usize,
    thread_id: &str,
    turn_id: &str,
    cancel: &CancellationToken,
) -> Result<GeneratedSpeech, String> {
    if allowance == 0 {
        return Err(format!(
            "这一轮已经生成 {MAX_SPEECH_PER_CALL} 条语音了，先把语音交给用户。"
        ));
    }
    let text = prepare_text(text);
    if text.is_empty() {
        return Err("试听台词是空的".into());
    }
    synthesize(
        state,
        &text,
        None,
        instructions,
        voice,
        seed,
        Some((thread_id, turn_id)),
        cancel,
    )
    .await
}

/// Everything that stays constant across the segments of one spoken reply.
/// Resolving it once means a four-sentence voice answer scans the model
/// catalog and Settings once, not once per sentence.
struct SpeechPlan {
    engine: String,
    model: ModelRow,
    variant: Variant,
    style: Option<String>,
    voice: Option<String>,
    seed: u64,
    reference: Option<String>,
    provider: Option<crate::providers::ResolvedMedia>,
}

fn plan_for(
    state: &AppState,
    model: ModelRow,
    instructions: Option<&str>,
    voice: Option<&str>,
    seed: Option<u64>,
) -> Result<SpeechPlan, String> {
    let variant = variant(&model);
    let active = crate::voices::resolve_active_voice(state);
    let provider_model = model.engine.starts_with("provider:");
    // VoiceDesign / Ming take the timbre from instructions, so the Settings
    // voice applies there. CustomVoice keeps its named voice unless the caller
    // explicitly asks for a style.
    let style = instructions
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| {
            (provider_model
                || matches!(
                    variant,
                    Variant::VoiceDesign | Variant::Ming | Variant::Unknown
                ))
            .then(|| configured_style(state))
        });
    let resolved_voice = voice
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| active.as_ref().and_then(|preset| preset.voice.clone()));
    let resolved_seed = seed
        .or_else(|| active.as_ref().and_then(|preset| preset.seed))
        .unwrap_or(DEFAULT_SEED);
    let provider = if let Some(provider_id) = model.engine.strip_prefix("provider:") {
        if provider_id.is_empty() {
            return Err(format!("无效的提供商引擎：{}", model.engine));
        }
        let hint = format!("provider:{provider_id}/{}", model.id);
        Some(state.providers.resolve_media("speech", Some(&hint))?)
    } else {
        None
    };
    Ok(SpeechPlan {
        engine: if provider_model {
            model.engine.clone()
        } else {
            tts_engine(state).unwrap_or_else(|| TTS_ENGINE.to_string())
        },
        model,
        variant,
        style,
        voice: resolved_voice,
        seed: resolved_seed,
        reference: if provider_model {
            None
        } else {
            reference_audio(state)
        },
        provider,
    })
}

#[allow(clippy::too_many_arguments)]
async fn synthesize(
    state: &Arc<AppState>,
    text: &str,
    model_hint: Option<&str>,
    instructions: Option<&str>,
    voice: Option<&str>,
    seed: Option<u64>,
    turn: Option<(&str, &str)>,
    cancel: &CancellationToken,
) -> Result<GeneratedSpeech, String> {
    let models = speech_models(state);
    if models.is_empty() {
        return Err("还没有可用的语音模型".into());
    }
    let model = model_hint
        .and_then(|wanted| {
            models
                .iter()
                .find(|row| {
                    row.id == wanted
                        || wanted == format!("{}:{}", row.engine, row.id)
                        || wanted == format!("{}/{}", row.engine, row.id)
                })
                .cloned()
        })
        .or_else(|| default_speech_model(state, &models))
        .ok_or_else(|| "没有可用的语音模型".to_string())?;
    let plan = plan_for(state, model, instructions, voice, seed)?;
    synthesize_planned(state, &plan, text, turn, cancel, true).await
}

async fn synthesize_planned(
    state: &Arc<AppState>,
    plan: &SpeechPlan,
    text: &str,
    turn: Option<(&str, &str)>,
    cancel: &CancellationToken,
    announce: bool,
) -> Result<GeneratedSpeech, String> {
    let engine = plan.engine.clone();
    let model = plan.model.clone();
    let variant = plan.variant;
    let style = plan.style.clone();
    let voice = plan.voice.clone();
    let seed = plan.seed;
    let reference = plan.reference.clone();
    let provider = plan.provider.clone();
    let provider_mode = provider.is_some();
    let (body, fallback, language) = if provider_mode {
        (Value::Null, Value::Null, String::new())
    } else {
        let body = request_body(
            &model,
            variant,
            text,
            style.as_deref(),
            voice.as_deref(),
            seed,
            reference.as_deref(),
        );
        let fallback = fallback_body(&model, variant, text, style.as_deref(), voice.as_deref());
        let language = body
            .get("language")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        (body, fallback, language)
    };
    let cache_model = if provider_mode {
        format!("{engine}:{}", model.id)
    } else {
        model.id.clone()
    };
    let cache_key = cache_key(
        &cache_model,
        text,
        style.as_deref(),
        voice.as_deref(),
        seed,
        &language,
        reference.as_deref(),
    );
    let audio_dir = state.paths.support.join("audio");
    let cache_dir = audio_dir.join("cache");
    let cache_base = format!("{cache_key:016x}");
    let cached = cache_dir.join(format!("{cache_base}.wav"));
    if provider_mode {
        for extension in ["wav", "mp3", "m4a", "aac", "ogg"] {
            let candidate = cache_dir.join(format!("{cache_base}.{extension}"));
            if let Ok(bytes) = std::fs::read(&candidate) {
                if audio_extension(&bytes).is_some() {
                    return Ok(GeneratedSpeech {
                        note: note_for(&bytes),
                        paths: vec![candidate.display().to_string()],
                        text: text.to_string(),
                    });
                }
            }
        }
    } else if let Ok(bytes) = std::fs::read(&cached) {
        if bytes.starts_with(b"RIFF") && bytes.len() > 44 {
            return Ok(GeneratedSpeech {
                note: note_for(&bytes),
                paths: vec![cached.display().to_string()],
                text: text.to_string(),
            });
        }
    }

    if announce && !provider_mode {
        if let Some((thread_id, turn_id)) = turn {
            state.emit(
                "chat://phase",
                json!({
                    "threadId": thread_id,
                    "turnId": turn_id,
                    "phase": "准备语音模型",
                }),
            );
        }
    }
    let port = if provider_mode {
        None
    } else {
        let view = state
            .runtime
            .prepare_tts_model(state, &engine, &model.id)
            .await?;
        Some(
            view.port
                .ok_or_else(|| "语音引擎没有可用端口".to_string())?,
        )
    };
    if announce {
        if let Some((thread_id, turn_id)) = turn {
            state.emit(
                "chat://phase",
                json!({
                    "threadId": thread_id,
                    "turnId": turn_id,
                    "phase": "正在生成语音",
                }),
            );
        }
    }

    let meter = state
        .meter
        .start(&engine, &model.id, "speech", "MINA", None);
    let result = if let Some(provider) = provider.as_ref() {
        let first = crate::providers::synthesize_speech_request(
            &state.http,
            provider,
            text,
            voice.as_deref(),
            style.as_deref(),
            cancel,
        )
        .await;
        let result = match first {
            Err(error)
                if style.is_some()
                    && (error.contains("HTTP 400") || error.contains("HTTP 422")) =>
            {
                crate::providers::synthesize_speech_request(
                    &state.http,
                    provider,
                    text,
                    voice.as_deref(),
                    None,
                    cancel,
                )
                .await
            }
            other => other,
        };
        result.and_then(|bytes| {
            audio_extension(&bytes)
                .map(|_| bytes)
                .ok_or_else(|| "语音接口返回了无法播放的音频".to_string())
        })
    } else {
        let url = format!(
            "http://127.0.0.1:{}/v1/audio/speech",
            port.unwrap_or_default()
        );
        request_speech(state, &url, &body, &fallback, cancel).await
    };
    match result {
        Ok(bytes) => {
            let _ = state.meter.finish(&meter, 0, 0, 0, None, None);
            std::fs::create_dir_all(&cache_dir).map_err(|error| error.to_string())?;
            let extension = audio_extension(&bytes).unwrap_or("wav");
            let cached = cache_dir.join(format!("{cache_base}.{extension}"));
            // Write through the cache path so a repeat request is instant.
            if std::fs::write(&cached, &bytes).is_err() {
                let path = audio_dir.join(format!("{}.{extension}", uuid::Uuid::new_v4().simple()));
                std::fs::create_dir_all(&audio_dir).map_err(|error| error.to_string())?;
                std::fs::write(&path, &bytes).map_err(|error| error.to_string())?;
                state.log_line(
                    &engine,
                    "info",
                    &format!("语音生成完成 · {} · {}", model.id, note_for(&bytes)),
                );
                return Ok(GeneratedSpeech {
                    note: note_for(&bytes),
                    paths: vec![path.display().to_string()],
                    text: text.to_string(),
                });
            }
            state.log_line(
                &engine,
                "info",
                &format!("语音生成完成 · {} · {}", model.id, note_for(&bytes)),
            );
            Ok(GeneratedSpeech {
                note: note_for(&bytes),
                paths: vec![cached.display().to_string()],
                text: text.to_string(),
            })
        }
        Err(error) => {
            let _ = state
                .meter
                .finish(&meter, 0, 0, 0, None, Some(error.clone()));
            Err(error)
        }
    }
}

/// Chunking knobs. The first segment may be short so the voice starts as soon
/// as one sentence exists; later segments get a little more room for prosody.
const FIRST_CHUNK_CHARS: usize = 6;
const MIN_CHUNK_CHARS: usize = 12;
const MAX_CHUNK_CHARS: usize = 80;

#[derive(Default)]
pub struct PipelinedSpeech {
    pub paths: Vec<String>,
    pub note: Option<String>,
    /// Whether at least one segment reached the native player. The caller skips
    /// the end-of-turn autoplay when the stream already spoke.
    pub played: bool,
}

enum PipelineJob {
    Warm,
    Speak(String),
}

/// Speaks a voice reply while the chat model is still writing it: complete
/// sentences go to the TTS helper as soon as they exist, and every finished
/// WAV is queued on the native player. The first sound therefore starts one
/// sentence into the answer instead of after the last one.
///
/// `speak` is false for checkpoints whose voice cannot survive separate
/// requests (VoiceDesign): the helper is still warmed here, but the final
/// answer is synthesized once by the caller.
pub struct SpeechPipeliner {
    sender: Option<mpsc::UnboundedSender<PipelineJob>>,
    handle: Option<JoinHandle<PipelinedSpeech>>,
    chunker: SpeechChunker,
    warmed: bool,
    speak: bool,
}

impl SpeechPipeliner {
    pub fn start(
        state: Arc<AppState>,
        model: ModelRow,
        thread_id: String,
        turn_id: String,
        cancel: CancellationToken,
        speak: bool,
    ) -> Self {
        let (sender, receiver) = mpsc::unbounded_channel();
        let handle = tokio::spawn(run_pipeline(
            state, model, thread_id, turn_id, cancel, receiver,
        ));
        Self {
            sender: Some(sender),
            handle: Some(handle),
            chunker: SpeechChunker::new(),
            warmed: false,
            speak,
        }
    }

    /// Load the helper weights before the first sentence exists, so model
    /// loading overlaps text decoding instead of delaying the first sound.
    pub fn warm(&mut self) {
        if self.warmed {
            return;
        }
        self.warmed = true;
        if let Some(sender) = &self.sender {
            let _ = sender.send(PipelineJob::Warm);
        }
    }

    /// Feed a content delta from the chat stream. The chunker holds partial
    /// sentences and hands over only segments that are safe to speak.
    pub fn push(&mut self, delta: &str) {
        if delta.is_empty() {
            return;
        }
        self.warm();
        if !self.speak {
            return;
        }
        for text in self.chunker.push(delta) {
            if let Some(sender) = &self.sender {
                let _ = sender.send(PipelineJob::Speak(text));
            }
        }
    }

    /// Flush the tail and wait for the queue, returning every WAV in order.
    pub async fn finish(mut self) -> PipelinedSpeech {
        if self.speak {
            for text in self.chunker.flush() {
                if let Some(sender) = &self.sender {
                    let _ = sender.send(PipelineJob::Speak(text));
                }
            }
        }
        self.sender.take();
        let Some(handle) = self.handle.take() else {
            return PipelinedSpeech::default();
        };
        handle.await.unwrap_or_default()
    }
}

impl Drop for SpeechPipeliner {
    fn drop(&mut self) {
        // The turn can end early on an engine error; close the queue and stop
        // any segment that is still being synthesized.
        self.sender.take();
        if let Some(handle) = self.handle.take() {
            handle.abort();
        }
    }
}

async fn run_pipeline(
    state: Arc<AppState>,
    model: ModelRow,
    thread_id: String,
    turn_id: String,
    cancel: CancellationToken,
    mut receiver: mpsc::UnboundedReceiver<PipelineJob>,
) -> PipelinedSpeech {
    let engine = tts_engine(&state).unwrap_or_else(|| TTS_ENGINE.to_string());
    let provider_model = model.engine.starts_with("provider:");
    // Resolve the speech plan lazily on the first spoken sentence so round-1
    // voice tools (`voice.create` / `voice.update` / `voice.switch`) apply to
    // the streamed reply in the same turn.
    let mut plan: Option<SpeechPlan> = None;
    let mut out = PipelinedSpeech::default();
    let mut prepared = false;
    let mut failures = 0usize;
    while let Some(job) = receiver.recv().await {
        if cancel.is_cancelled() {
            break;
        }
        if !provider_model && !prepared {
            if let Err(error) = state
                .runtime
                .prepare_tts_model(&state, &engine, &model.id)
                .await
            {
                state.log_line("tts", "warning", &format!("语音模型准备失败：{error}"));
                break;
            }
            prepared = true;
        }
        let PipelineJob::Speak(text) = job else {
            continue;
        };
        let text = prepare_text(&text);
        if text.is_empty() {
            continue;
        }
        if plan.is_none() {
            match plan_for(&state, model.clone(), None, None, None) {
                Ok(created) => plan = Some(created),
                Err(error) => {
                    state.log_line("tts", "warning", &format!("语音模型解析失败：{error}"));
                    break;
                }
            }
        }
        let current_plan = plan.as_ref().expect("speech plan was initialized");
        match synthesize_planned(
            &state,
            current_plan,
            &text,
            Some((&thread_id, &turn_id)),
            &cancel,
            false,
        )
        .await
        {
            Ok(speech) => {
                failures = 0;
                let Some(path) = speech.paths.into_iter().next() else {
                    continue;
                };
                out.note = Some(speech.note.clone());
                out.paths.push(path.clone());
                // This reply takes over the speaker; later segments queue
                // behind the one already playing.
                if !out.played {
                    state.tts_player.interrupt(&state);
                }
                match state.tts_player.enqueue(&state, &path) {
                    Ok(()) => out.played = true,
                    Err(error) => {
                        state.log_line("tts", "warning", &format!("语音播放失败：{error}"))
                    }
                }
                state.emit(
                    "chat://speech",
                    json!({
                        "threadId": thread_id,
                        "turnId": turn_id,
                        "index": out.paths.len() - 1,
                        "path": path,
                        "note": speech.note,
                        "text": speech.text,
                    }),
                );
            }
            Err(error) => {
                if cancel.is_cancelled() {
                    break;
                }
                failures += 1;
                state.log_line("tts", "warning", &format!("语音分句合成失败：{error}"));
                // A broken helper should not keep one request per sentence.
                if failures >= 2 {
                    break;
                }
            }
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChunkMode {
    /// Start of a line: the next few characters decide whether this is a
    /// fence, code content, or prose.
    Probe,
    Text,
    /// Inside a fenced block: drop the whole line.
    Skip,
    /// Inside `<tool_call>…</tool_call>`: wire format, never speak it.
    ToolCall,
}

/// Turns streamed assistant prose into speakable segments. Cuts only at
/// sentence boundaries (or commas once a segment gets long), never inside
/// parentheses, stage-direction stars, or ``` fenced code, so each segment
/// sounds like a complete phrase.
struct SpeechChunker {
    pending: String,
    probe: String,
    mode: ChunkMode,
    fenced: bool,
    /// Last characters seen while skipping a tool call, used to find the
    /// closing `</tool_call>` across delta boundaries.
    close_probe: String,
    /// Open （ ( 【 [ 「 depth; never cut inside an annotation.
    depth: i32,
    /// Unpaired `*` marks a stage direction such as `*偷笑*`.
    stars: usize,
    cut_ready: bool,
    emitted: usize,
}

impl SpeechChunker {
    fn new() -> Self {
        Self {
            pending: String::new(),
            probe: String::new(),
            mode: ChunkMode::Probe,
            fenced: false,
            close_probe: String::new(),
            depth: 0,
            stars: 0,
            cut_ready: false,
            emitted: 0,
        }
    }

    fn push(&mut self, delta: &str) -> Vec<String> {
        let mut out = Vec::new();
        for ch in delta.chars() {
            if ch == '\r' {
                continue;
            }
            match self.mode {
                ChunkMode::Skip => {
                    if ch == '\n' {
                        self.start_line();
                    }
                }
                ChunkMode::ToolCall => {
                    self.close_probe.push(ch);
                    if self.close_probe.ends_with("</tool_call>") {
                        self.close_probe.clear();
                        self.mode = ChunkMode::Text;
                        continue;
                    }
                    if self.close_probe.chars().count() > 32 {
                        self.close_probe = self
                            .close_probe
                            .chars()
                            .rev()
                            .take(12)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect();
                    }
                }
                ChunkMode::Probe => {
                    if ch == '\n' {
                        let probe = std::mem::take(&mut self.probe);
                        if !self.fenced {
                            for ch in probe.chars() {
                                self.push_text(ch, &mut out);
                            }
                            self.push_text('\n', &mut out);
                        }
                        self.start_line();
                        continue;
                    }
                    self.probe.push(ch);
                    if self.probe.trim_start().starts_with("```") {
                        // Opening or closing fence; drop the rest of the line
                        // (the language tag) and stay out of the code block.
                        self.fenced = !self.fenced;
                        self.probe.clear();
                        self.mode = ChunkMode::Skip;
                        continue;
                    }
                    let undecided =
                        self.probe.len() < 8 && self.probe.chars().all(|ch| ch == ' ' || ch == '`');
                    if undecided {
                        continue;
                    }
                    self.mode = if self.fenced {
                        ChunkMode::Skip
                    } else {
                        ChunkMode::Text
                    };
                    if self.fenced {
                        self.probe.clear();
                    } else {
                        let probe = std::mem::take(&mut self.probe);
                        for ch in probe.chars() {
                            self.push_text(ch, &mut out);
                        }
                    }
                }
                ChunkMode::Text => {
                    self.push_text(ch, &mut out);
                    if ch == '\n' {
                        self.start_line();
                    }
                }
            }
        }
        self.cut_if_ready(&mut out);
        out
    }

    fn flush(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        self.cut_ready = false;
        self.cut(&mut out);
        out
    }

    fn start_line(&mut self) {
        self.probe.clear();
        self.mode = ChunkMode::Probe;
    }

    fn min_chars(&self) -> usize {
        if self.emitted == 0 {
            FIRST_CHUNK_CHARS
        } else {
            MIN_CHUNK_CHARS
        }
    }

    fn push_text(&mut self, ch: char, out: &mut Vec<String>) {
        if self.cut_ready && !is_speech_tail(ch) {
            self.cut(out);
        }
        self.pending.push(ch);
        if self.pending.ends_with("<tool_call>") {
            // Drop the opening tag, flush any prose before it, and keep the
            // rest of the call out of the spoken text.
            self.pending
                .truncate(self.pending.len() - "<tool_call>".len());
            if self.cut_ready {
                self.cut(out);
            }
            self.cut_ready = false;
            self.mode = ChunkMode::ToolCall;
            self.close_probe.clear();
            return;
        }
        match ch {
            '（' | '(' | '【' | '[' | '「' | '『' => self.depth += 1,
            '）' | ')' | '】' | ']' | '」' | '』' => self.depth = (self.depth - 1).max(0),
            '*' => self.stars ^= 1,
            _ => {}
        }
        if self.depth == 0 && self.stars == 0 {
            let length = self.pending.chars().count();
            if length >= self.min_chars() && is_sentence_end(ch) && !ends_with_number(&self.pending)
            {
                self.cut_ready = true;
            }
            if length >= MAX_CHUNK_CHARS {
                self.long_cut(out);
            }
        }
    }

    fn cut_if_ready(&mut self, out: &mut Vec<String>) {
        if self.cut_ready {
            self.cut(out);
        }
    }

    fn cut(&mut self, out: &mut Vec<String>) {
        self.cut_ready = false;
        let text = std::mem::take(&mut self.pending);
        self.depth = 0;
        self.stars = 0;
        if text.trim().is_empty() {
            return;
        }
        self.emitted += 1;
        out.push(text);
    }

    /// A long stretch without sentence punctuation still has to reach the
    /// helper: prefer the last comma before the cap so the cut lands on a
    /// natural pause.
    fn long_cut(&mut self, out: &mut Vec<String>) {
        let mut after_comma: Option<usize> = None;
        for (index, (byte, ch)) in self.pending.char_indices().enumerate() {
            if index >= MAX_CHUNK_CHARS {
                break;
            }
            if index < self.min_chars() {
                continue;
            }
            if matches!(ch, '，' | '、' | ',' | '；' | ';' | '：' | ':') {
                after_comma = Some(byte + ch.len_utf8());
            }
        }
        let split = after_comma.or_else(|| {
            self.pending
                .char_indices()
                .nth(MAX_CHUNK_CHARS)
                .map(|(byte, _)| byte)
        });
        let Some(split) = split else {
            return;
        };
        let rest = self.pending.split_off(split);
        let text = std::mem::replace(&mut self.pending, rest);
        self.cut_ready = false;
        if text.trim().is_empty() {
            return;
        }
        self.emitted += 1;
        out.push(text);
    }
}

/// Punctuation that belongs to the sentence that just ended. Keeping it in the
/// same segment avoids a lone closing quote becoming its own TTS request.
fn is_speech_tail(ch: char) -> bool {
    matches!(
        ch,
        '”' | '’'
            | '」'
            | '』'
            | '）'
            | ')'
            | '】'
            | ']'
            | '》'
            | '…'
            | '。'
            | '！'
            | '？'
            | '!'
            | '?'
            | '；'
            | ';'
            | '.'
    )
}

fn is_sentence_end(ch: char) -> bool {
    matches!(
        ch,
        '。' | '！' | '？' | '；' | '!' | '?' | ';' | '…' | '\n' | '.'
    )
}

/// "1.5" and "3.14" are numbers, not the end of a sentence.
fn ends_with_number(pending: &str) -> bool {
    let mut chars = pending.chars().rev();
    if chars.next() != Some('.') {
        return false;
    }
    chars.next().map(|ch| ch.is_ascii_digit()).unwrap_or(false)
}

async fn request_speech(
    state: &Arc<AppState>,
    url: &str,
    body: &Value,
    fallback: &Value,
    cancel: &CancellationToken,
) -> Result<Vec<u8>, String> {
    let (status, bytes, text) = send_speech(state, url, body, cancel).await?;
    if status.is_success() {
        return decode_audio(&bytes, &text);
    }
    // Some checkpoints reject optional fields (instructions on a 0.6B
    // CustomVoice, voice on a Base pack). Retry once with the smallest body
    // that still expresses this variant, then report the original error.
    if status.as_u16() == 400 || status.as_u16() == 422 {
        let (retry_status, retry_bytes, retry_text) =
            send_speech(state, url, fallback, cancel).await?;
        if retry_status.is_success() {
            return decode_audio(&retry_bytes, &retry_text);
        }
        return Err(format!(
            "语音引擎返回 {}：{}",
            retry_status.as_u16(),
            retry_text.chars().take(400).collect::<String>()
        ));
    }
    Err(format!(
        "语音引擎返回 {}：{}",
        status.as_u16(),
        text.chars().take(400).collect::<String>()
    ))
}

async fn send_speech(
    state: &Arc<AppState>,
    url: &str,
    body: &Value,
    cancel: &CancellationToken,
) -> Result<(reqwest::StatusCode, Vec<u8>, String), String> {
    let response = tokio::select! {
        _ = cancel.cancelled() => return Err("已取消".into()),
        result = state
            .http
            .post(url)
            .json(body)
            .timeout(Duration::from_secs(600))
            .send() => {
            result.map_err(|error| format!("请求语音引擎失败：{error}"))?
        }
    };
    let status = response.status();
    let bytes = response
        .bytes()
        .await
        .map_err(|error| format!("读取语音响应失败：{error}"))?
        .to_vec();
    let text = if bytes.starts_with(b"RIFF") {
        String::new()
    } else {
        String::from_utf8_lossy(&bytes).to_string()
    };
    Ok((status, bytes, text))
}

fn decode_audio(bytes: &[u8], text: &str) -> Result<Vec<u8>, String> {
    if bytes.starts_with(b"RIFF") {
        return Ok(bytes.to_vec());
    }
    // A streaming request ends with an SSE `complete` payload carrying base64
    // audio. We ask for the raw WAV path, but accepting this shape makes the
    // client robust to engines that always stream media.
    let mut payloads = Vec::new();
    if text.trim_start().starts_with('{') {
        payloads.push(text.trim().to_string());
    } else {
        for line in text.lines() {
            let line = line.trim();
            if let Some(payload) = line.strip_prefix("data:") {
                let payload = payload.trim();
                if payload != "[DONE]" && payload.starts_with('{') {
                    payloads.push(payload.to_string());
                }
            }
        }
    }
    for payload in payloads.iter().rev() {
        let Ok(value) = serde_json::from_str::<Value>(payload) else {
            continue;
        };
        for key in ["data", "audio", "b64_json"] {
            if let Some(encoded) = value.get(key).and_then(Value::as_str) {
                if let Ok(audio) = base64::engine::general_purpose::STANDARD.decode(encoded) {
                    if audio.starts_with(b"RIFF") {
                        return Ok(audio);
                    }
                }
            }
        }
    }
    Err("语音响应里没有 WAV 音频".into())
}

fn audio_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() > 44 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WAVE" {
        return Some("wav");
    }
    if bytes.len() >= 8 && &bytes[4..8] == b"ftyp" {
        return Some("m4a");
    }
    if bytes.starts_with(b"OggS") {
        return Some("ogg");
    }
    if bytes.starts_with(b"ID3") {
        return Some("mp3");
    }
    if bytes.len() >= 2 && bytes[0] == 0xff {
        if matches!(bytes[1], 0xf1 | 0xf9) {
            return Some("aac");
        }
        if bytes[1] & 0xe0 == 0xe0 {
            return Some("mp3");
        }
    }
    None
}

fn request_body(
    model: &ModelRow,
    variant: Variant,
    text: &str,
    style: Option<&str>,
    voice: Option<&str>,
    seed: u64,
    reference: Option<&str>,
) -> Value {
    let mut body = json!({"model": model.id, "input": text});
    match variant {
        Variant::VoiceDesign | Variant::Unknown => {
            body["instructions"] = Value::String(
                style
                    .map(str::to_string)
                    .unwrap_or_else(|| DEFAULT_STYLE.to_string()),
            );
            body["language"] = Value::String(DEFAULT_LANGUAGE.into());
            body["seed"] = json!(seed);
        }
        Variant::CustomVoice => {
            let voices = custom_voices(model);
            let selected = voice
                .map(str::to_string)
                .or_else(|| {
                    voices
                        .iter()
                        .find(|name| name.as_str() == "Serena")
                        .cloned()
                })
                .or_else(|| voices.first().cloned())
                .unwrap_or_else(|| "Serena".into());
            body["voice"] = Value::String(selected);
            body["language"] = Value::String(DEFAULT_LANGUAGE.into());
            body["seed"] = json!(seed);
            if let Some(style) = style {
                body["instructions"] = Value::String(style.to_string());
            }
        }
        Variant::Base => {
            body["language"] = Value::String(DEFAULT_LANGUAGE.into());
            body["seed"] = json!(seed);
            if let Some(reference) = reference {
                body["ref_audio"] = Value::String(reference.to_string());
            }
        }
        Variant::Kokoro => {
            body["voice"] = Value::String(
                voice
                    .map(str::to_string)
                    .unwrap_or_else(|| "zf_xiaoni".into()),
            );
            body["speed"] = json!(1.0);
        }
        Variant::Ming => {
            body["instruction"] = Value::String(
                style
                    .map(str::to_string)
                    .unwrap_or_else(|| DEFAULT_STYLE.to_string()),
            );
            body["language"] = Value::String("zh".into());
            body["seed"] = json!(seed);
        }
    }
    body
}

fn fallback_body(
    model: &ModelRow,
    variant: Variant,
    text: &str,
    style: Option<&str>,
    voice: Option<&str>,
) -> Value {
    let mut body = json!({"model": model.id, "input": text});
    match variant {
        Variant::VoiceDesign | Variant::Unknown => {
            body["instructions"] = Value::String(
                style
                    .map(str::to_string)
                    .unwrap_or_else(|| DEFAULT_STYLE.to_string()),
            );
            body["language"] = Value::String(DEFAULT_LANGUAGE.into());
        }
        Variant::CustomVoice => {
            let voices = custom_voices(model);
            let selected = voice
                .map(str::to_string)
                .or_else(|| {
                    voices
                        .iter()
                        .find(|name| name.as_str() == "Serena")
                        .cloned()
                })
                .or_else(|| voices.first().cloned())
                .unwrap_or_else(|| "Serena".into());
            body["voice"] = Value::String(selected);
            body["language"] = Value::String(DEFAULT_LANGUAGE.into());
        }
        Variant::Base => {
            body["language"] = Value::String(DEFAULT_LANGUAGE.into());
        }
        Variant::Kokoro => {
            body["voice"] = Value::String(
                voice
                    .map(str::to_string)
                    .unwrap_or_else(|| "zf_xiaoni".into()),
            );
        }
        Variant::Ming => {
            body["instruction"] = Value::String(
                style
                    .map(str::to_string)
                    .unwrap_or_else(|| DEFAULT_STYLE.to_string()),
            );
            body["language"] = Value::String("zh".into());
        }
    }
    body
}

fn variant(model: &ModelRow) -> Variant {
    let id = model.id.to_ascii_lowercase();
    let config = std::fs::read_to_string(Path::new(&model.path).join("config.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());
    let kind = config
        .as_ref()
        .and_then(|value| value.get("tts_model_type"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    let model_type = config
        .as_ref()
        .and_then(|value| value.get("model_type"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    if kind.contains("voice_design") || id.contains("voicedesign") || id.contains("voice-design") {
        return Variant::VoiceDesign;
    }
    if kind.contains("custom") || id.contains("customvoice") || id.contains("custom-voice") {
        return Variant::CustomVoice;
    }
    if model_type.contains("kokoro") || id.contains("kokoro") {
        return Variant::Kokoro;
    }
    if model_type.contains("ming") || id.contains("ming-3.0-tts") || id.contains("ming_tts") {
        return Variant::Ming;
    }
    if kind.contains("base") || id.contains("-base") {
        return Variant::Base;
    }
    Variant::Unknown
}

fn custom_voices(model: &ModelRow) -> Vec<String> {
    let text = match std::fs::read_to_string(Path::new(&model.path).join("config.json")) {
        Ok(text) => text,
        Err(_) => return Vec::new(),
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    value
        .pointer("/talker_config/spk_id")
        .and_then(Value::as_object)
        .map(|voices| voices.keys().cloned().collect())
        .unwrap_or_default()
}

fn reference_audio(state: &AppState) -> Option<String> {
    // Optional "design once, clone forever" reference. The UI does not create
    // this yet; dropping a clean voice.wav here lets Base checkpoints reuse a
    // designed voice without another settings surface.
    let path = state.paths.support.join("audio").join("voice.wav");
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() < 44 || bytes.len() > 20 * 1024 * 1024 {
        return None;
    }
    Some(base64::engine::general_purpose::STANDARD.encode(bytes))
}

fn cache_key(
    model: &str,
    text: &str,
    style: Option<&str>,
    voice: Option<&str>,
    seed: u64,
    language: &str,
    reference: Option<&str>,
) -> u64 {
    let mut hasher = DefaultHasher::new();
    model.hash(&mut hasher);
    text.hash(&mut hasher);
    style.hash(&mut hasher);
    voice.hash(&mut hasher);
    seed.hash(&mut hasher);
    language.hash(&mut hasher);
    // A Base checkpoint clones whatever voice.wav holds, so the clip is part of
    // the key: replacing it must not replay audio cached from the old one.
    // Hashing only when a reference exists keeps the no-reference key stable,
    // and a Some value always feeds extra bytes into the hasher.
    if let Some(reference) = reference {
        reference.hash(&mut hasher);
    }
    hasher.finish()
}

/// Stage directions and roleplay annotations are common in chat replies but
/// should never be spoken. These are the cues that mark a parenthetical block
/// as an action rather than a real aside.
const ACTION_CUES: &[&str] = &[
    "笑",
    "哭",
    "叹",
    "哼",
    "咳",
    "沉默",
    "停顿",
    "点头",
    "摇头",
    "歪",
    "眨眼",
    "皱眉",
    "脸红",
    "害羞",
    "生气",
    "开心",
    "难过",
    "委屈",
    "得意",
    "兴奋",
    "紧张",
    "害怕",
    "惊讶",
    "无奈",
    "小声",
    "大声",
    "轻声",
    "低声",
    "嘀咕",
    "嘟囔",
    "想了想",
    "顿了顿",
    "伸懒腰",
    "挥手",
    "抱",
    "亲",
    "摸",
    "拍",
    "揉",
    "挠",
    "戳",
    "碰",
    "搂",
    "牵",
    "捏",
    "踢",
    "跑",
    "跳",
    "转身",
    "看向",
    "盯着",
    "望着",
    "看了看",
    "瞧",
    "瞥",
    "抿嘴",
    "咬唇",
    "吐舌",
    "耸肩",
    "摊手",
    "扶额",
    "捂脸",
    "打字",
    "唱",
    "吃",
    "喝",
    "站",
    "坐",
    "躺",
    "趴",
    "蹲",
    "低头",
    "抬头",
    "回头",
    "瞪",
    "翻白眼",
    "撇嘴",
    "挑眉",
    "呼吸",
    "喘",
    "旁白",
    "动作",
    "表情",
    "语气",
    "舞台",
    "镜头",
    "内心",
    "心想",
    "暗想",
    "os",
    "sigh",
    "laugh",
    "smile",
    "chuckle",
    "giggle",
    "gasp",
    "pause",
    "whisper",
    "murmur",
    "nod",
    "shake",
    "shrug",
    "blush",
    "wink",
    "look",
    "turn",
    "lean",
    "breathe",
    "exhale",
    "cough",
    "smirk",
    "grin",
    "frown",
    "pout",
    "stare",
    "glance",
];

fn is_action_block(inner: &str) -> bool {
    let inner = inner.trim();
    if inner.is_empty() {
        return true;
    }
    if inner.chars().count() > 120 {
        return false;
    }
    if !inner.chars().any(|ch| ch.is_alphanumeric()) {
        return true;
    }
    let lower = inner.to_lowercase();
    ACTION_CUES.iter().any(|cue| {
        if cue.is_ascii() {
            let exact = cue.len() <= 2;
            lower
                .split(|ch: char| !ch.is_ascii_alphanumeric())
                .any(|word| word == *cue || (!exact && word.starts_with(cue)))
        } else {
            lower.contains(cue)
        }
    })
}

/// `*action*` and `**bold**` share a delimiter. Short action-like spans are
/// dropped; emphasis keeps its words and only loses the markers.
fn strip_star_spans(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(start) = rest.find('*') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('*') else {
            out.push_str(&rest[..start]);
            out.push_str(after);
            return out;
        };
        let inner = &after[..end];
        out.push_str(&rest[..start]);
        if !is_action_block(inner) {
            out.push_str(inner);
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

fn strip_span_blocks(line: &str, open: char, close: char, action_only: bool) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(start) = rest.find(open) {
        let after = &rest[start + open.len_utf8()..];
        let Some(end) = after.find(close) else {
            break;
        };
        let inner = &after[..end];
        let end_index = start + open.len_utf8() + end + close.len_utf8();
        let remove = if action_only {
            is_action_block(inner)
        } else {
            inner.chars().count() <= 30 && !inner.contains('\n')
        };
        out.push_str(&rest[..start]);
        if !remove {
            out.push_str(inner);
        }
        rest = &rest[end_index..];
    }
    out.push_str(rest);
    out
}

fn strip_emoji(text: &str) -> String {
    text.chars()
        .filter(|ch| {
            let code = *ch as u32;
            !matches!(
                code,
                0x1F000..=0x1FAFF
                    | 0x2600..=0x27BF
                    | 0x2B00..=0x2BFF
                    | 0xFE00..=0xFE0F
                    | 0x200D
                    | 0x20E3
            )
        })
        .collect()
}

fn tidy_line(line: &str) -> String {
    let mut line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    for (from, to) in [
        ("，，", "，"),
        ("。。", "。"),
        ("！！", "！"),
        ("？？", "？"),
        ("，。", "。"),
        ("，！", "！"),
        ("，？", "？"),
        ("、，", "，"),
        (" ，", "，"),
        (" 。", "。"),
        (" ！", "！"),
        (" ？", "？"),
    ] {
        while line.contains(from) {
            line = line.replace(from, to);
        }
    }
    line.trim().to_string()
}

/// Strip the parts of a chat reply that should not be read aloud: fenced code,
/// inline code ticks, link targets, list/heading markers, and roleplay action
/// annotations. Punctuation stays so the engine still gets sentence boundaries.
fn prepare_text(raw: &str) -> String {
    let mut out = String::new();
    let mut fenced = false;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let mut line = trimmed.to_string();
        while let Some(start) = line.find("![") {
            let Some(end) = line[start..].find("](") else {
                break;
            };
            let end = start + end;
            let Some(close) = line[end..].find(')') else {
                break;
            };
            line.replace_range(start..end + close + 1, "");
        }
        while let Some(start) = line.find('[') {
            let Some(mid) = line[start..].find("](") else {
                break;
            };
            let mid = start + mid;
            let Some(end) = line[mid..].find(')') else {
                break;
            };
            let end = mid + end;
            let label = line[start + 1..mid].to_string();
            line.replace_range(start..end + 1, &label);
        }
        line = line.replace('`', "");
        line = strip_star_spans(&line);
        // Parentheses often hold an action; square/full-width brackets are
        // almost always stage directions, citations or meta notes.
        line = strip_span_blocks(&line, '（', '）', true);
        line = strip_span_blocks(&line, '(', ')', true);
        line = strip_span_blocks(&line, '【', '】', false);
        line = strip_span_blocks(&line, '[', ']', false);
        line = strip_emoji(&line);
        while line.starts_with('#')
            || line.starts_with("- ")
            || line.starts_with("* ")
            || line.starts_with("> ")
            || line.starts_with("| ")
        {
            line = if line.starts_with('#') {
                line.trim_start_matches('#').trim_start().to_string()
            } else {
                line[2..].to_string()
            };
        }
        if line == "---" || line == "***" {
            continue;
        }
        let line = tidy_line(&line);
        if !line.is_empty() {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&line);
        }
    }
    let text = out.trim();
    if text.chars().count() > MAX_SPEECH_CHARS {
        let mut short = text.chars().take(MAX_SPEECH_CHARS).collect::<String>();
        short.push_str("……");
        short
    } else {
        text.to_string()
    }
}

fn note_for(bytes: &[u8]) -> String {
    match wav_duration(bytes) {
        Some(seconds) if seconds >= 1.0 => format!("{seconds:.1} 秒 · 中文"),
        Some(_) => "语音 · 中文".into(),
        None => "语音".into(),
    }
}

fn wav_duration(bytes: &[u8]) -> Option<f64> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let mut position = 12usize;
    let mut byte_rate: Option<f64> = None;
    let mut data_size: Option<usize> = None;
    while position + 8 <= bytes.len() {
        let id = &bytes[position..position + 4];
        let size = u32::from_le_bytes(bytes[position + 4..position + 8].try_into().ok()?) as usize;
        let start = position + 8;
        if start > bytes.len() {
            break;
        }
        if id == b"fmt " && size >= 12 && start + 12 <= bytes.len() {
            byte_rate =
                Some(u32::from_le_bytes(bytes[start + 8..start + 12].try_into().ok()?) as f64);
        }
        if id == b"data" {
            data_size = Some(size.min(bytes.len().saturating_sub(start)));
        }
        position = start.saturating_add(size + (size & 1));
    }
    match (byte_rate, data_size) {
        (Some(rate), Some(size)) if rate > 0.0 => Some(size as f64 / rate),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str) -> ModelRow {
        ModelRow {
            id: id.into(),
            engine: "mlx-serve".into(),
            name: id.into(),
            path: String::new(),
            bytes: 0,
            modified: 0.0,
            quantization: None,
            family: None,
            capabilities: vec!["speech".into()],
            shared: false,
        }
    }

    #[test]
    fn tool_schema_is_only_built_when_a_speech_model_exists() {
        assert!(tool_definition(&[], None).is_none());
        let tool = tool_definition(
            &[model("mlx-community/Qwen3-TTS-12Hz-1.7B-VoiceDesign-8bit")],
            None,
        )
        .unwrap();
        assert_eq!(tool["function"]["name"], TOOL_NAME);
        assert_eq!(tool["function"]["parameters"]["required"][0], "text");
    }

    #[test]
    fn spoken_text_drops_code_and_markdown_but_keeps_punctuation() {
        let text = prepare_text(
            "# 标题\n普通一句。\n```rust\nlet x = 1;\n```\n看[这里](https://example.com)，`inline`。",
        );
        assert!(!text.contains("let x"));
        assert!(!text.contains("https://"));
        assert!(text.contains("普通一句。"));
        assert!(text.contains("看这里"));
    }

    #[test]
    fn action_annotations_are_removed_but_real_asides_stay() {
        let text = prepare_text(
            "（笑）你好呀，*叹气*今天好累。【旁白：她笑了笑】(sighs) 😝 这（真的吗）很重要。",
        );
        assert!(text.contains("你好呀"));
        assert!(text.contains("今天好累"));
        assert!(text.contains("真的吗"));
        assert!(!text.contains("笑"));
        assert!(!text.contains("叹气"));
        assert!(!text.contains("旁白"));
        assert!(!text.contains("sigh"));
        assert!(!text.contains("😝"));
        let long_action = prepare_text(
            "（她轻轻叹了口气，把头发别到耳后，声音放得很软很软，像是在撒娇一样）你好",
        );
        assert_eq!(long_action, "你好");
    }

    #[test]
    fn emphasis_keeps_words_and_only_drops_markers() {
        assert_eq!(prepare_text("这*真的*很重要"), "这真的很重要");
        assert_eq!(prepare_text("**重点**"), "重点");
        assert_eq!(prepare_text("【动作】你好[1]"), "你好");
    }

    #[test]
    fn chunker_speaks_sentences_while_skipping_code() {
        let mut chunker = SpeechChunker::new();
        let mut segments = chunker.push(
            "第一句先说在这里。第二句继续说着。\n```rust\nlet answer = 42;\n```\n最后一句收尾。",
        );
        segments.extend(chunker.flush());
        let joined = segments.join("|");
        assert!(joined.contains("第一句"));
        assert!(joined.contains("第二句"));
        assert!(joined.contains("最后一句"));
        assert!(!joined.contains("answer"));
        assert!(segments.len() >= 2, "{segments:?}");
    }

    #[test]
    fn chunker_never_cuts_inside_annotations() {
        let mut chunker = SpeechChunker::new();
        let text = "他说（这是一个很长很长很长很长很长很长很长很长很长很长很长很长的动作说明）然后继续说话。";
        let mut segments = chunker.push(text);
        segments.extend(chunker.flush());
        for segment in &segments {
            assert_eq!(
                segment.matches('（').count(),
                segment.matches('）').count(),
                "{segment}"
            );
        }
    }

    #[test]
    fn chunker_holds_a_too_short_first_sentence() {
        let mut chunker = SpeechChunker::new();
        assert!(chunker.push("好。").is_empty());
        let segments = chunker.push("那我们开始吧。");
        assert!(!segments.is_empty(), "{segments:?}");
    }

    #[test]
    fn chunker_splits_very_long_unpunctuated_text() {
        let mut chunker = SpeechChunker::new();
        let text = "这是一段没有任何句号的很长很长的话".repeat(12);
        let mut segments = chunker.push(&text);
        segments.extend(chunker.flush());
        assert!(!segments.is_empty());
        assert!(
            segments
                .iter()
                .all(|segment| segment.chars().count() <= MAX_CHUNK_CHARS),
            "{segments:?}"
        );
    }

    #[test]
    fn chunker_never_speaks_a_tool_call_block() {
        let mut chunker = SpeechChunker::new();
        let mut segments = chunker.push(
            "最后一张哦！<tool_call><function=generate_images><parameter=prompts>[\"lying on the sofa. smiling.\"]</parameter></function></tool_call>",
        );
        segments.extend(chunker.push("好啦，画好了。"));
        segments.extend(chunker.flush());
        let spoken = segments.join("");
        assert!(spoken.contains("最后一张哦"), "{spoken}");
        assert!(spoken.contains("好啦，画好了"), "{spoken}");
        assert!(!spoken.contains("tool_call"), "{spoken}");
        assert!(!spoken.contains("generate_images"), "{spoken}");
        assert!(!spoken.contains("lying on the sofa"), "{spoken}");
    }

    #[test]
    fn cache_key_changes_with_the_reference_clip() {
        let key =
            |reference: Option<&str>| cache_key("model", "你好", None, None, 7, "zh", reference);
        assert_eq!(key(None), key(None));
        assert_ne!(key(None), key(Some("clip-a")));
        assert_ne!(key(Some("clip-a")), key(Some("clip-b")));
    }

    #[test]
    fn wav_duration_uses_the_fmt_byte_rate() {
        // 1 second of mono 24 kHz PCM16.
        let data = vec![0u8; 48_000];
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&24_000u32.to_le_bytes());
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
        wav.extend_from_slice(&data);
        let seconds = wav_duration(&wav).unwrap();
        assert!((seconds - 1.0).abs() < 0.001);
    }

    #[test]
    fn provider_audio_formats_get_stable_extensions() {
        let mut wav = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        wav.extend_from_slice(&[0u8; 40]);
        assert_eq!(audio_extension(&wav), Some("wav"));
        assert_eq!(audio_extension(b"ID3\x04\0\0"), Some("mp3"));
        assert_eq!(audio_extension(b"\xff\xfb\x90\x64"), Some("mp3"));
        assert_eq!(audio_extension(b"\xff\xf1\x50\x80"), Some("aac"));
        assert_eq!(audio_extension(b"\0\0\0\x18ftypM4A "), Some("m4a"));
        assert_eq!(audio_extension(b"OggS\0\x02"), Some("ogg"));
        assert_eq!(audio_extension(b"plain text"), None);
    }
}
