// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use futures_util::StreamExt;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::models::ModelRow;
use crate::state::AppState;

/// Built-in tool every chat model can call when the app has an installed image
/// model. Drawing runs on a dedicated MLX-Serve helper process that starts on
/// the first call and stays resident, so the foreground text engine keeps its
/// process and weights untouched. The name matches the native app's tool so
/// prompts and transcripts read the same across branches.
pub const TOOL_NAME: &str = "generate_images";

/// The engine that owns the image capability. MLX-Serve is the only catalog
/// engine with `/v1/images/generations`; keeping the id here makes the
/// capability independent from whichever engine answers the chat.
pub const IMAGE_ENGINE: &str = "mlx-serve";

/// One tool call draws a small set (a storyboard, character turnarounds); more
/// than this floods the transcript and the wait.
pub const MAX_IMAGES_PER_CALL: usize = 4;

/// At most this many image requests run at once. Prompts within one tool call
/// are capped at the same number, so a storyboard never floods the helper.
pub const MAX_CONCURRENT_IMAGES: usize = 4;

const MAX_PROVIDER_IMAGE_BYTES: usize = 40 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReferenceMode {
    #[default]
    Auto,
    Edit,
    Variation,
}

#[derive(Debug, Clone, Default)]
pub struct GenerateOptions<'a> {
    pub model_hint: Option<&'a str>,
    pub reference_paths: Vec<String>,
    pub reference_mode: ReferenceMode,
    pub strength: Option<f64>,
    pub seed: Option<u64>,
    pub size: &'a str,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneratedImage {
    pub paths: Vec<String>,
    pub note: String,
    pub seed: u64,
    pub model: String,
    pub used_reference: bool,
    pub auto_saved_identity: bool,
}

pub fn random_seed() -> u64 {
    ((uuid::Uuid::new_v4().as_u128() as u64) & 0x7fff_ffff).max(1)
}

/// The installed image engine, or `None` when its runtime pack is missing.
/// Capability discovery deliberately ignores the current chat engine: a Splash
/// or MTPLX conversation can draw just as well as an MLX-Serve one.
pub fn image_engine(state: &AppState) -> Option<String> {
    let packs = state.packs.read();
    let pack = packs.latest(IMAGE_ENGINE)?;
    pack.descriptor()
        .capabilities
        .iter()
        .any(|capability| capability == "image")
        .then(|| pack.id.clone())
}

/// Installed image models for the image engine, sorted so the default pick is
/// stable across launches (directory read order is not).
pub fn image_models(state: &AppState) -> Vec<ModelRow> {
    let mut rows = Vec::new();
    if let Some(engine) = image_engine(state) {
        let layout = crate::models::pack_layout(&state.paths, &engine);
        rows.extend(
            crate::models::installed_models(&state.paths, &engine, layout)
                .into_iter()
                .filter(|row| {
                    row.capabilities
                        .iter()
                        .any(|capability| capability == "image")
                }),
        );
        rows.sort_by(|left, right| left.id.cmp(&right.id));
    }
    rows.extend(provider_image_models(state));
    rows
}

