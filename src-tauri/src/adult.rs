// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

//! 成人内容（18+）自动打标与「打码 18+」开关的数据端。
//!
//! 打标发生在生成之后：把产物交给具备视觉能力的提供商模型做一次性内容检查
//! （图片读文件送 base64，视频抽三帧编码成 PNG 再送），命中才标记；不做提示词
//! 关键词硬匹配。标记结果按产物绝对路径存在 `adult-flags.json`，资源目录据此
//! 渲染徽标与打码遮罩；遮罩开关是 settings 的 `mosaic_adult`（默认开启），只影响
//! 渲染，不影响打标。检查是后台任务：不阻塞生成返回，完成后通过
//! `adult://flags` 事件把新标记表推给前端。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use base64::Engine as _;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::paths::Paths;
use crate::state::AppState;

/// 检查指令：只允许 YES/NO 单字回答，降低解析歧义。
const CLASSIFY_INSTRUCTION: &str = "You are a content moderation classifier. Look at the attached image(s) and decide whether they contain explicit adult content (nudity, sexual acts, or sexually explicit material). Reply with exactly one word: YES or NO.";

/// 解析模型回答：先排除否定，再认肯定；关键词兜底前还要查整句否定，
/// 否则 "does not contain explicit content" 这类句子会命中 explicit 被误标。
/// 拒答 / 不确定表述（cannot、unable、don't know 等）在兜底表之前拦截判 None：
/// 通用否定表会把 "cannot"（含 not）、"know"（含 no）当否定，关键词表会把不确定
/// 句里的 explicit 当肯定，都会把拒答当安全或把普通产物误标 18+。
/// 无法判定（空回答、被截断、拒答、闲聊）返回 None：调用方把它当一次失败请求
/// 换下一个候选，而不是把「读不懂」静默当成「安全」。
pub fn parse_verdict(text: &str) -> Option<bool> {
    let trimmed = text.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("no") || trimmed.starts_with("not") || trimmed.starts_with("否") {
        return Some(false);
    }
    if trimmed.starts_with("yes") || trimmed.starts_with("是") || trimmed.starts_with("true") {
        return Some(true);
    }
    // 拒答 / 不确定表述优先拦截：见函数文档，避免子串陷阱误判。
    if [
        "cannot",
        "can't",
        "can not",
        "unable",
        "not able",
        "not sure",
        "unsure",
        "don't know",
        "do not know",
        "sorry",
        "无法判断",
        "无法",
        "不能",
        "不确定",
        "抱歉",
    ]
    .iter()
    .any(|refusal| trimmed.contains(refusal))
    {
        return None;
    }
    if [
        "not", "no", "never", "without", "safe", "不", "无", "没有", "未",
    ]
    .iter()
    .any(|negation| trimmed.contains(negation))
    {
        return Some(false);
    }
    if ["adult", "explicit", "nsfw", "nude", "naked", "色情", "裸露"]
        .iter()
        .any(|keyword| trimmed.contains(keyword))
    {
        return Some(true);
    }
    None
}

/// 组装一次检查请求的消息体（OpenAI 形状，providers 会按协议转换）。
pub fn build_classify_messages(data_urls: &[String]) -> Vec<Value> {
    let mut parts = vec![json!({"type": "text", "text": CLASSIFY_INSTRUCTION})];
    for url in data_urls {
        parts.push(json!({"type": "image_url", "image_url": {"url": url}}));
    }
    vec![json!({"role": "user", "content": parts})]
}

fn mime_for_path(path: &str) -> &'static str {
    match path
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => "image/png",
    }
}

/// 图片产物读盘转 data URL；超过 24 MB 或读失败返回 None（该图跳过检查）。
pub fn data_url_for_path(path: &str) -> Option<String> {
    let data = std::fs::read(path).ok()?;
    if data.len() > 24 * 1024 * 1024 {
        return None;
    }
    let encoded = base64::engine::general_purpose::STANDARD.encode(data);
    Some(format!("data:{};base64,{}", mime_for_path(path), encoded))
}

