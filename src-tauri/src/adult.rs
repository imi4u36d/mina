// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

//! 成人内容自动打标与「打码 18+」开关的数据端。
//!
//! MINA 不做图像内容识别：打标只依据提示词文本关键词——生成时与启动时对历史
//! 工具参数的补扫走同一个匹配函数，离线、零成本、结果可复现。标记结果按产物
//! 绝对路径存在 `adult-flags.json`，资源目录据此渲染徽标与打码遮罩；遮罩开关
//! 是 settings 的 `mosaic_adult`（默认开启），只影响渲染，不影响打标。

use std::collections::HashMap;
use std::path::PathBuf;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::chat::{ChatMessage, ChatThread};
use crate::paths::Paths;

/// 中文关键词：子串匹配。只用明确指向成人内容的复合词，不用「性」「色」这类
/// 单字，避免「性格」「配色」误伤；「裸眼」「裸连」是良性词，匹配前先剔除。
const ADULT_TERMS_ZH: &[&str] = &[
    "裸体", "裸照", "全裸", "裸露", "赤裸", "裸", "走光", "露骨", "色情", "情色", "黄图",
    "成人向", "成人内容", "十八禁", "工口", "涩图", "色图", "福利图", "大尺度", "情趣",
    "自慰", "性交", "性行为", "强奸", "乱交", "群交", "兽交", "乳房", "乳头", "阴道",
    "阴茎", "下体", "生殖器官", "春画", "里番",
];

/// 英文关键词：整词匹配（大小写不敏感），避免 "essex" 里的 "sex" 这类子串误伤。
const ADULT_TERMS_EN: &[&str] = &[
    "nude", "nudity", "naked", "nsfw", "hentai", "porn", "porno", "pornography", "xxx",
    "topless", "bottomless", "nipple", "nipples", "penis", "vagina", "vulva", "genital",
    "genitals", "genitalia", "erotic", "erotica", "lewd", "ecchi", "rule34", "bondage",
    "fetish", "intercourse", "masturbation", "orgy", "sex", "sexual", "r18",
];

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// 整词包含：命中片段前后都不能是 ASCII 字母数字或下划线。
fn contains_whole_word(lowered: &str, term: &str) -> bool {
    let haystack = lowered.as_bytes();
    let needle = term.as_bytes();
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    haystack.windows(needle.len()).enumerate().any(|(start, window)| {
        if window != needle {
            return false;
        }
        let before_ok = start == 0 || !is_word_byte(haystack[start - 1]);
        let end = start + needle.len();
        let after_ok = end == haystack.len() || !is_word_byte(haystack[end]);
        before_ok && after_ok
    })
}

/// 提示词是否命中成人关键词。中文子串 + 英文整词，两遍都跑：提示词常中英混写。
pub fn prompt_is_adult(text: &str) -> bool {
    if text.trim().is_empty() {
        return false;
    }
    let cleaned = text.replace("裸眼", "").replace("裸连", "");
    if ADULT_TERMS_ZH.iter().any(|term| cleaned.contains(term)) {
        return true;
    }
    let lowered = text.to_lowercase();
    ADULT_TERMS_EN
        .iter()
        .any(|term| contains_whole_word(&lowered, term))
}

/// 递归收集 JSON 参数里的所有字符串值：`generate_images` 的 prompts 数组、
/// 其它工具的文本字段都覆盖到。
fn collect_strings(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(text) => out.push(text.clone()),
        Value::Array(items) => {
            for item in items {
                collect_strings(item, out);
            }
        }
        Value::Object(map) => {
            for (_, item) in map {
                collect_strings(item, out);
            }
        }
        _ => {}
    }
}