fn provider_image_models(state: &AppState) -> Vec<ModelRow> {
    state
        .providers
        .media_models("image")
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

/// The image model a call should use when it did not name one. The last model
/// served by the helper wins, so a startup after a previous session reuses the
/// user's choice even though the picker is not part of the chat model list.
pub fn default_image_model(state: &AppState, models: &[ModelRow]) -> Option<ModelRow> {
    if let Some(target) = state.providers.defaults().image {
        let provider_engine = format!("provider:{}", target.provider_id);
        if let Some(row) = models
            .iter()
            .find(|row| row.id == target.model_id && row.engine == provider_engine)
        {
            return Some(row.clone());
        }
    }
    if image_engine(state).is_some() {
        let slot = crate::engine::runtime::auxiliary_slot(IMAGE_ENGINE);
        let stored = state.config.read().config(&slot).last_model;
        let foreground = state
            .runtime
            .view(IMAGE_ENGINE)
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
                foreground.and_then(|id| {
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

/// Function schema handed to models with `tool-use`. `None` means there is no
/// installed image model, so the tool is not advertised at all.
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
                "按需画图并直接显示在对话里。只在用户明确想看画面时调用（插图、表情包、海报、头像、分镜、改图等）；普通聊天、写作、代码和推理不要调用，也不要为了展示能力而画。调用前先构思主体、构图、画风、光线与比例，再把完整提示词放进 prompts。一次给多个 prompts 会画成共用随机种子的系列图，同一角色/画风在各张之间保持一致。可用模型：{}。",
                ids.join("、")
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "prompts": {
                        "type": "array",
                        "items": {"type": "string"},
                        "minItems": 1,
                        "maxItems": MAX_IMAGES_PER_CALL,
                        "description": "按顺序要画的每一张图的完整提示词：主体、动作、场景、风格、光线、构图；需要时写清画面比例。"
                    },
                    "size": {
                        "type": "string",
                        "description": "画布尺寸（宽x高，如 1024x1024）；整组共用。画布比例只由本参数决定——prompt 里写 wide landscape 不会改变画布，需要宽幅/竖幅时显式传对应尺寸。不确定就省略，默认 1024x1024 正方形。"
                    },
                    "seed": {
                        "type": "integer",
                        "description": "随机种子（正整数）。同一 seed 配合相同特征描述可保持同一角色与画风；当 useSelfReference 为 true 且省略时自动复用锁定 seed。"
                    },
                    "useSelfReference": {
                        "type": "boolean",
                        "description": "画你自己（自拍、日常照、全身照、换装、特定场景中的你）时必须设为 true；会自动附带已存档形象照作为参考并复用固定 seed 与模型；若尚无存档形象照，会自动将第一张成图锁定为形象证据。"
                    },
                    "reference": {
                        "type": "boolean",
                        "description": "用户要求以本轮附件图片为参考（改图、换风格、保持角色）时设为 true；会用第一张附件做底图重绘。"
                    },
                    "referenceImage": {
                        "type": "string",
                        "description": "可选：显式指定参考图的本地路径（需位于支持目录或本轮附件中）。"
                    },
                    "referenceMode": {
                        "type": "string",
                        "enum": ["auto", "edit", "variation"],
                        "description": "参考模式：variation 按 strength 重绘（useSelfReference 默认 0.9，换姿势/换场景优先）；edit 尽量保持原构图只改局部。"
                    },
                    "strength": {
                        "type": "number",
                        "description": "variation 重绘强度 0.1~0.95；自拍参考默认 0.9，普通底图默认 0.55~0.60。"
                    },
                    "saveAsSelfReference": {
                        "type": "boolean",
                        "description": "显式将本次生成的第一张图连同 seed 与模型保存为当前角色的主形象照证据。"
                    },
                    "model": {
                        "type": "string",
                        "enum": ids,
                        "description": format!("图像模型，默认 {default}")
                    }
                },
                "required": ["prompts"]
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
        "你默认拥有画图能力 generate_images（本机已装图像模型），但它是能力，不是模式：只有用户明确想看画面时才调用——要插图、头像、表情包、海报、分镜、改图等；普通聊天、写作、代码、解释概念都不要画图，也不要为了展示能力而画。"
            .to_string(),
        "决定要画时，先想清楚这张图怎么做：主体与动作、场景与构图、画风与质感、光线与色调、画面比例；在思考里定好这些，再把结论写成完整、可独立执行的 prompt。不要先问「要不要画」，也不要明明该画却只回复一段画面描述而不调用工具。"
            .to_string(),
        format!("可用图像模型：{ids}。"),
        "画你自己的照片（自拍、日常照、穿搭照、换场景）时，请务必传入 `useSelfReference: true`：系统会自动附带你的已存档形象照作为参考，默认以 0.9 强度按提示词重绘（保留脸和发型，姿势/场景/动作跟随 prompt），并复用固定 seed 与锁定模型；如果还没有形象照证据，首次生成也会自动把第一张照片与 seed 锁定存档。".to_string(),
        "生图由本机独立的图像引擎完成，不会打断你正在使用的对话模型；第一次调用会加载图像模型，需要更久一些。"
            .to_string(),
        "画一组系列图时，把每一幕写成一条 prompt 一次调用完，整组共用同一随机种子（也可显式传 seed）；生成需要几十秒，画完图片会自动附在你的回复里，不要重复调用。"
            .to_string(),
        "画布比例只由 size 参数决定（省略默认 1024x1024 正方形）；prompt 里写「wide landscape」不会改变画布——需要宽幅时显式传 size，或把构图对齐正方形。"
            .to_string(),
    ];
    if !native {
        lines.push(
            "调用格式：```tool\n{\"name\":\"generate_images\",\"arguments\":{\"prompts\":[\"...\"]}}\n```"
                .to_string(),
        );
    }
    lines.join("\n")
}

fn parse_seed_arg(args: &Value) -> Option<u64> {
    args.get("seed").and_then(|value| {
        value.as_u64().filter(|seed| *seed > 0).or_else(|| {
            value
                .as_f64()
                .filter(|f| f.is_finite() && *f >= 1.0)
                .map(|f| f.round() as u64)
        })
    })
}

fn parse_reference_mode(args: &Value) -> ReferenceMode {
    match args
        .get("referenceMode")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("auto")
    {
        "edit" => ReferenceMode::Edit,
        "variation" => ReferenceMode::Variation,
        // A persona selfie is usually a *new* scene or pose. The engine's edit
        // mode keeps the reference composition almost unchanged, so a full
        // scene prompt comes back as the same photo; variation with a high
        // strength keeps the face while actually following the prompt.
        _ => ReferenceMode::Variation,
    }
}

fn is_allowed_tool_reference(state: &AppState, path: &str, turn_references: &[String]) -> bool {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return false;
    }
    let candidate = Path::new(trimmed);
    if !candidate.is_file() {
        return false;
    }
    crate::paths::contains(candidate, &state.paths.support)
        || turn_references.iter().any(|item| item.trim() == trimmed)
}

/// One tool call: resolve prompts/model/seed/reference, draw prompts
/// concurrently, and optionally lock the first generated image as self-identity
/// evidence.
#[allow(clippy::too_many_arguments)]
pub async fn run_tool(
    state: &Arc<AppState>,
    args: &Value,
    references: &[String],
    allowance: usize,
    thread_id: &str,
    turn_id: &str,
    chat_engine: &str,
    chat_model: &str,
    cancel: &CancellationToken,
) -> Result<GeneratedImage, String> {
    let prompts = parse_prompts(args);
    if prompts.is_empty() {
        return Err(missing_prompts_error(args));
    }
    let allowance = allowance.min(MAX_IMAGES_PER_CALL);
    if allowance == 0 {
        return Err("这一轮已经画满 8 张了，先把这组图交给用户。".into());
    }
    let prompts = prompts.into_iter().take(allowance).collect::<Vec<_>>();
    let models = image_models(state);
    if models.is_empty() {
        return Err(format!("{IMAGE_ENGINE} 还没有已安装的图像模型"));
    }

    let (active_persona, active_identity) =
        crate::personas::resolve_active_identity(state, thread_id);
    let persona_id = active_persona.as_ref().map(|persona| persona.id.clone());
    let use_self_reference = args
        .get("useSelfReference")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let existing_self_refs_before = active_identity.existing_reference_images();
    let reference_identity = &active_identity;
    let existing_refs_before = &existing_self_refs_before;
    let wants_portrait_reference = use_self_reference;

    let model = match args
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(wanted) => models
            .iter()
            .find(|row| row.id == wanted)
            .cloned()
            .ok_or_else(|| {
                format!(
                    "没有这个图像模型：{wanted}；可用：{}",
                    models
                        .iter()
                        .map(|row| row.id.as_str())
                        .collect::<Vec<_>>()
                        .join("、")
                )
            })?,
        None => {
            if wants_portrait_reference {
                reference_identity
                    .image_model
                    .as_deref()
                    .and_then(|locked| models.iter().find(|row| row.id == locked).cloned())
                    .or_else(|| default_image_model(state, &models))
                    .unwrap_or_else(|| models[0].clone())
            } else {
                default_image_model(state, &models).unwrap_or_else(|| models[0].clone())
            }
        }
    };

    let size = sanitize_size(args.get("size").and_then(Value::as_str));
    let explicit_ref = args
        .get("referenceImage")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let reference_flag = args
        .get("reference")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let reference_paths: Vec<String> = if let Some(path) = explicit_ref {
        if !is_allowed_tool_reference(state, path, references) {
            return Err(format!(
                "参考图路径不可用或不在允许目录中（支持目录或本轮附件）：{path}"
            ));
        }
        vec![path.to_string()]
    } else if wants_portrait_reference && !existing_refs_before.is_empty() {
        existing_refs_before.clone()
    } else if reference_flag {
        references
            .first()
            .filter(|path| Path::new(path).is_file())
            .cloned()
            .into_iter()
            .collect()
    } else {
        Vec::new()
    };

    let reference_mode = parse_reference_mode(args);
    let strength = args
        .get("strength")
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
        .map(|value| value.clamp(0.1, 0.95))
        // 0.65 still copied the reference pose in testing; 0.9 follows the new
        // scene while keeping the face. Explicit `strength` always wins.
        .or_else(|| wants_portrait_reference.then_some(0.9));
    let resolved_seed = parse_seed_arg(args)
        .or_else(|| {
            if wants_portrait_reference {
                reference_identity.image_seed.filter(|seed| *seed > 0)
            } else {
                None
            }
        })
        .unwrap_or_else(random_seed);

    if cancel.is_cancelled() {
        return Err("没有画出图片".into());
    }
    let total = prompts.len();
    // The model is fixed for the whole call. Local draws share one prepared
    // runtime (model prepare + reference encoding happen once); provider calls
    // resolve their target per prompt, which is a config-only lookup.
    let outcomes = if model.engine.starts_with("provider:") {
        if total > 1 {
            state.emit(
                "chat://phase",
                json!({
                    "threadId": thread_id,
                    "turnId": turn_id,
                    "phase": format!("正在同时画 {total} 张图"),
                }),
            );
        }
        let reference_ref = &reference_paths;
        let model_id = model.id.as_str();
        let size_ref = size.as_str();
        draw_prompts(&prompts, |prompt| async move {
            if cancel.is_cancelled() {
                return Err("已取消".into());
            }
            let options = GenerateOptions {
                model_hint: Some(model_id),
                reference_paths: reference_ref.clone(),
                reference_mode,
                strength,
                seed: Some(resolved_seed),
                size: size_ref,
            };
            generate_with_options(state, &prompt, options, thread_id, turn_id, cancel).await
        })
        .await
    } else {
        let engine = image_engine(state)
            .ok_or_else(|| format!("{IMAGE_ENGINE} 还没有安装运行时，无法生成图像"))?;
        state.emit(
            "chat://phase",
            json!({"threadId": thread_id, "turnId": turn_id, "phase": "准备图像模型"}),
        );
        let prepared = prepare_image_runtime(state, &engine, &model.id, &reference_paths).await?;
        let phase = if total > 1 {
            format!("正在同时画 {total} 张图")
        } else if prepared.reference_b64s.is_empty() {
            "正在生成图像".to_string()
        } else {
            "正在重绘图像".to_string()
        };
        state.emit(
            "chat://phase",
            json!({"threadId": thread_id, "turnId": turn_id, "phase": phase}),
        );
        let prepared_ref = &prepared;
        let engine_ref = engine.as_str();
        let model_id = model.id.as_str();
        let size_ref = size.as_str();
        draw_prompts(&prompts, |prompt| async move {
            if cancel.is_cancelled() {
                return Err("已取消".into());
            }
            draw_prepared(
                state,
                engine_ref,
                model_id,
                prepared_ref,
                &prompt,
                reference_mode,
                strength,
                resolved_seed,
                size_ref,
                cancel,
            )
            .await
        })
        .await
    };

    let mut paths = Vec::new();
    let mut notes = Vec::new();
    let mut used_reference = false;
    let mut failure = None;
    for outcome in outcomes.into_iter().flatten() {
        match outcome {
            Ok(generated) => {
                used_reference |= generated.used_reference;
                paths.extend(generated.paths);
                notes.push(generated.note);
            }
            Err(error) => {
                if failure.is_none() {
                    failure = Some(error);
                }
            }
        }
    }
    if paths.is_empty() {
        return Err(failure.unwrap_or_else(|| "没有画出图片".into()));
    }
    // 生成后交给视觉模型检查内容：命中的产物打标，资源目录据此显示徽标并打码。
    // 审核优先用当前对话模型（对话模型都支持视觉），而不是固定的视觉模型。
    for path in &paths {
        crate::adult::spawn_classify_image(state, path, chat_engine, chat_model);
    }

    let save_as_self_ref = args.get("saveAsSelfReference").and_then(Value::as_bool);
    let should_save_self =
        save_as_self_ref.unwrap_or(use_self_reference && existing_self_refs_before.is_empty());
    let mut auto_saved_identity = false;
    if let Some(first_path) = paths.first() {
        if should_save_self
            && crate::personas::lock_reference_image(
                state,
                persona_id.as_deref(),
                first_path,
                Some(resolved_seed),
                Some(&model.id),
                true,
                true,
                references,
            )
            .is_ok()
        {
            auto_saved_identity = true;
        }
    }

    let mut note_parts = vec![size.clone()];
    if paths.len() > 1 {
        note_parts.push(format!("{} 张", paths.len()));
    }
    note_parts.push(format!("seed {resolved_seed}"));
    if used_reference {
        note_parts.push("参考形象".into());
    }
    if let Some(clash) = wide_prompt_square_canvas(&prompts, &size) {
        note_parts.push(clash);
    }
    let mut note = note_parts.join(" · ");
    if let Some(failure) = failure {
        note.push_str(&format!("（{} 张失败：{failure}）", total - paths.len()));
    }
    Ok(GeneratedImage {
        paths,
        note,
        seed: resolved_seed,
        model: model.id,
        used_reference,
        auto_saved_identity,
    })
}