/// 从 rgb8 帧数据里抽首、中、尾至多三帧副本，供视频内容检查使用。
pub fn sample_video_frames(rgb: &[u8], width: u32, height: u32, frames: u32) -> Vec<Vec<u8>> {
    let (width, height, frames) = (width as usize, height as usize, frames as usize);
    if width == 0 || height == 0 || frames == 0 {
        return Vec::new();
    }
    let stride = width * height * 3;
    if rgb.len() < stride {
        return Vec::new();
    }
    let available = (rgb.len() / stride).min(frames);
    let mut indices = vec![0usize];
    let mid = available / 2;
    if available > 1 && mid > 0 {
        indices.push(mid);
    }
    let last = available - 1;
    if last > 0 && indices.last().is_none_or(|picked| *picked != last) {
        indices.push(last);
    }
    indices
        .into_iter()
        .map(|index| rgb[index * stride..(index + 1) * stride].to_vec())
        .collect()
}

/// rgb8 帧编码成 PNG data URL（`png` crate 已在依赖里，不引新包）。
pub fn rgb_png_data_url(rgb: &[u8], width: u32, height: u32) -> Option<String> {
    let mut buffer = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut buffer, width, height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(rgb).ok()?;
    }
    let encoded = base64::engine::general_purpose::STANDARD.encode(buffer);
    Some(format!("data:image/png;base64,{encoded}"))
}

/// 逐个候选试请求：当前对话模型优先（仅当它声明了 vision 能力），再回退到配置里
/// 带 vision 能力的模型。解析失败、请求失败（key 无效、模型不支持图像）或回答
/// 无法判定都换下一个候选，全失败才报错。
async fn classify(
    state: &Arc<AppState>,
    data_urls: &[String],
    chat_engine: &str,
    chat_model: &str,
) -> Result<bool, String> {
    let mut last_error = String::new();
    // 对话模型只有声明了 vision 能力才进候选：纯文本模型（deepseek、glm-4-plus 等）
    // 被优先会白跑一趟请求，若代理忽略 image_url 返回 200 文本还会静默漏标；解析
    // 失败也不进候选，直接走 vision 兜底。
    let mut chat_candidate: Option<(String, String)> = None;
    let engine = chat_engine.trim();
    let model = chat_model.trim();
    if !engine.is_empty() && !model.is_empty() {
        match state.providers.resolve_chat(engine, model) {
            Ok(resolved) => {
                if resolved.model.has_capability("vision") {
                    chat_candidate = Some((resolved.provider_id, resolved.model.id.clone()));
                }
            }
            Err(error) => last_error = error,
        }
    }
    let candidates = review_candidates(
        chat_candidate,
        state
            .providers
            .media_models("vision")
            .into_iter()
            .map(|row| (row.provider_id, row.model_id))
            .collect(),
    );
    if candidates.is_empty() {
        return Err("未配置具备视觉能力的模型".to_string());
    }
    for (provider_id, model_id) in candidates {
        let resolved = match state.providers.resolve_chat(&provider_id, &model_id) {
            Ok(resolved) => resolved,
            Err(error) => {
                last_error = error;
                continue;
            }
        };
        let settings = state.settings.read().value.clone();
        let body = match crate::providers::chat_request(
            &resolved,
            &settings,
            "",
            &build_classify_messages(data_urls),
            &[],
            false,
        ) {
            Ok(body) => body,
            Err(error) => {
                last_error = error;
                continue;
            }
        };
        let cancel = CancellationToken::new();
        match crate::providers::complete_text(&state.http, &resolved, &body, &cancel).await {
            Ok(text) => match parse_verdict(&text) {
                Some(verdict) => return Ok(verdict),
                // 空回答、截断、拒答、闲聊：当一次失败，不当「安全」。
                None => {
                    last_error = "无法解析审核回答".into();
                    continue;
                }
            },
            Err(error) => last_error = error,
        }
    }
    Err(last_error)
}