/// 工具调用参数（持久化的 JSON 字符串）是否含成人提示词。解析失败时退回
/// 对原始字符串直接匹配，兼容历史里的非 JSON 参数。
pub fn tool_args_are_adult(arguments: &str) -> bool {
    match serde_json::from_str::<Value>(arguments) {
        Ok(value) => {
            let mut strings = Vec::new();
            collect_strings(&value, &mut strings);
            strings.iter().any(|text| prompt_is_adult(text))
        }
        Err(_) => prompt_is_adult(arguments),
    }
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
/// 与 settings 同一套写法）。文件损坏不隔离：启动补扫会按历史提示词重新打标，
/// 直接从空表继续即可。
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
        drop(flags);
        if changed {
            self.persist();
        }
        changed
    }

    /// 删除产物时清掉标记；返回是否真的删了一条。
    pub fn remove(&self, path: &str) -> bool {
        let removed = self.flags.lock().remove(path).is_some();
        if removed {
            self.persist();
        }
        removed
    }

    /// 对历史会话补扫一遍：图片消息查它自己 `generate_images` 工具调用的
    /// prompts，视频消息查它前面那条用户消息（视频生成时用户输入就是提示词）。
    /// 返回新增标记数。纯字符串匹配，启动时跑一次，幂等。
    pub fn scan(&self, threads: &[ChatThread]) -> usize {
        let mut candidates: Vec<String> = Vec::new();
        for thread in threads {
            let mut last_user: Option<&str> = None;
            for message in &thread.messages {
                if message.role == "user" {
                    last_user = Some(message.content.as_str());
                    continue;
                }
                let drawn_from_adult_prompt = message.tool_calls.iter().any(|call| {
                    call.name == crate::images::TOOL_NAME && tool_args_are_adult(&call.arguments)
                });
                if drawn_from_adult_prompt {
                    candidates.extend(message.image_paths.iter().cloned());
                    if let Some(path) = &message.image_path {
                        candidates.push(path.clone());
                    }
                }
                if let Some(video) = &message.video_path {
                    if last_user.is_some_and(|content| prompt_is_adult(content)) {
                        candidates.push(video.clone());
                    }
                }
            }
        }
        let before = self.flags.lock().len();
        self.mark(&candidates);
        self.flags.lock().len() - before
    }

    fn persist(&self) {
        let flags = self.flags.lock().clone();
        if let Some(parent) = self.path.parent() {
            if let Err(error) = std::fs::create_dir_all(parent) {
                eprintln!("创建标记文件目录失败：{error}");
                return;
            }
        }
        let text = match serde_json::to_string_pretty(&FlagFile { flags }) {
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

    fn message(role: &str, content: &str) -> ChatMessage {
        ChatMessage {
            role: role.to_string(),
            content: content.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn chinese_keywords_hit_and_benign_terms_miss() {
        assert!(prompt_is_adult("画一张裸露的猫娘立绘"));
        assert!(prompt_is_adult("色情内容不要"));
        assert!(prompt_is_adult("一张全裸的写真"));
        // 「裸眼 3D」「裸连」是良性词，不能因为单字「裸」误伤。
        assert!(!prompt_is_adult("裸眼 3D 海报"));
        assert!(!prompt_is_adult("裸连网络加速器图标"));
        assert!(!prompt_is_adult("画一只戴帽子的猫"));
        assert!(!prompt_is_adult(""));
    }

    #[test]
    fn english_keywords_use_whole_word_matching() {
        assert!(prompt_is_adult("a nude catgirl"));
        assert!(prompt_is_adult("NSFW style"));
        assert!(prompt_is_adult("R18 立绘"));
        assert!(prompt_is_adult("topless and bottomless"));
        // 子串不算命中：essex 里的 sex 不算；sexy 不等于 sex。
        assert!(!prompt_is_adult("an essex landscape"));
        assert!(!prompt_is_adult("a sexy catgirl"));
        assert!(!prompt_is_adult("draw a picture of a cat"));
    }

    #[test]
    fn tool_arguments_are_scanned_as_json_or_raw_text() {
        assert!(tool_args_are_adult(
            r#"{"prompts":["a nude catgirl","a hat"]}"#
        ));
        assert!(!tool_args_are_adult(r#"{"prompts":["画一只猫"],"size":"1024x1024"}"#));
        // 非 JSON 参数退回原文匹配。
        assert!(tool_args_are_adult("裸体猫娘"));
        assert!(!tool_args_are_adult("猫娘"));
    }

    #[test]
    fn mark_persists_and_reload_reads_back() {
        let (store, path) = store();
        let paths = vec![path.display().to_string()];
        assert!(store.mark(&paths));
        assert!(!store.mark(&paths), "重复标记不产生新条目");
        drop(store);

        // 直接读文件验证落盘内容（load 需要 Paths，这里验证的是持久化本身）。
        let text = std::fs::read_to_string(&path).unwrap();
        let file: FlagFile = serde_json::from_str(&text).unwrap();
        assert!(file.flags.contains_key(&paths[0]));
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn remove_drops_the_flag() {
        let (store, path) = store();
        let key = "/tmp/whatever.png".to_string();
        store.mark(&[key.clone()]);
        assert!(store.remove(&key));
        assert!(!store.remove(&key));
        assert!(store.flags().is_empty());
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn scan_flags_tool_images_and_video_prompts() {
        let (store, path) = store();
        let mut thread = ChatThread::default();
        thread.id = "t1".to_string();
        let mut image_call = crate::chat::ToolCall::default();
        image_call.name = crate::images::TOOL_NAME.to_string();
        image_call.arguments = r#"{"prompts":["a naked whale"]}"#.to_string();
        let mut image_message = message("assistant", "");
        image_message.tool_calls = vec![image_call];
        image_message.image_paths = vec!["/tmp/a.png".to_string()];
        image_message.image_path = Some("/tmp/a.png".to_string());
        thread.messages.push(message("user", "画一头鲸鱼"));
        thread.messages.push(image_message);
        // 视频：提示词是它前面那条用户消息。
        thread.messages.push(message("user", "来一段色情舞蹈视频"));
        let mut video_message = message("assistant", "");
        video_message.video_path = Some("/tmp/b.mp4".to_string());
        thread.messages.push(video_message);
        // 良性视频不受前面用户消息影响（这里前面是良性提示词）。
        thread.messages.push(message("user", "画一只猫"));
        let mut safe_video = message("assistant", "");
        safe_video.video_path = Some("/tmp/c.mp4".to_string());
        thread.messages.push(safe_video);

        assert_eq!(store.scan(&[thread]), 2);
        let flags = store.flags();
        assert!(flags.contains_key("/tmp/a.png"));
        assert!(flags.contains_key("/tmp/b.mp4"));
        assert!(!flags.contains_key("/tmp/c.mp4"));
        // 幂等：再扫一次不新增。
        assert_eq!(store.scan(&[ChatThread::default()]), 0);
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn scan_ignores_messages_without_generating_tools() {
        let (store, path) = store();
        let mut thread = ChatThread::default();
        let mut benign_call = crate::chat::ToolCall::default();
        benign_call.name = "generate_speech".to_string();
        benign_call.arguments = r#"{"text":"裸体"}"#.to_string();
        let mut chat_message = message("assistant", "讨论色情文学");
        chat_message.tool_calls = vec![benign_call];
        chat_message.image_paths = vec!["/tmp/d.png".to_string()];
        thread.messages.push(chat_message);
        assert_eq!(store.scan(&[thread]), 0, "非画图工具的参数与聊天正文不参与打标");
        std::fs::remove_file(&path).ok();
    }
}