fn parse_prompts(args: &Value) -> Vec<String> {
    let mut prompts = if let Some(rows) = args.get("prompts").and_then(Value::as_array) {
        rows.iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>()
    } else if let Some(prompt) = args.get("prompt").and_then(Value::as_str) {
        // Models occasionally answer with the singular field; keep the call
        // instead of failing the round over a one-letter difference.
        vec![prompt.trim().to_string()]
            .into_iter()
            .filter(|value| !value.is_empty())
            .collect()
    } else {
        Vec::new()
    };
    prompts.truncate(MAX_IMAGES_PER_CALL);
    prompts
}

fn value_kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "布尔值",
        Value::Number(_) => "数字",
        Value::String(_) => "字符串",
        Value::Array(_) => "数组",
        Value::Object(_) => "对象",
    }
}

/// Explains a missing `prompts` argument by reporting what actually arrived,
/// so a doubly-nested `arguments` shell is distinguishable from a call that
/// genuinely omits the parameter.
fn missing_prompts_error(args: &Value) -> String {
    let detail = match args {
        Value::Object(map) if !map.is_empty() => {
            let mut keys: Vec<&str> = map.keys().map(String::as_str).collect();
            keys.sort();
            format!("本次 arguments 顶层字段：[{}]。", keys.join("、"))
        }
        Value::Object(_) => "本次 arguments 是空对象。".to_string(),
        Value::Null => "本次 arguments 是 null。".to_string(),
        other => format!("本次 arguments 不是对象而是{}。", value_kind(other)),
    };
    let shell = match args.get("arguments") {
        Some(inner) if inner.is_object() || inner.is_array() => {
            "检测到 arguments 里又套了一层 arguments：请去掉外壳，把内层对象直接作为 arguments。"
        }
        _ => "",
    };
    format!("generate_images 需要 prompts（非空字符串数组）或 prompt（字符串）。{detail}{shell}")
}