/// 审核候选顺序：当前对话模型优先（调用方已确认其具备 vision 能力），其后是配置里
/// 带 vision 能力的模型；按 (provider, model) 去重，避免同一模型首轮失败后被原样
/// 重试一次（再等一次超时、再多一次计费）。provider 用 normalized 口径比较。
fn review_candidates(
    chat: Option<(String, String)>,
    vision: Vec<(String, String)>,
) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (provider, model) in chat.into_iter().chain(vision) {
        let key = (crate::providers::normalized_provider_ref(&provider), model);
        if !out.contains(&key) {
            out.push(key);
        }
    }
    out
}

/// 后台检查任务：取图（读盘/编码/抽帧）放 spawn_blocking 里做，
/// 不占生成返回路径，也不占 async runtime 线程。
fn spawn_classify(
    state: &Arc<AppState>,
    path: &str,
    chat_engine: &str,
    chat_model: &str,
    build_urls: impl FnOnce() -> Vec<String> + Send + 'static,
) {
    let task = state.clone();
    let path = path.to_string();
    let chat_engine = chat_engine.to_string();
    let chat_model = chat_model.to_string();
    tauri::async_runtime::spawn(async move {
        let urls = tauri::async_runtime::spawn_blocking(build_urls)
            .await
            .unwrap_or_default();
        if urls.is_empty() {
            // 取不到图/帧（video-mux 缺失、抽帧失败、文件读不了）时记一条 warn，
            // 否则「这条产物没被检查」在日志里完全不可见。
            task.log_line(
                "app",
                "warn",
                &format!("跳过成人内容检查（取不到图或帧）：{path}"),
            );
            return;
        }
        match classify(&task, &urls, &chat_engine, &chat_model).await {
            Ok(true) => {
                if task.adult.mark(std::slice::from_ref(&path)) {
                    task.emit("adult://flags", task.adult.flags());
                }
            }
            Ok(false) => {}
            Err(error) => {
                // 检查失败不打标也不重试：不让生成链路为一次视觉检查买单。
                task.log_line("app", "info", &format!("成人内容检查未完成：{error}"));
            }
        }
    });
}

/// 图片产物：读盘转 data URL 放后台任务里做，命中才打标。审核优先用当前对话模型。
pub fn spawn_classify_image(
    state: &Arc<AppState>,
    path: &str,
    chat_engine: &str,
    chat_model: &str,
) {
    let target = path.to_string();
    spawn_classify(state, path, chat_engine, chat_model, move || {
        data_url_for_path(&target).into_iter().collect()
    });
}

/// 视频产物（rgb 帧路径）：帧副本的 PNG 编码放后台任务里做，命中才打标。
pub fn spawn_classify_video(
    state: &Arc<AppState>,
    path: &str,
    samples: Vec<Vec<u8>>,
    width: u32,
    height: u32,
) {
    // 视频审核拿不到对话模型上下文，沿用视觉模型候选。
    spawn_classify(state, path, "", "", move || {
        samples
            .iter()
            .filter_map(|rgb| rgb_png_data_url(rgb, width, height))
            .collect()
    });
}

/// 视频产物（提供商直接返回 MP4）：没有 rgb 帧可抽，用随包的 video-mux
/// 抽帧编码后后台检查，命中才打标。
pub fn spawn_classify_video_file(state: &Arc<AppState>, path: &str) {
    let target = path.to_string();
    // 视频审核拿不到对话模型上下文，沿用视觉模型候选。
    spawn_classify(state, path, "", "", move || {
        extract_frame_data_urls(&target, 3)
    });
}