const WIDE_COMPOSITION_HINTS: &[&str] = &[
    "wide landscape",
    "ultra-wide",
    "ultrawide",
    "widescreen",
    "panorama",
    "panoramic",
    "16:9",
    "21:9",
    "宽幅",
    "宽画幅",
    "横构图",
    "横向构图",
];

/// A wide-composition prompt on a square canvas is a silent mismatch: the
/// canvas ratio comes from `size` only. Flag it in the result note so the
/// caller can retry with an explicit size instead of trusting the wording.
fn wide_prompt_square_canvas(prompts: &[String], size: &str) -> Option<String> {
    let (width, height) = size.split_once('x')?;
    if width != height {
        return None;
    }
    let hit = prompts.iter().any(|prompt| {
        let lowered = prompt.to_lowercase();
        WIDE_COMPOSITION_HINTS
            .iter()
            .any(|hint| lowered.contains(hint))
    });
    hit.then(|| {
        format!(
            "prompt 写了宽幅/横向构图，但画布是正方形 {size}；画布比例只由 size 参数决定，需要宽幅请显式传 size"
        )
    })
}

fn sanitize_size(value: Option<&str>) -> String {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return "1024x1024".into();
    };
    let Some((width, height)) = value.split_once('x').or_else(|| value.split_once('X')) else {
        return "1024x1024".into();
    };
    let valid =
        |part: &str| (2..=5).contains(&part.len()) && part.chars().all(|ch| ch.is_ascii_digit());
    if valid(width) && valid(height) {
        format!("{}x{}", width, height)
    } else {
        "1024x1024".into()
    }
}

#[allow(dead_code, clippy::too_many_arguments)]
pub async fn generate(
    state: &Arc<AppState>,
    model_hint: Option<&str>,
    prompt: &str,
    reference: Option<&str>,
    size: &str,
    thread_id: &str,
    turn_id: &str,
    cancel: &CancellationToken,
) -> Result<GeneratedImage, String> {
    let options = GenerateOptions {
        model_hint,
        reference_paths: reference.map(str::to_string).into_iter().collect(),
        reference_mode: ReferenceMode::Variation,
        strength: None,
        seed: None,
        size,
    };
    generate_with_options(state, prompt, options, thread_id, turn_id, cancel).await
}

struct PreparedImageRuntime {
    port: u16,
    reference_b64s: Vec<String>,
}

async fn prepare_image_runtime(
    state: &Arc<AppState>,
    engine: &str,
    model: &str,
    reference_paths: &[String],
) -> Result<PreparedImageRuntime, String> {
    let view = state
        .runtime
        .prepare_image_model(state, engine, model)
        .await?;
    let port = view
        .port
        .ok_or_else(|| "图像引擎没有可用端口".to_string())?;
    let mut reference_b64s = Vec::new();
    for path in reference_paths.iter().take(4) {
        if Path::new(path).is_file() {
            reference_b64s.push(reference_base64(path)?);
        }
    }
    Ok(PreparedImageRuntime {
        port,
        reference_b64s,
    })
}

#[allow(clippy::too_many_arguments)]
async fn draw_prepared(
    state: &Arc<AppState>,
    engine: &str,
    model: &str,
    prepared: &PreparedImageRuntime,
    prompt: &str,
    reference_mode: ReferenceMode,
    strength: Option<f64>,
    seed: u64,
    size: &str,
    cancel: &CancellationToken,
) -> Result<GeneratedImage, String> {
    let meter = state.meter.start(engine, model, "image", "MINA", None);
    let result = request_images(
        state,
        prepared.port,
        model,
        prompt,
        &prepared.reference_b64s,
        reference_mode,
        strength,
        seed,
        size,
        cancel,
    )
    .await;
    match result {
        Ok(generated) => {
            let _ = state.meter.finish(&meter, 0, 0, 0, None, None);
            Ok(generated)
        }
        Err(error) => {
            let _ = state
                .meter
                .finish(&meter, 0, 0, 0, None, Some(error.clone()));
            Err(error)
        }
    }
}

/// Draw every prompt with at most `MAX_CONCURRENT_IMAGES` requests in flight,
/// writing results back at their original index so order never depends on
/// which request finishes first.
async fn draw_prompts<F, Fut>(
    prompts: &[String],
    draw: F,
) -> Vec<Option<Result<GeneratedImage, String>>>
where
    F: Fn(String) -> Fut,
    Fut: Future<Output = Result<GeneratedImage, String>>,
{
    let mut results = vec![None; prompts.len()];
    let mut stream = futures_util::stream::iter(prompts.iter().cloned())
        .enumerate()
        .map(|(index, prompt)| {
            let future = draw(prompt);
            async move { (index, future.await) }
        })
        .buffer_unordered(MAX_CONCURRENT_IMAGES);
    while let Some((index, result)) = stream.next().await {
        results[index] = Some(result);
    }
    results
}

pub async fn generate_with_options(
    state: &Arc<AppState>,
    prompt: &str,
    options: GenerateOptions<'_>,
    thread_id: &str,
    turn_id: &str,
    cancel: &CancellationToken,
) -> Result<GeneratedImage, String> {
    let models = image_models(state);
    if models.is_empty() {
        return Err("还没有可用的图像模型".into());
    }
    let model = options
        .model_hint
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
        .or_else(|| default_image_model(state, &models))
        .ok_or_else(|| "没有可用的图像模型".to_string())?;

    if model.engine.starts_with("provider:") {
        return generate_with_provider(state, prompt, options, &model, thread_id, turn_id, cancel)
            .await;
    }
    let engine = image_engine(state)
        .ok_or_else(|| format!("{IMAGE_ENGINE} 还没有安装运行时，无法生成图像"))?;
    state.emit(
        "chat://phase",
        json!({"threadId": thread_id, "turnId": turn_id, "phase": "准备图像模型"}),
    );
    let prepared =
        prepare_image_runtime(state, &engine, &model.id, &options.reference_paths).await?;
    state.emit(
        "chat://phase",
        json!({
            "threadId": thread_id,
            "turnId": turn_id,
            "phase": if !prepared.reference_b64s.is_empty() { "正在重绘图像" } else { "正在生成图像" },
        }),
    );

    let seed = options
        .seed
        .filter(|value| *value > 0)
        .unwrap_or_else(random_seed);
    let size = sanitize_size(Some(options.size));
    draw_prepared(
        state,
        &engine,
        &model.id,
        &prepared,
        prompt,
        options.reference_mode,
        options.strength,
        seed,
        &size,
        cancel,
    )
    .await
}

async fn generate_with_provider(
    state: &Arc<AppState>,
    prompt: &str,
    options: GenerateOptions<'_>,
    model: &ModelRow,
    thread_id: &str,
    turn_id: &str,
    cancel: &CancellationToken,
) -> Result<GeneratedImage, String> {
    let provider_id = model
        .engine
        .strip_prefix("provider:")
        .filter(|id| !id.is_empty())
        .ok_or_else(|| format!("无效的提供商引擎：{}", model.engine))?;
    let hint = format!("provider:{provider_id}/{}", model.id);
    let resolved = state.providers.resolve_media("image", Some(&hint))?;
    let mut encoded_refs = Vec::new();
    for path in options.reference_paths.iter().take(4) {
        if Path::new(path).is_file() {
            encoded_refs.push(reference_base64(path)?);
        }
    }
    let seed = options
        .seed
        .filter(|value| *value > 0)
        .unwrap_or_else(random_seed);
    let size = sanitize_size(Some(options.size));
    let used_reference = !encoded_refs.is_empty();
    let mut extra = serde_json::Map::new();
    if resolved.send_extra_sampling {
        extra.insert("seed".into(), json!(seed));
    }
    if let Some(primary) = encoded_refs.first() {
        extra.insert("image".into(), json!(primary));
        match options.reference_mode {
            ReferenceMode::Edit => {
                extra.insert("mode".into(), json!("edit"));
                if encoded_refs.len() > 1 {
                    extra.insert("ref_images".into(), json!(&encoded_refs[1..]));
                }
            }
            ReferenceMode::Auto | ReferenceMode::Variation => {
                extra.insert("mode".into(), json!("variation"));
                extra.insert(
                    "strength".into(),
                    json!(options.strength.unwrap_or(0.55).clamp(0.1, 0.95)),
                );
            }
        }
    }
    let extra = (!extra.is_empty()).then_some(Value::Object(extra));

    state.emit(
        "chat://phase",
        json!({
            "threadId": thread_id,
            "turnId": turn_id,
            "phase": if used_reference { "正在重绘图像" } else { "正在生成图像" },
        }),
    );
    let meter = state
        .meter
        .start(&model.engine, &model.id, "image", "MINA", None);
    let result = crate::providers::generate_image_request(
        &state.http,
        &resolved,
        prompt,
        &size,
        1,
        extra.as_ref(),
        cancel,
    )
    .await;
    let response = match result {
        Ok(response) => {
            let _ = state.meter.finish(&meter, 0, 0, 0, None, None);
            response
        }
        Err(error) => {
            let _ = state
                .meter
                .finish(&meter, 0, 0, 0, None, Some(error.clone()));
            return Err(error);
        }
    };
    let entries = response
        .get("data")
        .and_then(Value::as_array)
        .filter(|rows| !rows.is_empty())
        .ok_or_else(|| "提供商图像响应缺少 data".to_string())?;
    let directory = state.paths.support.join("images");
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let mut paths = Vec::new();
    for entry in entries.iter().take(MAX_IMAGES_PER_CALL) {
        let bytes = provider_image_bytes(&state.http, entry, cancel).await?;
        let extension = image_extension(&bytes);
        let path = directory.join(format!("{}.{extension}", uuid::Uuid::new_v4().simple()));
        std::fs::write(&path, &bytes).map_err(|error| format!("保存图像失败：{error}"))?;
        paths.push(path.display().to_string());
    }
    let mut note = response
        .get("size")
        .and_then(Value::as_str)
        .or_else(|| {
            entries
                .first()
                .and_then(|entry| entry.get("size"))
                .and_then(Value::as_str)
        })
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.replace('x', "×"))
        .unwrap_or_else(|| size.replace('x', "×"));
    if paths.len() > 1 {
        note.push_str(&format!(" · {} 张", paths.len()));
    }
    Ok(GeneratedImage {
        paths,
        note,
        seed,
        model: model.id.clone(),
        used_reference,
        auto_saved_identity: false,
    })
}