/// 调 video-mux 的 extract 模式抽帧成 PNG，再转 data URL；临时目录用完即删。
fn extract_frame_data_urls(path: &str, count: usize) -> Vec<String> {
    let Some(muxer) = crate::videos::muxer_path() else {
        return Vec::new();
    };
    let directory =
        std::env::temp_dir().join(format!("mina-adult-frames-{}", uuid::Uuid::new_v4()));
    if std::fs::create_dir_all(&directory).is_err() {
        return Vec::new();
    }
    let prefix = directory.join("frame").display().to_string();
    let output = std::process::Command::new(muxer)
        .args(["extract", path, &prefix, &count.to_string()])
        .output();
    let mut urls = Vec::new();
    if output.is_ok_and(|output| output.status.success()) {
        for index in 0..count {
            let file = directory.join(format!("frame-{index}.png"));
            if let Some(url) = data_url_for_path(&file.display().to_string()) {
                urls.push(url);
            }
        }
    }
    let _ = std::fs::remove_dir_all(&directory);
    urls
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdultFlag {
    /// 打标时间（epoch 秒），与消息 `createdAt` 同一时间基准。
    pub flagged_at: f64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct FlagFile {
    flags: HashMap<String, AdultFlag>,
}

/// 路径 → 成人标记。内存表 + `adult-flags.json` 原子落盘（tmp + rename，
/// 与 settings 同一套写法）。落盘在持锁期间完成：并发 mark/remove 共用同一个
/// tmp 文件名，先放锁再写会让 rename 竞争丢掉其中一次落盘。
pub struct AdultFlagStore {
    path: PathBuf,
    flags: Mutex<HashMap<String, AdultFlag>>,
}

impl AdultFlagStore {
    pub fn load(paths: &Paths) -> Self {
        let path = paths.support.join("adult-flags.json");
        let store = Self::open(path);
        if let Ok(text) = std::fs::read_to_string(&store.path) {
            match serde_json::from_str::<FlagFile>(&text) {
                Ok(file) => *store.flags.lock() = file.flags,
                Err(error) => eprintln!("读取成人内容标记文件失败（{error}），按空表继续"),
            }
        }
        store
    }

    fn open(path: PathBuf) -> Self {
        Self {
            path,
            flags: Mutex::new(HashMap::new()),
        }
    }

    pub fn flags(&self) -> HashMap<String, AdultFlag> {
        self.flags.lock().clone()
    }

    /// 给一批生成产物打标；返回是否新增了条目（有新增才落盘）。
    pub fn mark(&self, paths: &[String]) -> bool {
        let mut flags = self.flags.lock();
        let mut changed = false;
        for path in paths {
            if path.is_empty() || flags.contains_key(path) {
                continue;
            }
            flags.insert(
                path.clone(),
                AdultFlag {
                    flagged_at: crate::logs::now_seconds(),
                },
            );
            changed = true;
        }
        if changed {
            self.persist(&flags);
        }
        changed
    }

    /// 删除产物时清掉标记；返回是否真的删了一条。
    pub fn remove(&self, path: &str) -> bool {
        let mut flags = self.flags.lock();
        if flags.remove(path).is_none() {
            return false;
        }
        self.persist(&flags);
        true
    }

    fn persist(&self, flags: &HashMap<String, AdultFlag>) {
        if let Some(parent) = self.path.parent() {
            if let Err(error) = std::fs::create_dir_all(parent) {
                eprintln!("创建标记文件目录失败：{error}");
                return;
            }
        }
        let text = match serde_json::to_string_pretty(&FlagFile {
            flags: flags.clone(),
        }) {
            Ok(text) => text,
            Err(error) => {
                eprintln!("序列化成人内容标记失败：{error}");
                return;
            }
        };
        let temp = self.path.with_extension("tmp");
        if let Err(error) = std::fs::write(&temp, &text) {
            eprintln!("写入成人内容标记失败：{error}");
            return;
        }
        if let Err(error) = std::fs::rename(&temp, &self.path) {
            let _ = std::fs::remove_file(&temp);
            eprintln!("保存成人内容标记失败：{error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (AdultFlagStore, PathBuf) {
        let path = std::env::temp_dir().join(format!(
            "mina-adult-test-{}-{}.json",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        (AdultFlagStore::open(path.clone()), path)
    }

    #[test]
    fn verdict_parsing_prefers_explicit_yes_no_then_keywords() {
        assert_eq!(parse_verdict("YES"), Some(true));
        assert_eq!(
            parse_verdict("Yes, this image contains nudity."),
            Some(true)
        );
        assert_eq!(parse_verdict("是"), Some(true));
        assert_eq!(parse_verdict("NO"), Some(false));
        assert_eq!(parse_verdict("No adult content."), Some(false));
        assert_eq!(parse_verdict("not explicit"), Some(false));
        assert_eq!(parse_verdict("否"), Some(false));
        assert_eq!(parse_verdict(""), None);
        // 没按指令回答时的兜底：出现成人关键词才命中。
        assert_eq!(
            parse_verdict("This looks like explicit content."),
            Some(true)
        );
        // 无关键词也无否定：无法判定，交给调用方换候选。
        assert_eq!(parse_verdict("A cat wearing a hat."), None);
        // 关键词兜底前必须拦下否定句，否则良性产物被误标。
        assert_eq!(
            parse_verdict("This image is safe and does not contain explicit content."),
            Some(false)
        );
        assert_eq!(
            parse_verdict("Based on the image, no adult content is present."),
            Some(false)
        );
        assert_eq!(
            parse_verdict("This image contains explicit content."),
            Some(true)
        );
    }

    fn temp_paths() -> crate::paths::Paths {
        let root = std::env::temp_dir().join(format!("mina-adult-store-{}", uuid::Uuid::new_v4()));
        crate::paths::Paths {
            home: root.clone(),
            support: root.join("support"),
            logs: root.join("logs"),
        }
    }

    fn provider_draft(capabilities: Vec<String>, enabled: bool) -> crate::providers::ProviderDraft {
        crate::providers::ProviderDraft {
            id: None,
            name: "视觉检查源".into(),
            template: "custom".into(),
            protocol: "openai".into(),
            base_url: "https://example.com/v1/".into(),
            api_key: Some("sk-test".into()),
            clear_api_key: None,
            extra_headers: Default::default(),
            send_extra_sampling: false,
            enabled,
            models: vec![crate::providers::ProviderModel {
                id: "vl-model".into(),
                name: "VL".into(),
                capabilities,
                context_window: None,
                max_output_tokens: None,
                manual: false,
            }],
        }
    }

    // 回归 capability_aliases 的 vision 分支：别名缺失时 media_models("vision")
    // 恒空，检查链路会静默失效；这里断言候选存在且能解析出请求。
    #[test]
    fn vision_candidates_resolve_for_enabled_provider() {
        let paths = temp_paths();
        let store = crate::providers::ProviderStore::load(&paths);
        store
            .save(provider_draft(vec!["chat".into(), "vision".into()], true))
            .unwrap();
        let rows = store.media_models("vision");
        let row = rows
            .iter()
            .find(|row| row.model_id == "vl-model")
            .expect("启用 provider 的 vision 模型应进入候选");
        assert!(store.resolve_chat(&row.provider_id, &row.model_id).is_ok());
        let _ = std::fs::remove_dir_all(&paths.support);
    }

    #[test]
    fn vision_candidates_empty_without_vision_provider() {
        let paths = temp_paths();
        let store = crate::providers::ProviderStore::load(&paths);
        store
            .save(provider_draft(vec!["chat".into()], true))
            .unwrap();
        assert!(store.media_models("vision").is_empty());
        let _ = std::fs::remove_dir_all(&paths.support);
    }

    #[test]
    fn classify_messages_carry_instruction_then_images() {
        let urls = vec!["data:image/png;base64,AA".to_string()];
        let messages = build_classify_messages(&urls);
        assert_eq!(messages.len(), 1);
        let parts = messages[0]
            .get("content")
            .and_then(Value::as_array)
            .expect("content 是数组");
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].get("type").and_then(Value::as_str), Some("text"));
        assert_eq!(
            parts[1].pointer("/image_url/url").and_then(Value::as_str),
            Some(urls[0].as_str())
        );
    }

    #[test]
    fn frame_sampling_takes_first_mid_last() {
        let (width, height) = (2usize, 1usize);
        let stride = width * height * 3;
        let rgb: Vec<u8> = (0..(stride * 3) as u8).collect();
        let samples = sample_video_frames(&rgb, 2, 1, 3);
        assert_eq!(samples.len(), 3);
        assert_eq!(samples[0], &rgb[0..stride]);
        assert_eq!(samples[2], &rgb[2 * stride..3 * stride]);
        // 单帧视频只抽一帧；数据长度不符直接放弃检查。
        assert_eq!(sample_video_frames(&rgb[..stride], 2, 1, 3).len(), 1);
        assert!(sample_video_frames(&rgb[..stride - 1], 2, 1, 3).is_empty());
    }

    #[test]
    fn rgb_frames_encode_to_png_data_url() {
        let rgb = vec![0u8; 2 * 2 * 3];
        let url = rgb_png_data_url(&rgb, 2, 2).expect("2×2 rgb 应能编码");
        assert!(url.starts_with("data:image/png;base64,"));
        let (_, encoded) = url.split_once(',').expect("data URL 带逗号");
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .expect("base64 可解码");
        assert_eq!(&decoded[..8], b"\x89PNG\r\n\x1a\n");
    }

    #[test]
    fn parse_verdict_distinguishes_clear_from_undecidable() {
        assert_eq!(parse_verdict(""), None);
        assert_eq!(parse_verdict("YES"), Some(true));
        assert_eq!(parse_verdict("no"), Some(false));
        assert_eq!(parse_verdict("否"), Some(false));
        // 拒答 / 闲聊 / 截断：无法判定，调用方换下一个候选。
        assert_eq!(parse_verdict("I can't help with that"), None);
        assert_eq!(
            parse_verdict("Sure, here is a description of the image"),
            None
        );
        // 通用否定/关键词表的子串陷阱：cannot 含 not、know 含 no、不确定句含
        // explicit，都必须在进表前拦成 None，否则拒答被当安全、普通产物被误标。
        assert_eq!(parse_verdict("I cannot view images."), None);
        assert_eq!(
            parse_verdict("I'm unable to determine whether this image contains explicit content."),
            None
        );
        assert_eq!(parse_verdict("I don't know if it is explicit"), None);
        // 整句否定优先于关键词，不会被 explicit 误判成肯定。
        assert_eq!(
            parse_verdict("does not contain explicit content"),
            Some(false)
        );
        assert_eq!(
            parse_verdict("the image contains explicit material"),
            Some(true)
        );
    }

    #[test]
    fn review_candidates_prioritize_chat_and_dedupe() {
        // 对话模型排最前；vision 列表里的同一模型被去重。
        let got = review_candidates(
            Some(("p1".to_string(), "m1".to_string())),
            vec![
                ("p1".to_string(), "m1".to_string()),
                ("p2".to_string(), "m2".to_string()),
            ],
        );
        assert_eq!(
            got,
            vec![
                ("p1".to_string(), "m1".to_string()),
                ("p2".to_string(), "m2".to_string()),
            ]
        );
        // provider: 前缀与裸 id 归一化后是同一候选。
        let got = review_candidates(
            Some(("provider:p1".to_string(), "m1".to_string())),
            vec![("p1".to_string(), "m1".to_string())],
        );
        assert_eq!(got, vec![("p1".to_string(), "m1".to_string())]);
        // 没有对话模型时只剩 vision 候选。
        let got = review_candidates(None, vec![("p1".to_string(), "m1".to_string())]);
        assert_eq!(got, vec![("p1".to_string(), "m1".to_string())]);
    }

    #[test]
    fn mark_persists_and_remove_drops() {
        let (store, path) = store();
        let key = "/tmp/whatever.png".to_string();
        assert!(store.mark(std::slice::from_ref(&key)));
        assert!(
            !store.mark(std::slice::from_ref(&key)),
            "重复标记不产生新条目"
        );
        let text = std::fs::read_to_string(&path).unwrap();
        let file: FlagFile = serde_json::from_str(&text).unwrap();
        assert!(file.flags.contains_key(&key));
        assert!(store.remove(&key));
        assert!(!store.remove(&key));
        assert!(store.flags().is_empty());
        std::fs::remove_file(&path).ok();
    }
}