async fn provider_image_bytes(
    client: &reqwest::Client,
    entry: &Value,
    cancel: &CancellationToken,
) -> Result<Vec<u8>, String> {
    if let Some(encoded) = entry
        .get("b64_json")
        .or_else(|| entry.get("image"))
        .and_then(Value::as_str)
    {
        return decode_provider_image_base64(encoded);
    }
    let url = entry
        .get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "提供商图像条目没有 b64_json 或 url".to_string())?;
    if url.starts_with("data:") {
        let encoded = url
            .split_once(',')
            .map(|(_, data)| data)
            .ok_or_else(|| "图像 data URL 无效".to_string())?;
        return decode_provider_image_base64(encoded);
    }
    let parsed = url::Url::parse(url).map_err(|error| format!("图像 URL 无效：{error}"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("图像 URL 只支持 http 或 https".into());
    }
    let response = tokio::select! {
        _ = cancel.cancelled() => return Err("已取消".into()),
        result = client.get(parsed).timeout(Duration::from_secs(90)).send() => {
            result.map_err(|error| format!("下载提供商图像失败：{}", crate::providers::error_chain(&error)))?
        }
    };
    let status = response.status();
    if !status.is_success() {
        let text = response.text().await.unwrap_or_default();
        return Err(format!(
            "下载提供商图像返回 {}：{}",
            status.as_u16(),
            text.chars().take(400).collect::<String>()
        ));
    }
    if !matches!(response.url().scheme(), "http" | "https") {
        return Err("图像重定向到了不支持的协议".into());
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_PROVIDER_IMAGE_BYTES as u64)
    {
        return Err("下载的图像超过 40 MB 上限".into());
    }
    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    loop {
        let chunk = tokio::select! {
            _ = cancel.cancelled() => return Err("已取消".into()),
            chunk = stream.next() => chunk,
        };
        let Some(chunk) = chunk else {
            break;
        };
        let chunk = chunk.map_err(|error| {
            format!(
                "读取提供商图像失败：{}",
                crate::providers::error_chain(&error)
            )
        })?;
        if bytes.len().saturating_add(chunk.len()) > MAX_PROVIDER_IMAGE_BYTES {
            return Err("下载的图像超过 40 MB 上限".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    if bytes.is_empty() {
        return Err("下载的图像为空".into());
    }
    Ok(bytes)
}

fn decode_provider_image_base64(encoded: &str) -> Result<Vec<u8>, String> {
    let encoded = encoded.trim();
    let encoded = encoded
        .strip_prefix("data:")
        .and_then(|rest| rest.split_once(',').map(|(_, data)| data))
        .unwrap_or(encoded);
    if encoded.len() > MAX_PROVIDER_IMAGE_BYTES * 2 {
        return Err("图像 base64 超过大小上限".into());
    }
    let compact = encoded
        .chars()
        .filter(|ch| !ch.is_ascii_whitespace())
        .collect::<String>();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(compact)
        .map_err(|error| format!("提供商图像 base64 解码失败：{error}"))?;
    if bytes.is_empty() {
        return Err("提供商图像数据为空".into());
    }
    if bytes.len() > MAX_PROVIDER_IMAGE_BYTES {
        return Err("提供商图像超过 40 MB 上限".into());
    }
    Ok(bytes)
}

fn image_extension(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if bytes.starts_with(b"\xff\xd8") {
        "jpg"
    } else if bytes.starts_with(b"GIF8") {
        "gif"
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "webp"
    } else {
        "png"
    }
}

/// 参考图走引擎的 `"image"` 字段（base64），和原生版的「底图重绘」同一契约。
fn reference_base64(path: &str) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|error| format!("读取参考图失败：{error}"))?;
    if bytes.is_empty() {
        return Err("参考图是空的".into());
    }
    if bytes.len() > 32 * 1024 * 1024 {
        return Err("参考图超过 32 MB".into());
    }
    Ok(base64::engine::general_purpose::STANDARD.encode(bytes))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AttemptKind {
    Edit,
    Variation,
    MinimalVariation,
    TextToImage,
    MinimalTextToImage,
}

fn build_image_body(
    model: &str,
    prompt: &str,
    reference_b64s: &[String],
    kind: AttemptKind,
    strength: Option<f64>,
    seed: u64,
    size: &str,
) -> Value {
    let mut body = json!({
        "model": model,
        "prompt": prompt,
        "n": 1,
        "seed": seed,
    });
    if !matches!(
        kind,
        AttemptKind::MinimalVariation | AttemptKind::MinimalTextToImage
    ) {
        body["size"] = Value::String(size.to_string());
        body["response_format"] = Value::String("b64_json".to_string());
    }
    if let Some(primary) = reference_b64s.first() {
        match kind {
            AttemptKind::Edit => {
                body["image"] = Value::String(primary.clone());
                body["mode"] = Value::String("edit".into());
                if reference_b64s.len() > 1 {
                    body["ref_images"] = json!(&reference_b64s[1..]);
                }
            }
            AttemptKind::Variation | AttemptKind::MinimalVariation => {
                body["image"] = Value::String(primary.clone());
                body["mode"] = Value::String("variation".into());
                body["strength"] = json!(strength.unwrap_or(0.55).clamp(0.1, 0.95));
            }
            AttemptKind::TextToImage | AttemptKind::MinimalTextToImage => {}
        }
    }
    body
}

async fn post_image_request(
    state: &Arc<AppState>,
    url: &str,
    body: &Value,
    cancel: &CancellationToken,
) -> Result<(reqwest::StatusCode, String), String> {
    let response = tokio::select! {
        _ = cancel.cancelled() => return Err("已取消".into()),
        result = state.http.post(url).json(body).timeout(Duration::from_secs(900)).send() => {
            result.map_err(|error| format!("请求图像引擎失败：{error}"))?
        }
    };
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    Ok((status, text))
}

#[allow(clippy::too_many_arguments)]
async fn request_images(
    state: &Arc<AppState>,
    port: u16,
    model: &str,
    prompt: &str,
    reference_b64s: &[String],
    reference_mode: ReferenceMode,
    strength: Option<f64>,
    seed: u64,
    size: &str,
    cancel: &CancellationToken,
) -> Result<GeneratedImage, String> {
    let url = format!("http://127.0.0.1:{port}/v1/images/generations");
    let attempts: Vec<AttemptKind> = if reference_b64s.is_empty() {
        vec![AttemptKind::TextToImage, AttemptKind::MinimalTextToImage]
    } else if matches!(reference_mode, ReferenceMode::Edit | ReferenceMode::Auto) {
        vec![
            AttemptKind::Edit,
            AttemptKind::Variation,
            AttemptKind::MinimalVariation,
            AttemptKind::TextToImage,
        ]
    } else {
        vec![
            AttemptKind::Variation,
            AttemptKind::MinimalVariation,
            AttemptKind::TextToImage,
        ]
    };

    let mut last_status = None;
    let mut last_text = String::new();
    for kind in attempts {
        let body = build_image_body(model, prompt, reference_b64s, kind, strength, seed, size);
        let (status, text) = post_image_request(state, &url, &body, cancel).await?;
        if status.is_success() {
            let used_reference = !reference_b64s.is_empty()
                && !matches!(
                    kind,
                    AttemptKind::TextToImage | AttemptKind::MinimalTextToImage
                );
            return decode_response(state, &text, port, model, seed, used_reference, cancel).await;
        }
        last_status = Some(status);
        last_text = text;
        if status.as_u16() != 400 && status.as_u16() != 422 {
            break;
        }
    }

    let code = last_status.map(|s| s.as_u16()).unwrap_or(500);
    Err(format!(
        "图像引擎返回 {}：{}",
        code,
        last_text.chars().take(400).collect::<String>()
    ))
}

async fn decode_response(
    state: &Arc<AppState>,
    text: &str,
    port: u16,
    model: &str,
    seed: u64,
    used_reference: bool,
    cancel: &CancellationToken,
) -> Result<GeneratedImage, String> {
    let value: Value =
        serde_json::from_str(text).map_err(|error| format!("图像响应无效：{error}"))?;
    let data = value
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| "图像响应缺少 data".to_string())?;
    let first = data.first().ok_or_else(|| "图像响应为空".to_string())?;
    let bytes = if let Some(encoded) = first.get("b64_json").and_then(Value::as_str) {
        base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|error| format!("图像 base64 解码失败：{error}"))?
    } else if let Some(url) = first.get("url").and_then(Value::as_str) {
        if let Some(rest) = url.strip_prefix("data:") {
            let encoded = rest
                .split_once(',')
                .map(|(_, data)| data)
                .ok_or_else(|| "data URL 无效".to_string())?;
            base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .map_err(|error| error.to_string())?
        } else if is_loopback_url(url) {
            let response = tokio::select! {
                _ = cancel.cancelled() => return Err("已取消".into()),
                result = state.http.get(url).timeout(Duration::from_secs(120)).send() => {
                    result.map_err(|error| error.to_string())?
                }
            };
            response
                .bytes()
                .await
                .map_err(|error| error.to_string())?
                .to_vec()
        } else {
            return Err("图像 URL 不是本机回环地址".into());
        }
    } else if let Some(encoded) = first.get("image").and_then(Value::as_str) {
        base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|error| error.to_string())?
    } else {
        return Err("图像响应里没有 b64_json / url".into());
    };
    if bytes.is_empty() {
        return Err("图像数据为空".into());
    }
    let extension = if bytes.starts_with(b"\x89PNG") {
        "png"
    } else if bytes.starts_with(b"\xff\xd8") {
        "jpg"
    } else {
        "png"
    };
    let directory = state.paths.support.join("images");
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let path = directory.join(format!("{}.{}", uuid::Uuid::new_v4().simple(), extension));
    std::fs::write(&path, &bytes).map_err(|error| error.to_string())?;
    let size = first
        .get("size")
        .and_then(Value::as_str)
        .unwrap_or("1024×1024")
        .to_string();
    let _ = port;
    Ok(GeneratedImage {
        paths: vec![path.display().to_string()],
        note: size,
        seed,
        model: model.to_string(),
        used_reference,
        auto_saved_identity: false,
    })
}

/// Only fetch responses that point back at this machine. Prefix matching let
/// `http://localhost.evil.com` and `http://127.0.0.1@evil.com` through, so the
/// host is parsed and compared by value instead.
fn is_loopback_url(value: &str) -> bool {
    let Ok(url) = url::Url::parse(value) else {
        return false;
    };
    if url.scheme() != "http" {
        return false;
    }
    match url.host() {
        Some(url::Host::Ipv4(address)) => address == std::net::Ipv4Addr::LOCALHOST,
        Some(url::Host::Ipv6(address)) => address.is_loopback(),
        Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str, capabilities: &[&str]) -> ModelRow {
        ModelRow {
            id: id.into(),
            engine: "mlx-serve".into(),
            name: id.into(),
            path: String::new(),
            bytes: 0,
            modified: 0.0,
            quantization: None,
            family: None,
            capabilities: capabilities.iter().map(|value| value.to_string()).collect(),
            shared: false,
        }
    }

    #[test]
    fn prompt_parsing_accepts_singular_and_caps_at_four() {
        let many = json!({"prompts": ["a", " ", "b", "c", "d", "e"]});
        assert_eq!(parse_prompts(&many), vec!["a", "b", "c", "d"]);
        let single = json!({"prompt": "一只猫"});
        assert_eq!(parse_prompts(&single), vec!["一只猫"]);
        assert!(parse_prompts(&json!({"prompts": []})).is_empty());
        assert!(parse_prompts(&json!({})).is_empty());
    }

    #[test]
    fn sizes_fall_back_to_the_default_canvas() {
        assert_eq!(sanitize_size(Some("1024x1024")), "1024x1024");
        assert_eq!(sanitize_size(Some("832X1216")), "832x1216");
        assert_eq!(sanitize_size(Some("wide")), "1024x1024");
        assert_eq!(sanitize_size(Some("1x1")), "1024x1024");
        assert_eq!(sanitize_size(None), "1024x1024");
    }

    #[test]
    fn tool_schema_is_only_built_when_an_image_pack_exists() {
        assert!(tool_definition(&[], None).is_none());
        let tool = tool_definition(
            &[model(
                "ddalcu/Qwen-Image-2.1-Turbo-MLX-Serve-8bit",
                &["image"],
            )],
            None,
        )
        .unwrap();
        assert_eq!(tool["function"]["name"], TOOL_NAME);
        assert_eq!(tool["function"]["parameters"]["required"][0], "prompts");
        let props = &tool["function"]["parameters"]["properties"];
        assert!(props.get("seed").is_some());
        assert!(props.get("useSelfReference").is_some());
        assert!(props.get("referenceImage").is_some());
        assert!(props.get("referenceMode").is_some());
        assert!(props.get("strength").is_some());
        assert!(props.get("saveAsSelfReference").is_some());
        assert!(tool["function"]["description"]
            .as_str()
            .unwrap()
            .contains("Qwen-Image"));
    }

    #[test]
    fn loopback_urls_require_an_exact_local_host() {
        assert!(is_loopback_url("http://127.0.0.1:9000/image.png"));
        assert!(is_loopback_url("http://localhost:9000/image.png"));
        assert!(is_loopback_url("http://[::1]:9000/image.png"));
        assert!(!is_loopback_url("http://localhost.evil.com/image.png"));
        assert!(!is_loopback_url("http://127.0.0.1.evil.com/image.png"));
        assert!(!is_loopback_url("http://127.0.0.1@evil.com/image.png"));
        assert!(!is_loopback_url("https://127.0.0.1/image.png"));
        assert!(!is_loopback_url("file:///tmp/image.png"));
        assert!(!is_loopback_url("not a url"));
    }

    #[tokio::test]
    async fn draw_prompts_caps_concurrency_at_four_and_keeps_order() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let prompts = (0..MAX_CONCURRENT_IMAGES + 4)
            .map(|index| format!("prompt-{index}"))
            .collect::<Vec<_>>();
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let outcomes = draw_prompts(&prompts, |prompt| {
            let active = active.clone();
            let peak = peak.clone();
            async move {
                let current = active.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(current, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(30)).await;
                active.fetch_sub(1, Ordering::SeqCst);
                Ok(GeneratedImage {
                    paths: vec![prompt],
                    note: String::new(),
                    seed: 1,
                    model: "image-model".into(),
                    used_reference: false,
                    auto_saved_identity: false,
                })
            }
        })
        .await;
        assert_eq!(peak.load(Ordering::SeqCst), MAX_CONCURRENT_IMAGES);
        let paths = outcomes
            .into_iter()
            .flatten()
            .map(|result| result.unwrap().paths[0].clone())
            .collect::<Vec<_>>();
        assert_eq!(paths, prompts);
    }

    #[test]
    fn random_seed_produces_positive_31bit_values() {
        for _ in 0..32 {
            let seed = random_seed();
            assert!((1..=0x7fff_ffff).contains(&seed));
        }
    }

    #[test]
    fn reference_mode_defaults_to_variation() {
        // Selfies are usually a new scene/pose; edit mode returned the same
        // reference composition in testing.
        assert_eq!(parse_reference_mode(&json!({})), ReferenceMode::Variation);
        assert_eq!(
            parse_reference_mode(&json!({"referenceMode": "edit"})),
            ReferenceMode::Edit
        );
        assert_eq!(
            parse_reference_mode(&json!({"referenceMode": "variation"})),
            ReferenceMode::Variation
        );
    }

    #[test]
    fn missing_prompts_error_reports_what_actually_arrived() {
        let nested = json!({"arguments": {"prompts": ["x"]}});
        let error = missing_prompts_error(&nested);
        assert!(error.contains("arguments"));
        assert!(error.contains("去掉外壳"));

        let empty = json!({});
        assert!(missing_prompts_error(&empty).contains("空对象"));

        let wrong = json!({"foo": 1, "bar": "x"});
        let error = missing_prompts_error(&wrong);
        assert!(error.contains("foo"));
        assert!(error.contains("bar"));
    }

    #[test]
    fn wide_prompt_on_square_canvas_is_flagged() {
        let wide = vec!["wide landscape of two figures".to_string()];
        assert!(wide_prompt_square_canvas(&wide, "1024x1024").is_some());
        assert!(wide_prompt_square_canvas(&wide, "1216x832").is_none());
        let plain = vec!["square composition, soft daylight".to_string()];
        assert!(wide_prompt_square_canvas(&plain, "1024x1024").is_none());
        let cjk = vec!["宽幅构图，两人同框".to_string()];
        assert!(wide_prompt_square_canvas(&cjk, "1024x1024").is_some());
    }

    #[test]
    fn build_image_body_handles_seed_edit_variation_and_fallbacks() {
        let refs = vec!["base64-primary".to_string(), "base64-extra".to_string()];

        let edit = build_image_body(
            "model-a",
            "selfie in cafe",
            &refs,
            AttemptKind::Edit,
            None,
            20260421,
            "1024x1024",
        );
        assert_eq!(edit["seed"], 20260421);
        assert_eq!(edit["image"], "base64-primary");
        assert_eq!(edit["mode"], "edit");
        assert_eq!(edit["ref_images"], json!(["base64-extra"]));
        assert_eq!(edit["size"], "1024x1024");

        let variation = build_image_body(
            "model-a",
            "selfie in cafe",
            &refs,
            AttemptKind::Variation,
            Some(2.0),
            42,
            "832x1216",
        );
        assert_eq!(variation["seed"], 42);
        assert_eq!(variation["mode"], "variation");
        assert_eq!(variation["strength"], 0.95);
        assert!(variation.get("ref_images").is_none());

        let minimal_var = build_image_body(
            "model-a",
            "p",
            &refs,
            AttemptKind::MinimalVariation,
            None,
            99,
            "1024x1024",
        );
        assert_eq!(minimal_var["seed"], 99);
        assert_eq!(minimal_var["mode"], "variation");
        assert!(minimal_var.get("size").is_none());
        assert!(minimal_var.get("response_format").is_none());

        let t2i = build_image_body(
            "model-a",
            "p",
            &refs,
            AttemptKind::TextToImage,
            None,
            100,
            "1024x1024",
        );
        assert_eq!(t2i["seed"], 100);
        assert!(t2i.get("image").is_none());
        assert!(t2i.get("mode").is_none());
    }

    #[test]
    fn provider_image_formats_are_detected_and_data_urls_decode() {
        assert_eq!(image_extension(b"\x89PNG\r\n\x1a\nrest"), "png");
        assert_eq!(image_extension(b"\xff\xd8\xffrest"), "jpg");
        assert_eq!(image_extension(b"GIF89a"), "gif");
        assert_eq!(image_extension(b"RIFF\0\0\0\0WEBPrest"), "webp");
        assert_eq!(image_extension(b"unknown"), "png");
        let encoded = base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\n");
        assert_eq!(
            decode_provider_image_base64(&encoded).unwrap(),
            b"\x89PNG\r\n\x1a\n"
        );
        assert!(decode_provider_image_base64("%%%").is_err());
    }

    #[tokio::test]
    async fn provider_image_bytes_reads_data_url_and_http_without_other_schemes() {
        let png = b"\x89PNG\r\n\x1a\nbody".to_vec();
        let entry = json!({
            "url": format!(
                "data:image/png;base64,{}",
                base64::engine::general_purpose::STANDARD.encode(&png)
            )
        });
        let cancel = CancellationToken::new();
        assert_eq!(
            provider_image_bytes(&reqwest::Client::new(), &entry, &cancel)
                .await
                .unwrap(),
            png
        );

        let expected = png.clone();
        let app = axum::Router::new().route(
            "/image.png",
            axum::routing::get(move || {
                let expected = expected.clone();
                async move { ([("content-type", "image/png")], expected) }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let downloaded = provider_image_bytes(
            &reqwest::Client::new(),
            &json!({"url": format!("http://{address}/image.png")}),
            &cancel,
        )
        .await
        .unwrap();
        assert_eq!(downloaded, png);
        assert!(provider_image_bytes(
            &reqwest::Client::new(),
            &json!({"url": "file:///tmp/image.png"}),
            &cancel,
        )
        .await
        .is_err());
        server.abort();
    }
}
