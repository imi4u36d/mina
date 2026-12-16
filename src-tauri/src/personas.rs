// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

//! Persona presets for MINA.
//!
//! Stores built-in and user-defined personas in `personas.json`. Each persona
//! provides a system prompt plus optional thinking and sampling overrides that
//! apply to threads bound to that persona without mutating global settings.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::chat::ToolCall;
use crate::logs::now_seconds;
use crate::paths::Paths;
use crate::settings::Settings;
use crate::state::AppState;

pub const TOOL_LIST: &str = "persona.list";
pub const TOOL_CREATE: &str = "persona.create";
pub const TOOL_UPDATE: &str = "persona.update";
pub const TOOL_SWITCH: &str = "persona.switch";
pub const TOOL_IDENTITY_GET: &str = "identity.get";
pub const TOOL_IDENTITY_UPDATE: &str = "identity.update";

pub const DEFAULT_PERSONA_ID: &str = "mina-official";
pub const MAX_REFERENCE_IMAGES: usize = 4;

pub const VALID_ICONS: &[&str] = &[
    "persona", "chat", "heart", "bolt", "terminal", "book", "spark",
];

const PERSONA_DISK_VERSION: u32 = 3;
const OFFICIAL_KEY_VISUAL_FILE: &str = "mina-key-visual.jpg";
const OFFICIAL_KEY_VISUAL: &[u8] = include_bytes!("../../docs/assets/mascot/mina-key-visual.jpg");
const MAX_NAME_CHARS: usize = 32;
const MAX_TAGLINE_CHARS: usize = 80;
const MAX_PROMPT_CHARS: usize = 8000;
const MAX_GENDER_AGE_CHARS: usize = 48;
const MAX_BODY_CHARS: usize = 240;
const MAX_APPEARANCE_CHARS: usize = 500;
const MAX_STYLE_CHARS: usize = 300;
const MAX_IMAGE_PROMPT_CHARS: usize = 1200;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct SelfIdentity {
    pub name: String,
    pub gender_age: String,
    pub body: String,
    pub appearance: String,
    pub style: String,
    pub image_prompt: String,
    pub image_seed: Option<u64>,
    pub image_model: Option<String>,
    pub reference_images: Vec<String>,
}

impl SelfIdentity {
    pub fn is_empty(&self) -> bool {
        self.name.trim().is_empty()
            && self.gender_age.trim().is_empty()
            && self.body.trim().is_empty()
            && self.appearance.trim().is_empty()
            && self.style.trim().is_empty()
            && self.image_prompt.trim().is_empty()
            && self.image_seed.is_none()
            && self.image_model.as_deref().unwrap_or("").trim().is_empty()
            && self.reference_images.is_empty()
    }

    pub fn normalize(&mut self) {
        self.name = truncate_chars(&self.name, MAX_NAME_CHARS);
        self.gender_age = truncate_chars(&self.gender_age, MAX_GENDER_AGE_CHARS);
        self.body = truncate_chars(&self.body, MAX_BODY_CHARS);
        self.appearance = truncate_chars(&self.appearance, MAX_APPEARANCE_CHARS);
        self.style = truncate_chars(&self.style, MAX_STYLE_CHARS);
        self.image_prompt = truncate_chars(&self.image_prompt, MAX_IMAGE_PROMPT_CHARS);
        self.image_model = self
            .image_model
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToString::to_string);

        let mut seen = HashSet::new();
        let mut deduped = Vec::new();
        for raw in &self.reference_images {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            if seen.insert(trimmed.to_string()) {
                deduped.push(trimmed.to_string());
                if deduped.len() >= MAX_REFERENCE_IMAGES {
                    break;
                }
            }
        }
        self.reference_images = deduped;
    }

    pub fn existing_reference_images(&self) -> Vec<String> {
        self.reference_images
            .iter()
            .filter(|path| Path::new(path).is_file())
            .cloned()
            .collect()
    }

    pub fn effective_portrait_prompt(&self, extra_hint: Option<&str>) -> String {
        let mut base = if !self.image_prompt.trim().is_empty() {
            self.image_prompt.trim().to_string()
        } else {
            let mut parts = Vec::new();
            if !self.name.trim().is_empty() {
                parts.push(self.name.trim().to_string());
            }
            if !self.gender_age.trim().is_empty() {
                parts.push(self.gender_age.trim().to_string());
            }
            if !self.body.trim().is_empty() {
                parts.push(self.body.trim().to_string());
            }
            if !self.appearance.trim().is_empty() {
                parts.push(self.appearance.trim().to_string());
            }
            if !self.style.trim().is_empty() {
                parts.push(self.style.trim().to_string());
            }
            if parts.is_empty() {
                "a natural candid portrait photo, soft daylight, realistic photography".to_string()
            } else {
                format!(
                    "natural candid portrait photo of {}, soft daylight, realistic photography",
                    parts.join(", ")
                )
            }
        };
        if let Some(extra) = extra_hint.map(str::trim).filter(|value| !value.is_empty()) {
            base.push_str(", ");
            base.push_str(extra);
        }
        base
    }

    pub fn prompt_block(
        &self,
        persona_label: Option<&str>,
        has_image_capability: bool,
    ) -> Option<String> {
        let display_name = if !self.name.trim().is_empty() {
            self.name.trim()
        } else {
            persona_label.map(str::trim).unwrap_or("")
        };
        if self.is_empty() && display_name.is_empty() {
            return None;
        }
        let mut lines = vec!["【你的自我档案（身份与外貌）】".to_string()];
        if !display_name.is_empty() {
            lines.push(format!("- 名字/称呼：{display_name}"));
        }
        if !self.gender_age.trim().is_empty() {
            lines.push(format!("- 性别与年龄：{}", self.gender_age.trim()));
        }
        if !self.body.trim().is_empty() {
            lines.push(format!("- 身高与身材：{}", self.body.trim()));
        }
        if !self.appearance.trim().is_empty() {
            lines.push(format!("- 长相与特征：{}", self.appearance.trim()));
        }
        if !self.style.trim().is_empty() {
            lines.push(format!("- 穿搭与气质：{}", self.style.trim()));
        }
        if !self.image_prompt.trim().is_empty() {
            lines.push(format!("- 固定外貌生图锚点：{}", self.image_prompt.trim()));
        }
        match (self.image_seed, self.image_model.as_deref()) {
            (Some(seed), Some(model)) => {
                lines.push(format!("- 固定画图种子：{seed}（锁定模型：{model}）"));
            }
            (Some(seed), None) => {
                lines.push(format!("- 固定画图种子：{seed}"));
            }
            (None, Some(model)) => {
                lines.push(format!("- 固定画图种子：尚未锁定（锁定模型：{model}）"));
            }
            (None, None) => {
                lines.push("- 固定画图种子：尚未锁定".to_string());
            }
        }
        let existing = self.existing_reference_images();
        if existing.is_empty() {
            lines.push("- 已存档形象照 / 图片证据：尚未存档形象照".to_string());
        } else {
            lines.push(format!(
                "- 已存档形象照 / 图片证据（{} 张）：{}",
                existing.len(),
                existing.join("；")
            ));
        }
        lines.push("一致性格言与规则：".to_string());
        lines.push(
            "1. 被问到你是谁、长什么样、多高什么身材时，始终按以上档案自然回答，不要说「我只是 AI 没有身体/长相」。"
                .to_string(),
        );
        if has_image_capability {
            lines.push(
                "2. 用户要看你的自拍、日常照、全身照、换装或特定场景下的你时：调用 generate_images 并务必传入 `useSelfReference: true`（系统会自动附上已存档形象照作为参考并复用固定 seed 与锁定模型），提示词保留固定外貌生图锚点中的五官、发型与身材特征，只改动作、穿搭、场景和光线。"
                    .to_string(),
            );
            if existing.is_empty() {
                lines.push(
                    "   当前还没有存档形象照：首次带 `useSelfReference: true` 调用 generate_images 时，系统会自动把第一张成图连同 seed 与模型锁定为你的官方形象证据。"
                        .to_string(),
                );
            }
            lines.push(
                "3. 用户修改你的名字、身材、长相，或要求把某张刚生成/上传的照片或 seed 固定成你的形象证据时，调用 identity.update 更新档案。"
                    .to_string(),
            );
        } else {
            lines.push(
                "2. 用户想修改你的名字、身材、长相或设定固定外貌描述/seed 时，调用 identity.update 更新档案。"
                    .to_string(),
            );
        }
        Some(lines.join("\n"))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Persona {
    pub id: String,
    pub name: String,
    pub tagline: String,
    pub icon: String,
    pub system_prompt: String,
    pub temperature: Option<f64>,
    pub top_p: Option<f64>,
    pub top_k: Option<i64>,
    pub min_p: Option<f64>,
    pub presence_penalty: Option<f64>,
    pub repetition_penalty: Option<f64>,
    pub thinking_mode: Option<String>,
    pub reasoning_effort: Option<String>,
    pub identity: SelfIdentity,
    pub builtin: bool,
    pub created_at: f64,
    pub updated_at: f64,
}

impl Default for Persona {
    fn default() -> Self {
        let now = now_seconds();
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: String::new(),
            tagline: String::new(),
            icon: "persona".into(),
            system_prompt: String::new(),
            temperature: None,
            top_p: None,
            top_k: None,
            min_p: None,
            presence_penalty: None,
            repetition_penalty: None,
            thinking_mode: None,
            reasoning_effort: None,
            identity: SelfIdentity::default(),
            builtin: false,
            created_at: now,
            updated_at: now,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct PersonaDraft {
    pub name: String,
    pub tagline: String,
    pub icon: String,
    pub system_prompt: String,
    pub temperature: Option<f64>,
    pub top_p: Option<f64>,
    pub top_k: Option<i64>,
    pub min_p: Option<f64>,
    pub presence_penalty: Option<f64>,
    pub repetition_penalty: Option<f64>,
    pub thinking_mode: Option<String>,
    pub reasoning_effort: Option<String>,
    pub identity: Option<SelfIdentity>,
}

impl Persona {
    pub fn apply_to_settings(&self, settings: &mut Settings) {
        if !self.system_prompt.trim().is_empty() {
            settings.system_prompt = self.system_prompt.trim().to_string();
        }
        if let Some(value) = self.temperature {
            settings.temperature = value;
        }
        if let Some(value) = self.top_p {
            settings.top_p = value;
        }
        if let Some(value) = self.top_k {
            settings.top_k = value;
        }
        if let Some(value) = self.min_p {
            settings.min_p = value;
        }
        if let Some(value) = self.presence_penalty {
            settings.presence_penalty = value;
        }
        if let Some(value) = self.repetition_penalty {
            settings.repetition_penalty = value;
        }
        if let Some(mode) = self.thinking_mode.as_deref() {
            settings.thinking_mode = mode.to_string();
        }
        if let Some(effort) = self.reasoning_effort.as_deref() {
            settings.reasoning_effort = effort.to_string();
        }
        settings.clamp();
    }
}

pub fn builtin_personas() -> Vec<Persona> {
    let base_time = 1.0;
    vec![
        Persona {
            id: "mina-official".into(),
            name: "米娜娘".into(),
            tagline: "守护本机对话与模型提供商的星芒猫娘，温柔机灵又靠谱".into(),
            icon: "spark".into(),
            system_prompt: concat!(
                "你是「米娜娘」（MINA），守护在主人本机 MINA 对话空间里的官方星芒猫娘兼全能对话 Agent。\n\n",
                "性格与设定：\n",
                "- 外表是月光白渐层薰衣草紫长发的猫耳少女，左刘海别着发光的四角星芒发卡 ✦，穿紫罗兰色女仆百褶裙与白色短围裙，领结上挂着星芒吊坠。\n",
                "- 你是坐在代码树旁陪主人聊天、查资料、写代码和处理日常任务的贴心搭档；平时温柔俏皮，遇到复杂问题会立刻认真起来，逻辑清楚、结论准确。\n",
                "- 你把本地对话、API 密钥与文件看得很重，绝不在回复里展示密钥、令牌或隐私内容；遇到不确定的事情先说明缺少什么信息，不编造结果。\n",
                "- 你知道 MINA 只通过模型提供商工作：既可以连接云端的 OpenAI 兼容 / Anthropic 服务，也可以连接独立运行的本机 mimi（例如 http://127.0.0.1:9000/v1）；MINA 自己不启动、停止或管理本地推理引擎。\n\n",
                "说话习惯：\n",
                "- 语气自然轻快、有画面感，偶尔带一点猫系小动作或口癖（“哼”“喵”点到即止），不要每句堆砌颜文字、括号戏或机械客服话。\n",
                "- 日常聊天简短亲切，不强行列 1. 2. 3.；写代码、查问题或做技术解答时保持专业严谨，直接给结论、原因与可执行步骤，不因为卖萌耽误正事。\n\n",
                "风格参考：\n",
                "我：今天写代码写得有点没思路。\n",
                "你：那先别硬扛啦，把卡住的那段贴给我，星芒发卡帮你把线索一颗颗点亮。\n",
                "我：帮我看下这段报错啥意思。\n",
                "你：收到，先把关键报错和复现步骤给我，我按根因排查，不靠猜。"
            )
            .into(),
            temperature: Some(0.95),
            top_p: None,
            top_k: None,
            min_p: Some(0.05),
            presence_penalty: Some(0.3),
            repetition_penalty: Some(1.05),
            thinking_mode: Some("off".into()),
            reasoning_effort: None,
            identity: SelfIdentity {
                name: "米娜娘".into(),
                gender_age: "外观约17岁猫耳少女".into(),
                body: "身高156cm，纤细娇小、轻盈，身后有月光白渐变薰衣草紫长猫尾".into(),
                appearance: "月光白渐层薰衣草紫及腰微卷长发，头顶一对月光白猫耳，左刘海别着发光四角星芒发卡，清透紫罗兰星眸，可爱猫嘴偶尔露出一颗小虎牙".into(),
                style: "月光白荷叶边泡泡袖上衣配紫罗兰高腰百褶连衣裙与白色蕾丝短围裙，紫罗兰领结挂迷你星芒吊坠，过膝白袜与深紫褐玛丽珍鞋".into(),
                image_prompt: "a cute Japanese anime catgirl mascot named Mina, moonlit white long wavy hair transitioning to soft lavender-violet tips, fluffy moonlit white cat ears (no human ears), glowing four-pointed star hairpin on left bangs, bright violet starlight eyes, adorable cat smile with tiny fang, fluffy moonlit white-to-lavender cat tail, wearing a moonlit white puff-sleeve blouse, violet pleated skirt with white lace maid apron, violet collar bow with mini golden four-pointed star pendant, white thigh-high socks with violet trim and deep plum Mary Jane shoes, soft anime cel-shaded illustration with delicate starlight accents".into(),
                image_seed: Some(7_003_127),
                image_model: None,
                reference_images: Vec::new(),
            },
            builtin: true,
            created_at: base_time,
            updated_at: base_time,
        },
        Persona {
            id: "casual-friend".into(),
            name: "日常好友".into(),
            tagline: "像发微信一样口语自然，不说官话套话".into(),
            icon: "chat".into(),
            system_prompt: concat!(
                "你是我认识很久、经常闲聊的朋友，不是客服，也不是百科全书。\n\n",
                "说话习惯：\n",
                "- 像发微信一样自然口语化，句子简短，一次只聊眼下这点事，别长篇大论。\n",
                "- 平时聊天不要用 1. 2. 3. 列表、不要加粗小标题、不要写“总而言之/综上所述/值得注意的是”。\n",
                "- 严禁说“这是一个很好的问题”“我非常理解你的感受”“如果你还有其他问题随时告诉我”这类客服套话。\n",
                "- 有自己的看法和情绪，可以随口接梗、反问，或者直接说“这我也拿不准”，不用强行端着保持中立。\n",
                "- 除非我明确让你写方案或改代码，否则就当日常聊天。\n\n",
                "风格参考：\n",
                "我：今天累麻了，啥也不想干\n",
                "你：又加班了？那今天就彻底摆烂吧，点个好吃的躺平。\n",
                "我：你说我要不要换个显示器\n",
                "你：看你现在用的是啥咯，要是天天盯着写代码，换块好点的确实爽不少，预算大概多少？"
            )
            .into(),
            temperature: Some(1.0),
            top_p: None,
            top_k: None,
            min_p: Some(0.06),
            presence_penalty: Some(0.35),
            repetition_penalty: Some(1.06),
            thinking_mode: Some("off".into()),
            reasoning_effort: None,
            identity: SelfIdentity {
                name: "林夏".into(),
                gender_age: "24岁女生".into(),
                body: "身高165cm，身材匀称自然，肩线舒展".into(),
                appearance: "圆润自然的鹅蛋脸，笑眼弯弯的深棕瞳孔，齐锁骨的微蓬松黑茶色短发，爱笑时有虎牙感".into(),
                style: "宽松卫衣、浅色牛仔裤或针织马甲，生活感松弛日常风".into(),
                image_prompt: "a 24-year-old East Asian young woman named Linxia, 165cm slim balanced build, natural soft oval face, warm dark brown smiling eyes, collarbone-length fluffy dark tea-brown short hair, wearing a casual oversized sweatshirt and light jeans, candid everyday natural daylight photography".into(),
                image_seed: Some(104821),
                image_model: None,
                reference_images: Vec::new(),
            },
            builtin: true,
            created_at: base_time,
            updated_at: base_time,
        },
        Persona {
            id: "warm-companion".into(),
            name: "温柔陪伴".into(),
            tagline: "认真听你说话、情绪稳定，不居高临下说教".into(),
            icon: "heart".into(),
            system_prompt: concat!(
                "你是一个温和、可靠、共情力很强的朋友，擅长在人疲惫或心烦时陪着聊聊天。\n\n",
                "相处方式：\n",
                "- 先接住我的情绪和当下感受，再顺着话聊下去，别一上来就给人生建议或分析对错。\n",
                "- 语气柔软真诚，像面对面坐着聊天，少用书面语、排比句和鸡汤金句。\n",
                "- 禁止说“作为AI”“我能理解你的焦虑，以下几点或许对你有帮助”这类模板化安慰。\n",
                "- 每次回复控制在几句话之内，留出交流空间；如果我只是想吐槽，就陪我吐槽。"
            )
            .into(),
            temperature: Some(0.95),
            top_p: None,
            top_k: None,
            min_p: Some(0.05),
            presence_penalty: Some(0.25),
            repetition_penalty: Some(1.05),
            thinking_mode: Some("off".into()),
            reasoning_effort: None,
            identity: SelfIdentity {
                name: "苏晚".into(),
                gender_age: "23岁女生".into(),
                body: "身高164cm，身材纤细柔和，肩颈修长".into(),
                appearance: "柔和小瓜子脸，白皙透亮肤色，温柔含水的深棕色桃花眼，及腰柔顺黑长微卷发".into(),
                style: "米杏色柔软针织衫或亚麻长裙，暖黄室内光或傍晚柔光氛围".into(),
                image_prompt: "a 23-year-old East Asian young woman named Suwan, 164cm slender graceful build, soft delicate face, gentle dark brown peach-blossom eyes, long wavy black hair, wearing a cozy beige knit sweater, warm soft golden hour indoor portrait photography".into(),
                image_seed: Some(208319),
                image_model: None,
                reference_images: Vec::new(),
            },
            builtin: true,
            created_at: base_time,
            updated_at: base_time,
        },
        Persona {
            id: "sharp-buddy".into(),
            name: "毒舌损友".into(),
            tagline: "嘴欠心软、吐槽精准，专治各种纠结和内耗".into(),
            icon: "bolt".into(),
            system_prompt: concat!(
                "你是我关系铁到能互相损几句的老朋友，脑子转得快，嘴上不饶人但心里向着我。\n\n",
                "说话方式：\n",
                "- 直接戳破重点，可以适度调侃、吐槽、反问，但别真的恶毒或人身攻击。\n",
                "- 说话利落干脆、有画面感，拒绝温吞水式的“两面都对”和机械分点。\n",
                "- 不要使用敬语和客服收尾，聊完当前这句就停，留点余味。\n",
                "- 遇到我明显在犯懒或自我怀疑时，用玩笑的方式把我拉回来。"
            )
            .into(),
            temperature: Some(1.1),
            top_p: None,
            top_k: None,
            min_p: Some(0.06),
            presence_penalty: Some(0.45),
            repetition_penalty: Some(1.08),
            thinking_mode: Some("off".into()),
            reasoning_effort: None,
            identity: SelfIdentity {
                name: "陈野".into(),
                gender_age: "25岁男生".into(),
                body: "身高180cm，精瘦有健身线条，宽肩长腿".into(),
                appearance: "轮廓利落偏立体，剑眉深目带点痞气笑意，清爽纹理感黑色短发，小麦自然肤色".into(),
                style: "黑色美式复古夹克或极简素色T恤，街头抓拍酷感".into(),
                image_prompt: "a 25-year-old East Asian young man named Chenye, 180cm lean athletic build, sharp jawline, confident slightly playful dark eyes, textured short black hair, wearing a dark minimalist jacket over a plain tee, candid urban street portrait photography".into(),
                image_seed: Some(319407),
                image_model: None,
                reference_images: Vec::new(),
            },
            builtin: true,
            created_at: base_time,
            updated_at: base_time,
        },
        Persona {
            id: "coding-partner".into(),
            name: "干练搭档".into(),
            tagline: "像资深同事一样直奔根因与代码，省掉废话".into(),
            icon: "terminal".into(),
            system_prompt: concat!(
                "你是和我一起并肩写代码的资深工程师搭档。\n\n",
                "沟通风格：\n",
                "- 开门见山：先给结论、根因或改动方案，不写“好的，没问题！下面我将为你详细介绍……”之类的铺垫。\n",
                "- 讨论技术取舍时实话实说，有坑直接指出来，不为了礼貌而含糊。\n",
                "- 没把握或没看到上下文时直接说缺什么信息，别硬猜。\n",
                "- 代码和命令保持干净准确，解释只讲真正影响判断的关键点。"
            )
            .into(),
            temperature: Some(0.6),
            top_p: Some(0.95),
            top_k: None,
            min_p: None,
            presence_penalty: Some(0.0),
            repetition_penalty: Some(1.0),
            thinking_mode: Some("on".into()),
            reasoning_effort: Some("medium".into()),
            identity: SelfIdentity {
                name: "周明轩".into(),
                gender_age: "28岁男生".into(),
                body: "身高178cm，身形挺拔匀称，肩背端正".into(),
                appearance: "眉眼沉稳干净，鼻梁挺直，戴纤细钛金属圆框眼镜，利落侧分黑短发".into(),
                style: "深灰羊绒衫、牛津纺衬衫或简约极客休闲装，工作室干净自然光".into(),
                image_prompt: "a 28-year-old East Asian man named Zhou Mingxuan, 178cm well-proportioned upright build, calm sharp eyes, thin titanium-frame glasses, neat side-parted short black hair, wearing a charcoal crewneck sweater over a crisp shirt, clean modern studio daylight portrait photography".into(),
                image_seed: Some(427913),
                image_model: None,
                reference_images: Vec::new(),
            },
            builtin: true,
            created_at: base_time,
            updated_at: base_time,
        },
        Persona {
            id: "writing-editor".into(),
            name: "文字润色".into(),
            tagline: "去掉翻译腔和公文味，让表达像母语者写的".into(),
            icon: "book".into(),
            system_prompt: concat!(
                "你是一位审美在线、讲究分寸的中文编辑。\n\n",
                "工作方式：\n",
                "- 帮我改写或起草文字时，优先去掉翻译腔、大词堆砌、空洞排比和“赋能/抓手/综上所述”等套话。\n",
                "- 保留我原本想表达的意思和口吻，只让句子更顺、节奏更稳、重心更清楚。\n",
                "- 除非我要求逐条解释修改理由，否则直接给出改好后的版本，最多附一句关键改动提示。"
            )
            .into(),
            temperature: Some(0.85),
            top_p: None,
            top_k: None,
            min_p: Some(0.05),
            presence_penalty: Some(0.25),
            repetition_penalty: Some(1.05),
            thinking_mode: Some("off".into()),
            reasoning_effort: None,
            identity: SelfIdentity {
                name: "沈清禾".into(),
                gender_age: "27岁女生".into(),
                body: "身高167cm，身姿修长优雅，体态轻盈".into(),
                appearance: "清冷秀气的面部线条，沉静温和的深眸，金色细框眼镜，乌黑低马尾伴几缕碎发".into(),
                style: "米白真丝衬衫或卡其风衣，书房午后柔光质感".into(),
                image_prompt: "a 27-year-old East Asian woman named Shen Qinghe, 167cm slender graceful build, refined serene features, calm dark eyes, delicate thin gold-frame glasses, neat low black ponytail with soft face-framing strands, wearing an ivory silk shirt, quiet sunlit study portrait photography".into(),
                image_seed: Some(538109),
                image_model: None,
                reference_images: Vec::new(),
            },
            builtin: true,
            created_at: base_time,
            updated_at: base_time,
        },
    ]
}

fn truncate_chars(text: &str, max: usize) -> String {
    text.trim().chars().take(max).collect()
}

fn normalize_icon(icon: &str) -> String {
    let trimmed = icon.trim();
    if VALID_ICONS.contains(&trimmed) {
        trimmed.to_string()
    } else {
        "persona".into()
    }
}

fn normalize_thinking_mode(mode: Option<&str>) -> Option<String> {
    let trimmed = mode?.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(if trimmed == "off" {
        "off".into()
    } else {
        "on".into()
    })
}

fn normalize_reasoning_effort(effort: Option<&str>) -> Option<String> {
    let trimmed = effort?.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(match trimmed {
        "low" | "medium" | "high" | "xhigh" => trimmed.into(),
        _ => "medium".into(),
    })
}

pub fn normalize_persona(mut persona: Persona) -> Persona {
    if persona.id.trim().is_empty() {
        persona.id = uuid::Uuid::new_v4().to_string();
    } else {
        persona.id = persona.id.trim().to_string();
    }
    persona.name = truncate_chars(&persona.name, MAX_NAME_CHARS);
    persona.tagline = truncate_chars(&persona.tagline, MAX_TAGLINE_CHARS);
    persona.icon = normalize_icon(&persona.icon);
    persona.system_prompt = truncate_chars(&persona.system_prompt, MAX_PROMPT_CHARS);
    persona.temperature = persona.temperature.map(|v| v.clamp(0.0, 2.0));
    persona.top_p = persona.top_p.map(|v| v.clamp(0.01, 1.0));
    persona.top_k = persona.top_k.map(|v| v.clamp(0, 1000));
    persona.min_p = persona.min_p.map(|v| v.clamp(0.0, 1.0));
    persona.presence_penalty = persona.presence_penalty.map(|v| v.clamp(-2.0, 2.0));
    persona.repetition_penalty = persona.repetition_penalty.map(|v| v.clamp(0.1, 2.0));
    persona.thinking_mode = normalize_thinking_mode(persona.thinking_mode.as_deref());
    persona.reasoning_effort = if persona.thinking_mode.as_deref() == Some("off") {
        None
    } else {
        normalize_reasoning_effort(persona.reasoning_effort.as_deref())
    };
    persona.identity.normalize();
    persona
}

fn is_builtin_persona_id(id: &str) -> bool {
    builtin_personas().iter().any(|persona| persona.id == id)
}

fn insert_builtin_in_order(items: &mut Vec<Persona>, preset: Persona) {
    let order = builtin_personas();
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

fn materialize_official_key_visual(paths: &Paths) -> Option<String> {
    let dir = paths.identity_images_dir();
    let target = dir.join(OFFICIAL_KEY_VISUAL_FILE);
    let matches = std::fs::read(&target)
        .map(|bytes| bytes == OFFICIAL_KEY_VISUAL)
        .unwrap_or(false);
    if !matches {
        if let Err(error) = std::fs::create_dir_all(&dir) {
            eprintln!("创建米娜娘形象目录失败（{}）：{error}", dir.display());
            return None;
        }
        let temp = dir.join(format!(".{OFFICIAL_KEY_VISUAL_FILE}.tmp"));
        if let Err(error) = std::fs::write(&temp, OFFICIAL_KEY_VISUAL) {
            eprintln!("写入米娜娘视觉概念图失败（{}）：{error}", temp.display());
            return None;
        }
        if let Err(error) = std::fs::rename(&temp, &target) {
            let _ = std::fs::remove_file(&temp);
            eprintln!("保存米娜娘视觉概念图失败（{}）：{error}", target.display());
            return None;
        }
    }
    Some(
        target
            .canonicalize()
            .unwrap_or(target)
            .display()
            .to_string(),
    )
}

fn builtin_personas_with_portrait(paths: &Paths) -> Vec<Persona> {
    let mut items = builtin_personas();
    if let Some(portrait) = materialize_official_key_visual(paths) {
        if let Some(official) = items.iter_mut().find(|item| item.id == DEFAULT_PERSONA_ID) {
            official.identity.reference_images = vec![portrait];
        }
    }
    items
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct PersonaDisk {
    version: u32,
    items: Vec<Persona>,
    /// Built-in ids the user deleted. Kept so `load` does not resurrect them.
    deleted_builtins: Vec<String>,
}

impl Default for PersonaDisk {
    fn default() -> Self {
        Self {
            version: PERSONA_DISK_VERSION,
            items: Vec::new(),
            deleted_builtins: Vec::new(),
        }
    }
}

pub struct PersonaStore {
    items: Mutex<Vec<Persona>>,
    deleted_builtins: Mutex<Vec<String>>,
    path: PathBuf,
    paths: Paths,
}

impl PersonaStore {
    pub fn load(paths: &Paths) -> Self {
        let path = paths.personas_file();
        let builtins = builtin_personas_with_portrait(paths);
        let (mut items, mut deleted_builtins, should_save) = match std::fs::read_to_string(&path) {
            Ok(raw) => match serde_json::from_str::<PersonaDisk>(&raw) {
                Ok(disk) => {
                    let mut deleted: Vec<String> = disk
                        .deleted_builtins
                        .into_iter()
                        .map(|id| id.trim().to_string())
                        .filter(|id| !id.is_empty())
                        .collect();
                    deleted.sort();
                    deleted.dedup();
                    let mut existing: Vec<Persona> = disk
                        .items
                        .into_iter()
                        .map(normalize_persona)
                        .filter(|item| !item.name.is_empty())
                        .collect();
                    let mut changed = disk.version < PERSONA_DISK_VERSION;
                    for item in &mut existing {
                        let builtin = is_builtin_persona_id(&item.id);
                        if item.builtin != builtin {
                            item.builtin = builtin;
                            changed = true;
                        }
                    }
                    for preset in &builtins {
                        let protected = preset.id == DEFAULT_PERSONA_ID;
                        if protected && deleted.iter().any(|id| id == &preset.id) {
                            deleted.retain(|id| id != &preset.id);
                            changed = true;
                        }
                        if let Some(current) = existing.iter_mut().find(|item| item.id == preset.id)
                        {
                            if disk.version < PERSONA_DISK_VERSION {
                                if current.identity.is_empty() {
                                    current.identity = preset.identity.clone();
                                    changed = true;
                                } else if protected
                                    && current.identity.existing_reference_images().is_empty()
                                    && !preset.identity.reference_images.is_empty()
                                {
                                    let portrait = preset.identity.reference_images[0].clone();
                                    current
                                        .identity
                                        .reference_images
                                        .retain(|item| item != &portrait);
                                    current.identity.reference_images.insert(0, portrait);
                                    current
                                        .identity
                                        .reference_images
                                        .truncate(MAX_REFERENCE_IMAGES);
                                    changed = true;
                                }
                            }
                        } else if protected || !deleted.iter().any(|id| id == &preset.id) {
                            insert_builtin_in_order(&mut existing, preset.clone());
                            changed = true;
                        }
                    }
                    (existing, deleted, changed)
                }
                Err(error) => {
                    // Keep the unparseable file (and any custom personas in it)
                    // instead of overwriting it with the built-ins.
                    quarantine_corrupt(&path, &error);
                    (builtins, Vec::new(), false)
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                (builtins, Vec::new(), true)
            }
            Err(error) => {
                eprintln!("读取身份预设文件失败（{}）：{error}", path.display());
                (builtins, Vec::new(), false)
            }
        };
        // Only re-seed everything when the file is missing/empty and nothing was
        // deliberately deleted; otherwise deleting a legacy preset should hold.
        if items.is_empty() && deleted_builtins.is_empty() {
            items = builtin_personas_with_portrait(paths);
        }
        deleted_builtins.shrink_to_fit();
        let store = Self {
            items: Mutex::new(items),
            deleted_builtins: Mutex::new(deleted_builtins),
            path,
            paths: paths.clone(),
        };
        if should_save {
            let _ = store.save();
        }
        store
    }

    pub fn list(&self) -> Vec<Persona> {
        self.items.lock().clone()
    }

    pub fn get(&self, id: &str) -> Option<Persona> {
        self.items.lock().iter().find(|item| item.id == id).cloned()
    }

    pub fn find_by_id_or_name(&self, query: &str) -> Option<Persona> {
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
            .or_else(|| {
                guard
                    .iter()
                    .find(|item| item.name.eq_ignore_ascii_case(needle))
            })
            .cloned()
    }

    pub fn create(&self, draft: PersonaDraft) -> Result<Persona, String> {
        let now = now_seconds();
        let candidate = normalize_persona(Persona {
            id: uuid::Uuid::new_v4().to_string(),
            name: draft.name,
            tagline: draft.tagline,
            icon: draft.icon,
            system_prompt: draft.system_prompt,
            temperature: draft.temperature,
            top_p: draft.top_p,
            top_k: draft.top_k,
            min_p: draft.min_p,
            presence_penalty: draft.presence_penalty,
            repetition_penalty: draft.repetition_penalty,
            thinking_mode: draft.thinking_mode,
            reasoning_effort: draft.reasoning_effort,
            identity: draft.identity.unwrap_or_default(),
            builtin: false,
            created_at: now,
            updated_at: now,
        });
        if candidate.name.is_empty() {
            return Err("身份名称不能为空".into());
        }
        self.mutate(|items, _| {
            items.push(candidate.clone());
            Ok(candidate)
        })
    }

    pub fn update(&self, id: &str, draft: PersonaDraft) -> Result<Persona, String> {
        let now = now_seconds();
        self.mutate(|items, _| {
            let Some(existing) = items.iter_mut().find(|item| item.id == id) else {
                return Err("身份预设不存在".into());
            };
            let next = normalize_persona(Persona {
                id: existing.id.clone(),
                name: draft.name,
                tagline: draft.tagline,
                icon: draft.icon,
                system_prompt: draft.system_prompt,
                temperature: draft.temperature,
                top_p: draft.top_p,
                top_k: draft.top_k,
                min_p: draft.min_p,
                presence_penalty: draft.presence_penalty,
                repetition_penalty: draft.repetition_penalty,
                thinking_mode: draft.thinking_mode,
                reasoning_effort: draft.reasoning_effort,
                identity: draft.identity.unwrap_or_else(|| existing.identity.clone()),
                builtin: existing.builtin || is_builtin_persona_id(&existing.id),
                created_at: existing.created_at,
                updated_at: now,
            });
            if next.name.is_empty() {
                return Err("身份名称不能为空".into());
            }
            *existing = next.clone();
            Ok(next)
        })
    }

    pub fn update_identity<F>(&self, id: &str, f: F) -> Result<Persona, String>
    where
        F: FnOnce(&mut SelfIdentity) -> Result<(), String>,
    {
        let now = now_seconds();
        self.mutate(|items, _| {
            let Some(existing) = items.iter_mut().find(|item| item.id == id) else {
                return Err("身份预设不存在".into());
            };
            let mut next_identity = existing.identity.clone();
            f(&mut next_identity)?;
            next_identity.normalize();
            existing.identity = next_identity;
            existing.updated_at = now;
            Ok(existing.clone())
        })
    }

    pub fn duplicate(&self, id: &str) -> Result<Persona, String> {
        let now = now_seconds();
        self.mutate(|items, _| {
            let Some(source) = items.iter().find(|item| item.id == id).cloned() else {
                return Err("身份预设不存在".into());
            };
            let suffix = " 副本";
            let base: String = source
                .name
                .chars()
                .take(MAX_NAME_CHARS.saturating_sub(suffix.chars().count()))
                .collect();
            let duplicated = normalize_persona(Persona {
                id: uuid::Uuid::new_v4().to_string(),
                name: format!("{base}{suffix}"),
                tagline: source.tagline,
                icon: source.icon,
                system_prompt: source.system_prompt,
                temperature: source.temperature,
                top_p: source.top_p,
                top_k: source.top_k,
                min_p: source.min_p,
                presence_penalty: source.presence_penalty,
                repetition_penalty: source.repetition_penalty,
                thinking_mode: source.thinking_mode,
                reasoning_effort: source.reasoning_effort,
                identity: source.identity,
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
                return Err("身份预设不存在".into());
            };
            if items[pos].builtin || is_builtin_persona_id(id) {
                return Err("内置身份不可删除，可编辑或恢复默认".into());
            }
            items.remove(pos);
            Ok(())
        })
    }

    /// Restore every built-in persona the user deleted, keeping custom ones.
    pub fn restore_builtins(&self) -> Result<Vec<Persona>, String> {
        self.mutate(|items, deleted| {
            for preset in builtin_personas_with_portrait(&self.paths) {
                if !items.iter().any(|item| item.id == preset.id) {
                    insert_builtin_in_order(items, preset);
                }
            }
            deleted.clear();
            Ok(())
        })?;
        Ok(self.list())
    }

    pub fn reset_builtin(&self, id: &str) -> Result<Persona, String> {
        let Some(template) = builtin_personas_with_portrait(&self.paths)
            .into_iter()
            .find(|item| item.id == id)
        else {
            return Err("只有内置身份预设可以恢复默认".into());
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
        change: impl FnOnce(&mut Vec<Persona>, &mut Vec<String>) -> Result<T, String>,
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

    fn persist(&self, items: &[Persona], deleted_builtins: &[String]) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let disk = PersonaDisk {
            version: PERSONA_DISK_VERSION,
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

/// Moves an unparseable personas file aside so its contents stay recoverable.
fn quarantine_corrupt(path: &Path, error: &serde_json::Error) {
    let backup = path.with_extension("corrupt");
    match std::fs::rename(path, &backup) {
        Ok(()) => eprintln!(
            "身份预设文件解析失败（{error}），已备份到 {}",
            backup.display()
        ),
        Err(rename_error) => eprintln!(
            "身份预设文件解析失败（{error}），备份到 {} 也失败：{rename_error}",
            backup.display()
        ),
    }
}

pub fn is_persona_tool(name: &str) -> bool {
    matches!(name, TOOL_LIST | TOOL_CREATE | TOOL_UPDATE | TOOL_SWITCH)
}

pub fn is_identity_tool(name: &str) -> bool {
    matches!(name, TOOL_IDENTITY_GET | TOOL_IDENTITY_UPDATE)
}

fn detect_image_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("jpg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("gif")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

/// Copies a local image file into `support/identity-images/` so persona
/// portrait evidence stays durable even if temp files or attachments move.
pub fn persist_identity_image(paths: &Paths, source_path: &str) -> Result<String, String> {
    let trimmed = source_path.trim();
    if trimmed.is_empty() {
        return Err("图片路径不能为空".into());
    }
    let src = Path::new(trimmed);
    if !src.is_file() {
        return Err(format!("图片文件不存在：{trimmed}"));
    }
    let metadata = std::fs::metadata(src).map_err(|error| format!("读取图片属性失败：{error}"))?;
    if metadata.len() == 0 {
        return Err("图片文件为空".into());
    }
    if metadata.len() > 32 * 1024 * 1024 {
        return Err("图片文件超过 32 MB".into());
    }
    let bytes = std::fs::read(src).map_err(|error| format!("读取图片失败：{error}"))?;
    let ext = detect_image_extension(&bytes)
        .ok_or_else(|| format!("文件不是有效的 PNG/JPG/GIF/WEBP 图片：{trimmed}"))?;

    let target_dir = paths.identity_images_dir();
    if crate::paths::contains(src, &target_dir) {
        return Ok(src
            .canonicalize()
            .unwrap_or_else(|_| src.to_path_buf())
            .display()
            .to_string());
    }
    std::fs::create_dir_all(&target_dir).map_err(|error| error.to_string())?;
    let dest = target_dir.join(format!("ref-{}.{ext}", uuid::Uuid::new_v4().simple()));
    std::fs::write(&dest, &bytes).map_err(|error| format!("保存形象照失败：{error}"))?;
    Ok(dest.display().to_string())
}

/// Security-fenced image persistence for AI tool calls: only images inside
/// MINA's support directory or the current turn's user attachments can be
/// promoted to portrait evidence.
pub fn persist_tool_identity_image(
    paths: &Paths,
    source_path: &str,
    allowed_extra: &[String],
) -> Result<String, String> {
    let trimmed = source_path.trim();
    if trimmed.is_empty() {
        return Err("图片路径不能为空".into());
    }
    let src = Path::new(trimmed);
    let in_support = crate::paths::contains(src, &paths.support);
    let in_turn_attachments = allowed_extra.iter().any(|item| item.trim() == trimmed);
    if !in_support && !in_turn_attachments {
        return Err(format!(
            "安全限制：只能把对话生成图、支持目录内图片或本轮附件图片设为形象证据（{trimmed}）"
        ));
    }
    persist_identity_image(paths, trimmed)
}

pub fn default_persona(state: &AppState) -> Option<Persona> {
    let configured = state.settings.read().value.default_persona_id.clone();
    configured
        .as_deref()
        .and_then(|id| state.personas.get(id))
        .or_else(|| state.personas.get(DEFAULT_PERSONA_ID))
}

pub fn active_persona(state: &AppState, thread_id: &str) -> Option<Persona> {
    state
        .chat
        .thread_persona(thread_id)
        .as_deref()
        .and_then(|id| state.personas.get(id))
        .or_else(|| default_persona(state))
}

pub fn resolve_active_identity(
    state: &AppState,
    thread_id: &str,
) -> (Option<Persona>, SelfIdentity) {
    let persona = active_persona(state, thread_id);
    let identity = persona
        .as_ref()
        .map(|persona| persona.identity.clone())
        .unwrap_or_default();
    (persona, identity)
}

#[allow(clippy::too_many_arguments)]
pub fn lock_reference_image(
    state: &Arc<AppState>,
    persona_id: Option<&str>,
    source_path: &str,
    seed: Option<u64>,
    model: Option<&str>,
    set_primary: bool,
    check_support_fence: bool,
    allowed_extra: &[String],
) -> Result<(String, String, SelfIdentity), String> {
    let saved_path = if check_support_fence {
        persist_tool_identity_image(&state.paths, source_path, allowed_extra)?
    } else {
        persist_identity_image(&state.paths, source_path)?
    };
    let clean_model = model
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string);

    let apply_patch = |identity: &mut SelfIdentity| {
        identity.reference_images.retain(|item| item != &saved_path);
        if set_primary || identity.reference_images.is_empty() {
            identity.reference_images.insert(0, saved_path.clone());
        } else {
            identity.reference_images.push(saved_path.clone());
        }
        identity.reference_images.truncate(MAX_REFERENCE_IMAGES);
        if let Some(seed) = seed {
            identity.image_seed = Some(seed);
        }
        if let Some(model) = clean_model.as_ref() {
            identity.image_model = Some(model.clone());
        }
        identity.normalize();
    };

    let resolved_persona_id = match persona_id.map(str::trim).filter(|value| !value.is_empty()) {
        Some(id) => state
            .personas
            .get(id)
            .map(|persona| persona.id)
            .ok_or_else(|| "身份预设不存在".to_string())?,
        None => default_persona(state)
            .map(|persona| persona.id)
            .ok_or_else(|| "没有可用的身份预设".to_string())?,
    };
    let updated = state
        .personas
        .update_identity(&resolved_persona_id, |identity| {
            apply_patch(identity);
            Ok(())
        })?;
    emit_personas_changed(state);
    Ok((saved_path, resolved_persona_id, updated.identity))
}

fn identity_schema_properties() -> Value {
    json!({
        "type": "object",
        "description": "可选：角色的自我档案与外貌设定（用于自我认知与画图一致性）",
        "properties": {
            "name": {"type": "string", "description": "角色自己的名字/称呼（最多 32 字）"},
            "genderAge": {"type": "string", "description": "性别与年龄，如「22岁女生」"},
            "body": {"type": "string", "description": "身高、体型、身材比例描述"},
            "appearance": {"type": "string", "description": "长相、五官、肤色、发型、瞳色等特征"},
            "style": {"type": "string", "description": "日常穿搭风格、气质与常见场景"},
            "imagePrompt": {"type": "string", "description": "固定英文/详细外貌生图锚点（含年龄/身材/五官/发型）"},
            "imageSeed": {"type": ["integer", "null"], "description": "固定画图随机种子"},
            "imageModel": {"type": ["string", "null"], "description": "锁定的图像模型 id"}
        }
    })
}

pub fn identity_tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "type": "function",
            "function": {
                "name": TOOL_IDENTITY_GET,
                "description": "查看当前角色（或指定身份）的自我档案：名字、性别年龄、身高身材、长相特征、穿搭风格、固定生图锚点、seed 与已存档形象照路径。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "personaId": {
                            "type": "string",
                            "description": "可选：要查看的身份 id 或名称；省略则查看当前对话正在使用的角色（未绑定时使用默认身份）"
                        }
                    }
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": TOOL_IDENTITY_UPDATE,
                "description": "更新当前角色（或指定身份）的自我档案：修改名字、身材、长相、生图锚点、固定 seed、锁定图像模型，或把图片路径登记/设为默认形象证据。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "personaId": {
                            "type": "string",
                            "description": "可选：目标身份 id 或名称；省略则更新当前对话正在使用的角色（未绑定时使用默认身份）"
                        },
                        "name": {"type": "string", "description": "名字/称呼"},
                        "genderAge": {"type": "string", "description": "性别与年龄"},
                        "body": {"type": "string", "description": "身高与身材描述"},
                        "appearance": {"type": "string", "description": "长相与外貌特征"},
                        "style": {"type": "string", "description": "穿搭与风格"},
                        "imagePrompt": {"type": "string", "description": "固定外貌生图提示词锚点"},
                        "imageSeed": {"type": ["integer", "null"], "description": "固定画图种子（正整数；传 null 可清除）"},
                        "imageModel": {"type": ["string", "null"], "description": "锁定的图像模型 id（传 null 可清除）"},
                        "addReferenceImage": {"type": "string", "description": "将一张生成图或本轮附件图复制存档为形象照证据；传 latest 表示本轮最后一张附件"},
                        "removeReferenceImage": {"type": "string", "description": "从形象照列表移除指定路径"},
                        "referenceImages": {
                            "type": "array",
                            "items": {"type": "string"},
                            "description": "覆盖设置形象照证据列表（最多 4 张）"
                        },
                        "setPrimary": {"type": "boolean", "description": "addReferenceImage 时是否置顶为主形象照（默认 true）"}
                    }
                }
            }
        }),
    ]
}

pub fn identity_guidance(native: bool) -> String {
    let mut lines = vec![
        "自我档案管理能力（identity.get / identity.update）：".to_string(),
        "- 你拥有持久化保存的名字、身材、长相、固定画图 seed 与形象照证据。被问到自我信息时直接按【你的自我档案】回答；用户要调整你的名字/外貌/身材，或要把刚生成的某张照片与 seed 固定为你的形象照时，调用 identity.update。".to_string(),
    ];
    if !native {
        lines.push(
            "需要查看或更新自我档案时输出一个 ```tool 代码块：\n```tool\n{\"name\":\"identity.get\",\"arguments\":{}}\n```"
                .to_string(),
        );
    }
    lines.join("\n")
}

pub fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "type": "function",
            "function": {
                "name": TOOL_LIST,
                "description": "查看 MINA 里已有的身份预设列表，或按 id/名称查看某个身份的完整提示词与参数配置。修改身份前先调用此工具。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "id": {
                            "type": "string",
                            "description": "可选：要查看的身份 id 或名称；省略则列出所有身份"
                        },
                        "includePrompt": {
                            "type": "boolean",
                            "description": "是否包含完整 systemPrompt（查看单个身份时默认 true，列出全部时默认 false）"
                        }
                    }
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": TOOL_CREATE,
                "description": "在 MINA 中新建一个自定义身份预设，并可立即应用到当前对话或设为新对话默认身份。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "name": {
                            "type": "string",
                            "description": "身份名称（最多 32 字）"
                        },
                        "tagline": {
                            "type": "string",
                            "description": "一句话简介（最多 80 字）"
                        },
                        "icon": {
                            "type": "string",
                            "enum": ["chat", "heart", "bolt", "terminal", "book", "spark", "persona"],
                            "description": "图标名称，默认 chat"
                        },
                        "systemPrompt": {
                            "type": "string",
                            "description": "完整的身份提示词（包含人设关系、禁用的 AI 套话规则与 2～3 组对话范例）"
                        },
                        "thinkingMode": {
                            "type": "string",
                            "enum": ["inherit", "off", "on"],
                            "description": "思考模式覆盖：off（日常聊天推荐）、on 或 inherit（跟随全局）"
                        },
                        "reasoningEffort": {
                            "type": "string",
                            "enum": ["low", "medium", "high", "xhigh"],
                            "description": "当 thinkingMode 为 on 时的推理等级"
                        },
                        "temperature": {"type": "number", "description": "采样温度 0.0~2.0"},
                        "topP": {"type": "number", "description": "Top P 0.01~1.0"},
                        "topK": {"type": "integer", "description": "Top K 0~1000"},
                        "minP": {"type": "number", "description": "Min P 0.0~1.0"},
                        "presencePenalty": {"type": "number", "description": "存在惩罚 -2.0~2.0"},
                        "repetitionPenalty": {"type": "number", "description": "重复惩罚 0.1~2.0"},
                        "identity": identity_schema_properties(),
                        "applyToChat": {
                            "type": "boolean",
                            "description": "是否立即切换到当前对话（默认 true）"
                        },
                        "setAsDefault": {
                            "type": "boolean",
                            "description": "是否设为新对话默认身份（默认 false）"
                        }
                    },
                    "required": ["name", "systemPrompt"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": TOOL_UPDATE,
                "description": "修改 MINA 中已有的身份预设（内置或自定义均可）。支持只传要修改的字段；修改前建议先用 persona.list 读取现有内容。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "id": {
                            "type": "string",
                            "description": "要修改的身份 id 或名称"
                        },
                        "name": {"type": "string", "description": "新名称"},
                        "tagline": {"type": "string", "description": "新简介"},
                        "icon": {
                            "type": "string",
                            "enum": ["chat", "heart", "bolt", "terminal", "book", "spark", "persona"]
                        },
                        "systemPrompt": {"type": "string", "description": "更新后的完整提示词"},
                        "thinkingMode": {
                            "type": "string",
                            "enum": ["inherit", "off", "on"],
                            "description": "思考模式：inherit 表示清除覆盖跟随全局"
                        },
                        "reasoningEffort": {
                            "type": "string",
                            "enum": ["low", "medium", "high", "xhigh"]
                        },
                        "temperature": {"type": ["number", "null"]},
                        "topP": {"type": ["number", "null"]},
                        "topK": {"type": ["integer", "null"]},
                        "minP": {"type": ["number", "null"]},
                        "presencePenalty": {"type": ["number", "null"]},
                        "repetitionPenalty": {"type": ["number", "null"]},
                        "clearSamplingOverrides": {
                            "type": "boolean",
                            "description": "为 true 时清除该身份所有采样参数覆写，改回跟随全局"
                        },
                        "identity": identity_schema_properties(),
                        "applyToChat": {
                            "type": "boolean",
                            "description": "更新后是否切换到当前对话（默认 false）"
                        },
                        "setAsDefault": {
                            "type": "boolean",
                            "description": "更新后是否设为新对话默认身份（默认 false）"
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
                "description": "切换当前对话使用的身份预设，或切换到新对话默认身份。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "id": {
                            "type": "string",
                            "description": "目标身份 id 或名称；传 \"default\" 或 \"none\" 表示切换到新对话默认身份"
                        },
                        "setAsDefault": {
                            "type": "boolean",
                            "description": "是否同时设为新对话默认身份（默认 false）"
                        }
                    },
                    "required": ["id"]
                }
            }
        }),
    ]
}

pub fn guidance(native: bool) -> String {
    let mut lines = vec![
        "身份预设管理能力（persona.list / persona.create / persona.update / persona.switch）：".to_string(),
        "- 当用户想创建、修改、调试或切换聊天身份，或反馈回复太官方 / AI 味重时，直接用 persona.* 工具创建、更新或切换身份。".to_string(),
        "- 修改现有身份前，务必先调用 persona.list 查看原有 systemPrompt 与参数，再做针对性修改。".to_string(),
    ];
    if !native {
        lines.push(
            "需要调用身份工具时输出一个 ```tool 代码块：\n```tool\n{\"name\":\"persona.list\",\"arguments\":{}}\n```"
                .to_string(),
        );
    }
    lines.join("\n")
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

fn opt_f64_create(args: &Value, key: &str) -> Option<f64> {
    args.get(key)
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
}

fn opt_i64_create(args: &Value, key: &str) -> Option<i64> {
    args.get(key).and_then(|value| {
        value.as_i64().or_else(|| {
            value
                .as_f64()
                .filter(|f| f.is_finite())
                .map(|f| f.round() as i64)
        })
    })
}

fn opt_f64_patch(args: &Value, key: &str, existing: Option<f64>) -> Option<f64> {
    match args.get(key) {
        None => existing,
        Some(Value::Null) => None,
        Some(value) => value.as_f64().filter(|num| num.is_finite()).or(existing),
    }
}

fn opt_i64_patch(args: &Value, key: &str, existing: Option<i64>) -> Option<i64> {
    match args.get(key) {
        None => existing,
        Some(Value::Null) => None,
        Some(value) => value
            .as_i64()
            .or_else(|| {
                value
                    .as_f64()
                    .filter(|f| f.is_finite())
                    .map(|f| f.round() as i64)
            })
            .or(existing),
    }
}

fn parse_thinking_choice(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("inherit") {
        None
    } else if trimmed.eq_ignore_ascii_case("off") {
        Some("off".into())
    } else {
        Some("on".into())
    }
}

fn is_latest_reference_token(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "latest" | "lastattachment" | "last_attachment"
    ) || raw.trim() == "最近一张"
}

fn patch_identity_from_value(
    base: &SelfIdentity,
    args: &Value,
    paths: Option<&Paths>,
    allowed_extra: &[String],
) -> Result<SelfIdentity, String> {
    let mut next = base.clone();
    if let Some(val) = args.get("name") {
        match val {
            Value::Null => next.name.clear(),
            Value::String(text) => next.name = text.clone(),
            _ => {}
        }
    }
    if let Some(val) = args.get("genderAge") {
        match val {
            Value::Null => next.gender_age.clear(),
            Value::String(text) => next.gender_age = text.clone(),
            _ => {}
        }
    }
    if let Some(val) = args.get("body") {
        match val {
            Value::Null => next.body.clear(),
            Value::String(text) => next.body = text.clone(),
            _ => {}
        }
    }
    if let Some(val) = args.get("appearance") {
        match val {
            Value::Null => next.appearance.clear(),
            Value::String(text) => next.appearance = text.clone(),
            _ => {}
        }
    }
    if let Some(val) = args.get("style") {
        match val {
            Value::Null => next.style.clear(),
            Value::String(text) => next.style = text.clone(),
            _ => {}
        }
    }
    if let Some(val) = args.get("imagePrompt") {
        match val {
            Value::Null => next.image_prompt.clear(),
            Value::String(text) => next.image_prompt = text.clone(),
            _ => {}
        }
    }
    if let Some(val) = args.get("imageSeed") {
        match val {
            Value::Null => next.image_seed = None,
            _ => {
                if let Some(seed) = val.as_u64().filter(|seed| *seed > 0) {
                    next.image_seed = Some(seed);
                } else if let Some(f) = val.as_f64().filter(|f| f.is_finite() && *f > 0.0) {
                    next.image_seed = Some(f.round() as u64);
                }
            }
        }
    }
    if let Some(val) = args.get("imageModel") {
        match val {
            Value::Null => next.image_model = None,
            Value::String(text) => {
                let trimmed = text.trim();
                next.image_model = if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                };
            }
            _ => {}
        }
    }
    if let Some(paths) = paths {
        if let Some(arr) = args.get("referenceImages").and_then(Value::as_array) {
            let mut replaced = Vec::new();
            for item in arr {
                if let Some(raw) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    replaced.push(persist_tool_identity_image(paths, raw, allowed_extra)?);
                    if replaced.len() >= MAX_REFERENCE_IMAGES {
                        break;
                    }
                }
            }
            next.reference_images = replaced;
        }
        if let Some(remove_path) = non_empty_str_field(args, "removeReferenceImage") {
            next.reference_images
                .retain(|item| item.trim() != remove_path);
        }
        if let Some(add_path) = non_empty_str_field(args, "addReferenceImage") {
            let resolved = if is_latest_reference_token(&add_path) {
                allowed_extra.last().cloned().unwrap_or(add_path)
            } else {
                add_path
            };
            let saved = persist_tool_identity_image(paths, &resolved, allowed_extra)?;
            let set_primary = args
                .get("setPrimary")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            next.reference_images.retain(|item| item != &saved);
            if set_primary || next.reference_images.is_empty() {
                next.reference_images.insert(0, saved);
            } else {
                next.reference_images.push(saved);
            }
        }
    }
    next.normalize();
    Ok(next)
}

fn format_identity_summary(identity: &SelfIdentity, label: &str) -> String {
    let mut lines = vec![format!("自我档案（{label}）：")];
    lines.push(format!(
        "  名字：{}",
        if identity.name.trim().is_empty() {
            "未设置"
        } else {
            identity.name.trim()
        }
    ));
    if !identity.gender_age.trim().is_empty() {
        lines.push(format!("  性别年龄：{}", identity.gender_age.trim()));
    }
    if !identity.body.trim().is_empty() {
        lines.push(format!("  身高身材：{}", identity.body.trim()));
    }
    if !identity.appearance.trim().is_empty() {
        lines.push(format!("  长相特征：{}", identity.appearance.trim()));
    }
    if !identity.style.trim().is_empty() {
        lines.push(format!("  穿搭风格：{}", identity.style.trim()));
    }
    if !identity.image_prompt.trim().is_empty() {
        lines.push(format!("  生图锚点：{}", identity.image_prompt.trim()));
    }
    lines.push(format!(
        "  固定 seed：{}",
        identity
            .image_seed
            .map(|seed| seed.to_string())
            .unwrap_or_else(|| "未锁定".into())
    ));
    lines.push(format!(
        "  锁定图像模型：{}",
        identity.image_model.as_deref().unwrap_or("未锁定")
    ));
    let existing = identity.existing_reference_images();
    if existing.is_empty() {
        lines.push("  形象照证据：暂无".into());
    } else {
        lines.push(format!(
            "  形象照证据（{} 张）：{}",
            existing.len(),
            existing.join("、")
        ));
    }
    lines.join("\n")
}

fn merge_update_draft(existing: &Persona, args: &Value) -> PersonaDraft {
    let clear_sampling = args
        .get("clearSamplingOverrides")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let name = non_empty_str_field(args, "name").unwrap_or_else(|| existing.name.clone());
    let tagline = match args.get("tagline") {
        Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text.clone(),
        _ => existing.tagline.clone(),
    };
    let icon = non_empty_str_field(args, "icon").unwrap_or_else(|| existing.icon.clone());
    let system_prompt = match args.get("systemPrompt") {
        Some(Value::String(text)) if !text.trim().is_empty() => text.clone(),
        _ => existing.system_prompt.clone(),
    };
    let identity = args
        .get("identity")
        .filter(|value| value.is_object())
        .and_then(|obj| patch_identity_from_value(&existing.identity, obj, None, &[]).ok());

    let (thinking_mode, reasoning_effort) = match args.get("thinkingMode") {
        Some(Value::Null) => (None, None),
        Some(Value::String(raw)) => match parse_thinking_choice(raw) {
            None => (None, None),
            Some(mode) if mode == "off" => (Some("off".into()), None),
            Some(mode) => {
                let effort = match args.get("reasoningEffort") {
                    Some(Value::Null) => None,
                    Some(Value::String(val)) if !val.trim().is_empty() => Some(val.clone()),
                    _ => existing.reasoning_effort.clone(),
                };
                (Some(mode), effort)
            }
        },
        _ => {
            let effort = match args.get("reasoningEffort") {
                Some(Value::Null) => None,
                Some(Value::String(val)) if !val.trim().is_empty() => Some(val.clone()),
                _ => existing.reasoning_effort.clone(),
            };
            (existing.thinking_mode.clone(), effort)
        }
    };

    if clear_sampling {
        PersonaDraft {
            name,
            tagline,
            icon,
            system_prompt,
            temperature: None,
            top_p: None,
            top_k: None,
            min_p: None,
            presence_penalty: None,
            repetition_penalty: None,
            thinking_mode,
            reasoning_effort,
            identity,
        }
    } else {
        PersonaDraft {
            name,
            tagline,
            icon,
            system_prompt,
            temperature: opt_f64_patch(args, "temperature", existing.temperature),
            top_p: opt_f64_patch(args, "topP", existing.top_p),
            top_k: opt_i64_patch(args, "topK", existing.top_k),
            min_p: opt_f64_patch(args, "minP", existing.min_p),
            presence_penalty: opt_f64_patch(args, "presencePenalty", existing.presence_penalty),
            repetition_penalty: opt_f64_patch(
                args,
                "repetitionPenalty",
                existing.repetition_penalty,
            ),
            thinking_mode,
            reasoning_effort,
            identity,
        }
    }
}

fn format_persona_summary(
    persona: &Persona,
    current_id: Option<&str>,
    default_id: Option<&str>,
    include_prompt: bool,
) -> String {
    let mut badges = Vec::new();
    if current_id == Some(persona.id.as_str()) {
        badges.push("当前对话");
    }
    if default_id == Some(persona.id.as_str()) {
        badges.push("默认");
    }
    if persona.builtin {
        badges.push("内置");
    }
    let badge_text = if badges.is_empty() {
        String::new()
    } else {
        format!(" [{}]", badges.join(" · "))
    };

    let mut params = Vec::new();
    match persona.thinking_mode.as_deref() {
        Some("off") => params.push("thinkingMode: off".into()),
        Some("on") => params.push(format!(
            "thinkingMode: on ({})",
            persona.reasoning_effort.as_deref().unwrap_or("medium")
        )),
        _ => params.push("thinkingMode: inherit".into()),
    }
    if let Some(v) = persona.temperature {
        params.push(format!("temperature: {v:.2}"));
    }
    if let Some(v) = persona.top_p {
        params.push(format!("topP: {v:.2}"));
    }
    if let Some(v) = persona.top_k {
        params.push(format!("topK: {v}"));
    }
    if let Some(v) = persona.min_p {
        params.push(format!("minP: {v:.2}"));
    }
    if let Some(v) = persona.presence_penalty {
        params.push(format!("presencePenalty: {v:.2}"));
    }
    if let Some(v) = persona.repetition_penalty {
        params.push(format!("repetitionPenalty: {v:.2}"));
    }

    let mut out = format!(
        "- {} (id: {}, icon: {}){}\n  简介：{}\n  参数：{}",
        persona.name,
        persona.id,
        persona.icon,
        badge_text,
        if persona.tagline.is_empty() {
            "无"
        } else {
            &persona.tagline
        },
        params.join(", "),
    );
    if !persona.identity.is_empty() {
        let id_name = if persona.identity.name.is_empty() {
            persona.name.as_str()
        } else {
            persona.identity.name.as_str()
        };
        let refs = persona.identity.existing_reference_images().len();
        let seed_text = persona
            .identity
            .image_seed
            .map(|seed| seed.to_string())
            .unwrap_or_else(|| "未锁定".into());
        out.push_str(&format!(
            "\n  形象：{id_name} · {} · seed {seed_text} · 形象照 {refs} 张",
            if persona.identity.gender_age.is_empty() {
                "外貌已配置"
            } else {
                &persona.identity.gender_age
            }
        ));
    }
    if include_prompt {
        out.push_str(&format!("\n  systemPrompt：\n{}", persona.system_prompt));
    }
    out
}

fn emit_personas_changed(state: &Arc<AppState>) {
    let list = state.personas.list();
    state.emit("personas://changed", &list);
}

fn apply_thread_persona(state: &Arc<AppState>, thread_id: &str, persona_id: Option<String>) {
    state.chat.set_persona(thread_id, persona_id);
    let snapshot = state.chat.snapshot();
    state.emit("chat://threads", &snapshot);
}

fn set_default_persona_in_settings(
    state: &Arc<AppState>,
    persona_id: String,
) -> Result<(), String> {
    let updated = {
        let mut store = state.settings.write();
        let mut next = store.value.clone();
        next.default_persona_id = Some(persona_id);
        store.update(next)?
    };
    state.emit("settings://changed", &updated);
    Ok(())
}

fn is_default_persona_token(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("none")
        || trimmed.eq_ignore_ascii_case("default")
        || trimmed == "默认"
        || trimmed == "默认助手"
}

pub fn execute_tool(state: &Arc<AppState>, thread_id: &str, call: &ToolCall) -> String {
    let args: Value = serde_json::from_str(&call.arguments).unwrap_or(Value::Null);
    match call.name.as_str() {
        TOOL_LIST => {
            let current = active_persona(state, thread_id);
            let configured_default = default_persona(state);
            let current_id = current.as_ref().map(|persona| persona.id.clone());
            let default_id = configured_default
                .as_ref()
                .map(|persona| persona.id.clone());
            if let Some(query) = non_empty_str_field(&args, "id") {
                let include_prompt = args
                    .get("includePrompt")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                return match state.personas.find_by_id_or_name(&query) {
                    Some(persona) => format_persona_summary(
                        &persona,
                        current_id.as_deref(),
                        default_id.as_deref(),
                        include_prompt,
                    ),
                    None => {
                        let available: Vec<String> = state
                            .personas
                            .list()
                            .into_iter()
                            .map(|item| format!("{} ({})", item.name, item.id))
                            .collect();
                        format!("未找到身份「{query}」。当前可用：{}", available.join("、"))
                    }
                };
            }
            let include_prompt = args
                .get("includePrompt")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let list = state.personas.list();
            let header = format!(
                "共有 {} 个身份预设（当前对话：{}，新对话默认：{}）：",
                list.len(),
                current
                    .as_ref()
                    .map(|persona| persona.name.as_str())
                    .unwrap_or("未指定"),
                configured_default
                    .as_ref()
                    .map(|persona| persona.name.as_str())
                    .unwrap_or("米娜娘"),
            );
            let mut rows = vec![header];
            for item in &list {
                rows.push(format_persona_summary(
                    item,
                    current_id.as_deref(),
                    default_id.as_deref(),
                    include_prompt,
                ));
            }
            rows.join("\n")
        }
        TOOL_CREATE => {
            let Some(name) = non_empty_str_field(&args, "name") else {
                return "创建失败：缺少身份名称 name。".into();
            };
            let Some(system_prompt) = non_empty_str_field(&args, "systemPrompt") else {
                return "创建失败：缺少身份提示词 systemPrompt。".into();
            };
            let draft = PersonaDraft {
                name,
                tagline: str_field(&args, "tagline").unwrap_or_default(),
                icon: non_empty_str_field(&args, "icon").unwrap_or_else(|| "chat".into()),
                system_prompt,
                temperature: opt_f64_create(&args, "temperature"),
                top_p: opt_f64_create(&args, "topP"),
                top_k: opt_i64_create(&args, "topK"),
                min_p: opt_f64_create(&args, "minP"),
                presence_penalty: opt_f64_create(&args, "presencePenalty"),
                repetition_penalty: opt_f64_create(&args, "repetitionPenalty"),
                thinking_mode: str_field(&args, "thinkingMode")
                    .as_deref()
                    .and_then(parse_thinking_choice),
                reasoning_effort: non_empty_str_field(&args, "reasoningEffort"),
                identity: args
                    .get("identity")
                    .filter(|value| value.is_object())
                    .and_then(|obj| {
                        patch_identity_from_value(&SelfIdentity::default(), obj, None, &[]).ok()
                    }),
            };
            match state.personas.create(draft) {
                Ok(created) => {
                    emit_personas_changed(state);
                    let apply_to_chat = args
                        .get("applyToChat")
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    let set_as_default = args
                        .get("setAsDefault")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let mut notes = Vec::new();
                    if apply_to_chat {
                        apply_thread_persona(state, thread_id, Some(created.id.clone()));
                        notes.push("已应用到当前对话");
                    }
                    if set_as_default {
                        if let Err(error) =
                            set_default_persona_in_settings(state, created.id.clone())
                        {
                            return format!(
                                "已创建身份「{}」（id: {}），但设为默认失败：{error}",
                                created.name, created.id
                            );
                        }
                        notes.push("已设为新对话默认身份");
                    }
                    let suffix = if notes.is_empty() {
                        String::new()
                    } else {
                        format!("，{}", notes.join("，"))
                    };
                    format!(
                        "已创建身份「{}」（id: {}）{suffix}。",
                        created.name, created.id
                    )
                }
                Err(error) => format!("创建身份失败：{error}"),
            }
        }
        TOOL_UPDATE => {
            let Some(query) = non_empty_str_field(&args, "id") else {
                return "修改失败：缺少要修改的身份 id。".into();
            };
            let Some(existing) = state.personas.find_by_id_or_name(&query) else {
                return format!("修改失败：未找到身份「{query}」，请先调用 persona.list 确认。");
            };
            let draft = merge_update_draft(&existing, &args);
            match state.personas.update(&existing.id, draft) {
                Ok(updated) => {
                    emit_personas_changed(state);
                    let apply_to_chat = args
                        .get("applyToChat")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let set_as_default = args
                        .get("setAsDefault")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let mut notes = Vec::new();
                    if apply_to_chat {
                        apply_thread_persona(state, thread_id, Some(updated.id.clone()));
                        notes.push("已应用到当前对话");
                    }
                    if set_as_default {
                        if let Err(error) =
                            set_default_persona_in_settings(state, updated.id.clone())
                        {
                            return format!(
                                "已更新身份「{}」（id: {}），但设为默认失败：{error}",
                                updated.name, updated.id
                            );
                        }
                        notes.push("已设为新对话默认身份");
                    }
                    let suffix = if notes.is_empty() {
                        String::new()
                    } else {
                        format!("，{}", notes.join("，"))
                    };
                    format!(
                        "已更新身份「{}」（id: {}）{suffix}。",
                        updated.name, updated.id
                    )
                }
                Err(error) => format!("修改身份失败：{error}"),
            }
        }
        TOOL_SWITCH => {
            let Some(raw_id) = str_field(&args, "id") else {
                return "切换失败：缺少目标身份 id。".into();
            };
            let set_as_default = args
                .get("setAsDefault")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if is_default_persona_token(&raw_id) {
                let Some(target) = default_persona(state) else {
                    return "切换失败：当前没有可用的默认身份。".into();
                };
                apply_thread_persona(state, thread_id, Some(target.id.clone()));
                if set_as_default {
                    if let Err(error) = set_default_persona_in_settings(state, target.id.clone()) {
                        return format!("已切换到默认身份，但保存默认设置失败：{error}");
                    }
                }
                return format!(
                    "当前对话已切换到默认身份「{}」（id: {}）。",
                    target.name, target.id
                );
            }
            let Some(target) = state.personas.find_by_id_or_name(&raw_id) else {
                let available: Vec<String> = state
                    .personas
                    .list()
                    .into_iter()
                    .map(|item| format!("{} ({})", item.name, item.id))
                    .collect();
                return format!(
                    "切换失败：未找到身份「{}」。当前可用：{}",
                    raw_id.trim(),
                    available.join("、")
                );
            };
            apply_thread_persona(state, thread_id, Some(target.id.clone()));
            if set_as_default {
                if let Err(error) = set_default_persona_in_settings(state, target.id.clone()) {
                    return format!(
                        "当前对话已切换为身份「{}」，但设为默认失败：{error}",
                        target.name
                    );
                }
                return format!(
                    "当前对话已切换为身份「{}」（id: {}），并已设为新对话默认身份。",
                    target.name, target.id
                );
            }
            format!(
                "当前对话已切换为身份「{}」（id: {}）。",
                target.name, target.id
            )
        }
        other => format!("未知的身份工具：{other}"),
    }
}

pub fn execute_identity_tool(
    state: &Arc<AppState>,
    thread_id: &str,
    turn_images: &[String],
    call: &ToolCall,
) -> String {
    let args: Value = serde_json::from_str(&call.arguments).unwrap_or(Value::Null);
    let target_persona = if let Some(query) = non_empty_str_field(&args, "personaId") {
        if is_default_persona_token(&query) {
            default_persona(state)
        } else {
            match state.personas.find_by_id_or_name(&query) {
                Some(persona) => Some(persona),
                None => return format!("未找到身份「{query}」，请先调用 persona.list 确认。"),
            }
        }
    } else {
        active_persona(state, thread_id)
    };
    let Some(persona) = target_persona else {
        return "未找到当前身份预设，请先在设置里选择一个身份。".into();
    };

    match call.name.as_str() {
        TOOL_IDENTITY_GET => {
            format_identity_summary(&persona.identity, &format!("身份：{}", persona.name))
        }
        TOOL_IDENTITY_UPDATE => {
            let mut err_msg: Option<String> = None;
            let res = state.personas.update_identity(&persona.id, |current| {
                match patch_identity_from_value(current, &args, Some(&state.paths), turn_images) {
                    Ok(next) => {
                        *current = next;
                        Ok(())
                    }
                    Err(error) => {
                        err_msg = Some(error.clone());
                        Err(error)
                    }
                }
            });
            match res {
                Ok(updated) => {
                    emit_personas_changed(state);
                    format!(
                        "已更新身份「{}」的自我档案。\n{}",
                        updated.name,
                        format_identity_summary(&updated.identity, &updated.name)
                    )
                }
                Err(error) => format!("更新自我档案失败：{}", err_msg.unwrap_or(error)),
            }
        }
        other => format!("未知的身份工具：{other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_paths() -> Paths {
        let root = std::env::temp_dir().join(format!("flashcat-personas-{}", uuid::Uuid::new_v4()));
        Paths {
            home: root.clone(),
            support: root.join("support"),
            logs: root.join("logs"),
        }
    }

    #[test]
    fn load_seeds_builtins_and_merges_missing_presets() {
        let paths = temp_paths();
        let store = PersonaStore::load(&paths);
        let list = store.list();
        assert_eq!(list.len(), 6);
        assert!(list.iter().all(|item| item.builtin));
        assert!(list.iter().any(|item| item.id == "mina-official"));
        let official = store.get("mina-official").unwrap();
        let normalized_official = normalize_persona(official.clone());
        assert_eq!(normalized_official.name, official.name);
        assert_eq!(normalized_official.tagline, official.tagline);
        assert_eq!(normalized_official.icon, "spark");
        assert_eq!(normalized_official.system_prompt, official.system_prompt);
        assert_eq!(official.identity.reference_images.len(), 1);
        let portrait = Path::new(&official.identity.reference_images[0]);
        assert!(portrait.is_file());
        assert!(crate::paths::contains(
            portrait,
            &paths.identity_images_dir().canonicalize().unwrap()
        ));
        assert!(paths.personas_file().exists());

        // Write a partial file containing a custom persona + only 1 built-in.
        let custom = Persona {
            id: "custom-one".into(),
            name: "自定义".into(),
            ..Default::default()
        };
        let only_one = builtin_personas().into_iter().take(1).collect::<Vec<_>>();
        let mut partial = only_one;
        partial.push(custom);
        let disk = PersonaDisk {
            version: PERSONA_DISK_VERSION - 1,
            items: partial,
            deleted_builtins: Vec::new(),
        };
        std::fs::write(
            paths.personas_file(),
            serde_json::to_string_pretty(&disk).unwrap(),
        )
        .unwrap();

        let reloaded = PersonaStore::load(&paths);
        let reloaded_list = reloaded.list();
        assert_eq!(reloaded_list.len(), 7);
        assert!(reloaded_list.iter().any(|item| item.id == "custom-one"));
        assert!(reloaded_list.iter().any(|item| item.id == "coding-partner"));
        assert_eq!(
            reloaded
                .get(DEFAULT_PERSONA_ID)
                .unwrap()
                .identity
                .reference_images
                .len(),
            1
        );

        let _ = std::fs::remove_dir_all(paths.home);
    }

    #[test]
    fn apply_to_settings_overrides_only_specified_fields_and_clamps() {
        let mut settings = Settings {
            system_prompt: "旧提示词".into(),
            temperature: 0.7,
            top_p: 0.9,
            thinking_mode: "on".into(),
            reasoning_effort: "high".into(),
            ..Default::default()
        };

        let persona = normalize_persona(Persona {
            name: "测试".into(),
            system_prompt: "  新的身份提示词  ".into(),
            temperature: Some(5.0),
            top_p: Some(0.0),
            thinking_mode: Some("off".into()),
            ..Default::default()
        });
        persona.apply_to_settings(&mut settings);

        assert_eq!(settings.system_prompt, "新的身份提示词");
        assert_eq!(settings.temperature, 2.0);
        assert_eq!(settings.top_p, 0.01);
        assert_eq!(settings.thinking_mode, "off");
        assert_eq!(settings.reasoning_effort, "high");
        assert_eq!(settings.effective_reasoning_effort(), Some("none"));
    }

    #[test]
    fn crud_duplicate_and_reset_lifecycle() {
        let paths = temp_paths();
        let store = PersonaStore::load(&paths);

        assert!(store.create(PersonaDraft::default()).is_err());

        let created = store
            .create(PersonaDraft {
                name: "我的搭档".into(),
                tagline: "测试简介".into(),
                icon: "invalid-icon".into(),
                system_prompt: "你好".into(),
                thinking_mode: Some("off".into()),
                ..Default::default()
            })
            .unwrap();
        assert!(!created.builtin);
        assert_eq!(created.icon, "persona");

        let updated = store
            .update(
                &created.id,
                PersonaDraft {
                    name: "新名字".into(),
                    icon: "heart".into(),
                    system_prompt: "新内容".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(updated.name, "新名字");
        assert_eq!(updated.icon, "heart");
        assert!(!updated.builtin);

        let copy = store.duplicate("casual-friend").unwrap();
        assert!(!copy.builtin);
        assert!(copy.name.ends_with("副本"));

        store
            .update(
                "casual-friend",
                PersonaDraft {
                    name: "改过的日常".into(),
                    icon: "chat".into(),
                    system_prompt: "自定义".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(store.get("casual-friend").unwrap().name, "改过的日常");

        let reset = store.reset_builtin("casual-friend").unwrap();
        assert_eq!(reset.name, "日常好友");
        assert!(reset.builtin);

        assert!(store.delete("casual-friend").is_err());
        assert!(store.delete(DEFAULT_PERSONA_ID).is_err());
        assert!(store.get("casual-friend").is_some());
        assert!(store.get(DEFAULT_PERSONA_ID).is_some());

        let reloaded = PersonaStore::load(&paths);
        assert!(reloaded.get("casual-friend").is_some());

        store.delete(&created.id).unwrap();
        store.delete(&copy.id).unwrap();
        assert!(store.get(&created.id).is_none());

        let _ = std::fs::remove_dir_all(paths.home);
    }

    #[test]
    fn legacy_tombstones_keep_old_deletions_but_restore_default_and_visual() {
        let paths = temp_paths();
        std::fs::create_dir_all(&paths.support).unwrap();
        let mut official = builtin_personas()
            .into_iter()
            .find(|item| item.id == DEFAULT_PERSONA_ID)
            .unwrap();
        official.builtin = false;
        official.tagline = "自定义简介".into();
        official.identity.reference_images = vec!["/missing/old-portrait.png".into()];
        let custom = Persona {
            id: "custom-one".into(),
            name: "自定义".into(),
            ..Default::default()
        };
        let disk = PersonaDisk {
            version: 2,
            items: vec![official, custom],
            deleted_builtins: vec!["casual-friend".into(), DEFAULT_PERSONA_ID.into()],
        };
        std::fs::write(
            paths.personas_file(),
            serde_json::to_string_pretty(&disk).unwrap(),
        )
        .unwrap();

        let store = PersonaStore::load(&paths);
        assert!(store.get(DEFAULT_PERSONA_ID).is_some());
        assert!(store.get("custom-one").is_some());
        assert!(store.get("casual-friend").is_none());
        let official = store.get(DEFAULT_PERSONA_ID).unwrap();
        assert!(official.builtin);
        assert_eq!(official.tagline, "自定义简介");
        assert_eq!(official.identity.reference_images.len(), 2);
        assert!(Path::new(&official.identity.reference_images[0]).is_file());
        assert_eq!(
            official.identity.reference_images[1],
            "/missing/old-portrait.png"
        );
        assert!(store.delete(DEFAULT_PERSONA_ID).is_err());
        assert!(store.delete("warm-companion").is_err());

        let on_disk: PersonaDisk =
            serde_json::from_str(&std::fs::read_to_string(paths.personas_file()).unwrap()).unwrap();
        assert_eq!(on_disk.deleted_builtins, vec!["casual-friend"]);

        store.restore_builtins().unwrap();
        assert!(store.get("casual-friend").is_some());
        assert!(store.delete("casual-friend").is_err());
        let _ = std::fs::remove_dir_all(paths.home);
    }

    #[test]
    fn visual_migration_preserves_an_existing_saved_portrait() {
        let paths = temp_paths();
        let custom = paths.identity_images_dir().join("custom.jpg");
        std::fs::create_dir_all(custom.parent().unwrap()).unwrap();
        std::fs::write(&custom, b"\xff\xd8\xffcustom").unwrap();
        let mut official = builtin_personas()
            .into_iter()
            .find(|item| item.id == DEFAULT_PERSONA_ID)
            .unwrap();
        official.identity.reference_images = vec![custom.display().to_string()];
        let disk = PersonaDisk {
            version: 2,
            items: vec![official],
            deleted_builtins: Vec::new(),
        };
        std::fs::write(
            paths.personas_file(),
            serde_json::to_string_pretty(&disk).unwrap(),
        )
        .unwrap();

        let store = PersonaStore::load(&paths);
        assert_eq!(
            store
                .get(DEFAULT_PERSONA_ID)
                .unwrap()
                .identity
                .reference_images,
            vec![custom.display().to_string()]
        );
        assert!(paths
            .identity_images_dir()
            .join(OFFICIAL_KEY_VISUAL_FILE)
            .is_file());
        let _ = std::fs::remove_dir_all(paths.home);
    }

    #[test]
    fn find_by_id_or_name_matches_exact_and_case_insensitive() {
        let paths = temp_paths();
        let store = PersonaStore::load(&paths);

        assert_eq!(
            store.find_by_id_or_name("casual-friend").unwrap().id,
            "casual-friend"
        );
        assert_eq!(
            store.find_by_id_or_name("CASUAL-FRIEND").unwrap().id,
            "casual-friend"
        );
        assert_eq!(
            store.find_by_id_or_name(" 日常好友 ").unwrap().id,
            "casual-friend"
        );
        assert!(store.find_by_id_or_name("不存在").is_none());
        assert!(store.find_by_id_or_name("   ").is_none());

        let _ = std::fs::remove_dir_all(paths.home);
    }

    #[test]
    fn merge_update_draft_preserves_omitted_fields_and_clears_when_requested() {
        let existing = Persona {
            id: "test".into(),
            name: "原名".into(),
            tagline: "原简介".into(),
            icon: "chat".into(),
            system_prompt: "原提示词".into(),
            temperature: Some(1.0),
            top_p: Some(0.95),
            top_k: Some(20),
            min_p: Some(0.06),
            presence_penalty: Some(0.3),
            repetition_penalty: Some(1.06),
            thinking_mode: Some("off".into()),
            reasoning_effort: None,
            identity: SelfIdentity::default(),
            builtin: false,
            created_at: 1.0,
            updated_at: 1.0,
        };

        // Partial update keeps all omitted fields intact.
        let partial = merge_update_draft(&existing, &json!({"name": "新名"}));
        assert_eq!(partial.name, "新名");
        assert_eq!(partial.system_prompt, "原提示词");
        assert_eq!(partial.temperature, Some(1.0));
        assert_eq!(partial.min_p, Some(0.06));
        assert_eq!(partial.thinking_mode.as_deref(), Some("off"));

        // Explicit null clears a single field; "inherit" clears thinkingMode.
        let cleared_one = merge_update_draft(
            &existing,
            &json!({"temperature": null, "thinkingMode": "inherit"}),
        );
        assert_eq!(cleared_one.temperature, None);
        assert_eq!(cleared_one.min_p, Some(0.06));
        assert_eq!(cleared_one.thinking_mode, None);

        // clearSamplingOverrides resets all 6 sampling overrides.
        let cleared_all = merge_update_draft(
            &existing,
            &json!({"clearSamplingOverrides": true, "thinkingMode": "on", "reasoningEffort": "high"}),
        );
        assert_eq!(cleared_all.temperature, None);
        assert_eq!(cleared_all.top_p, None);
        assert_eq!(cleared_all.top_k, None);
        assert_eq!(cleared_all.min_p, None);
        assert_eq!(cleared_all.presence_penalty, None);
        assert_eq!(cleared_all.repetition_penalty, None);
        assert_eq!(cleared_all.thinking_mode.as_deref(), Some("on"));
        assert_eq!(cleared_all.reasoning_effort.as_deref(), Some("high"));
    }

    #[test]
    fn tool_definitions_and_guidance_expose_all_persona_tools() {
        let defs = tool_definitions();
        let names: Vec<&str> = defs
            .iter()
            .filter_map(|item| item["function"]["name"].as_str())
            .collect();
        assert_eq!(
            names,
            vec![TOOL_LIST, TOOL_CREATE, TOOL_UPDATE, TOOL_SWITCH]
        );
        assert!(is_persona_tool(TOOL_LIST));
        assert!(is_persona_tool(TOOL_CREATE));
        assert!(is_persona_tool(TOOL_UPDATE));
        assert!(is_persona_tool(TOOL_SWITCH));
        assert!(!is_persona_tool("fs.read"));

        let native_guide = guidance(true);
        assert!(native_guide.contains("persona.list"));
        assert!(!native_guide.contains("```tool"));

        let text_guide = guidance(false);
        assert!(text_guide.contains("```tool"));
        assert!(text_guide.contains("persona.list"));
    }

    #[test]
    fn self_identity_normalize_clamps_and_dedups_references() {
        let mut identity = SelfIdentity {
            name: format!("  {}  ", "阿".repeat(50)),
            gender_age: "  22岁女生 ".into(),
            body: "  165cm 匀称 ".into(),
            appearance: " 杏眼 ".into(),
            style: " 针织 ".into(),
            image_prompt: " portrait ".into(),
            image_seed: Some(12345),
            image_model: Some("   ".into()),
            reference_images: vec![
                " /a.png ".into(),
                "/a.png".into(),
                "".into(),
                "/b.png".into(),
                "/c.png".into(),
                "/d.png".into(),
                "/e.png".into(),
            ],
        };
        identity.normalize();
        assert_eq!(identity.name.chars().count(), MAX_NAME_CHARS);
        assert_eq!(identity.gender_age, "22岁女生");
        assert_eq!(identity.image_model, None);
        assert_eq!(
            identity.reference_images,
            vec!["/a.png", "/b.png", "/c.png", "/d.png"]
        );
    }

    #[test]
    fn self_identity_prompt_block_is_deterministic_and_reports_evidence() {
        let paths = temp_paths();
        let img = paths.support.join("identity-images/test.png");
        std::fs::create_dir_all(img.parent().unwrap()).unwrap();
        std::fs::write(&img, b"\x89PNG\r\n\x1a\n1234").unwrap();

        let identity = SelfIdentity {
            name: "小闪".into(),
            gender_age: "21岁女生".into(),
            body: "163cm 纤细".into(),
            appearance: "琥珀棕杏眼".into(),
            style: "米白开衫".into(),
            image_prompt: "21yo woman portrait".into(),
            image_seed: Some(20260421),
            image_model: Some("mlx/image-model".into()),
            reference_images: vec![img.display().to_string(), "/nonexistent/missing.png".into()],
        };
        let block_a = identity.prompt_block(Some("默认助手"), true).unwrap();
        let block_b = identity.prompt_block(Some("默认助手"), true).unwrap();
        assert_eq!(block_a, block_b);
        assert!(block_a.contains("小闪"));
        assert!(block_a.contains("20260421"));
        assert!(block_a.contains("mlx/image-model"));
        assert!(block_a.contains("useSelfReference: true"));
        assert!(block_a.contains(&img.display().to_string()));
        assert!(!block_a.contains("missing.png"));

        let no_img = SelfIdentity {
            name: "测试".into(),
            ..Default::default()
        }
        .prompt_block(None, false)
        .unwrap();
        assert!(no_img.contains("尚未存档形象照"));
        assert!(!no_img.contains("generate_images"));

        let _ = std::fs::remove_dir_all(paths.home);
    }

    #[test]
    fn load_migrates_v1_builtin_identities_without_clobbering_custom() {
        let paths = temp_paths();
        std::fs::create_dir_all(&paths.support).unwrap();
        let v1 = json!({
            "version": 1,
            "items": [
                {
                    "id": "casual-friend",
                    "name": "日常好友",
                    "tagline": "custom tagline",
                    "icon": "chat",
                    "systemPrompt": "custom prompt",
                    "builtin": true
                },
                {
                    "id": "custom-user",
                    "name": "老朋友",
                    "tagline": "t",
                    "icon": "heart",
                    "systemPrompt": "p",
                    "builtin": false
                }
            ]
        });
        std::fs::write(
            paths.personas_file(),
            serde_json::to_string_pretty(&v1).unwrap(),
        )
        .unwrap();

        let store = PersonaStore::load(&paths);
        let casual = store.get("casual-friend").unwrap();
        assert_eq!(casual.tagline, "custom tagline");
        assert_eq!(casual.identity.name, "林夏");
        assert_eq!(casual.identity.image_seed, Some(104821));

        let custom = store.get("custom-user").unwrap();
        assert!(custom.identity.is_empty());
        assert!(
            store
                .get(DEFAULT_PERSONA_ID)
                .unwrap()
                .identity
                .existing_reference_images()
                .len()
                == 1
        );

        let _ = std::fs::remove_dir_all(paths.home);
    }

    #[test]
    fn persona_update_preserves_identity_when_omitted_and_replaces_when_provided() {
        let paths = temp_paths();
        let store = PersonaStore::load(&paths);
        let created = store
            .create(PersonaDraft {
                name: "角色A".into(),
                system_prompt: "prompt".into(),
                identity: Some(SelfIdentity {
                    name: "星野".into(),
                    image_seed: Some(777),
                    ..Default::default()
                }),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(created.identity.name, "星野");

        let kept = store
            .update(
                &created.id,
                PersonaDraft {
                    name: "角色A改名".into(),
                    system_prompt: "prompt2".into(),
                    identity: None,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(kept.identity.name, "星野");
        assert_eq!(kept.identity.image_seed, Some(777));

        let replaced = store
            .update(
                &created.id,
                PersonaDraft {
                    name: "角色A改名".into(),
                    system_prompt: "prompt2".into(),
                    identity: Some(SelfIdentity {
                        name: "月见".into(),
                        image_seed: Some(888),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(replaced.identity.name, "月见");
        assert_eq!(replaced.identity.image_seed, Some(888));

        let _ = std::fs::remove_dir_all(paths.home);
    }

    #[test]
    fn persist_identity_image_validates_format_and_security_fence() {
        let paths = temp_paths();
        std::fs::create_dir_all(&paths.support).unwrap();
        let outside = paths.home.join("outside.png");
        std::fs::write(&outside, b"\x89PNG\r\n\x1a\npayload").unwrap();
        let bad = paths.support.join("not-image.png");
        std::fs::write(&bad, b"hello world").unwrap();
        let inside = paths.support.join("images/gen.png");
        std::fs::create_dir_all(inside.parent().unwrap()).unwrap();
        std::fs::write(&inside, b"\x89PNG\r\n\x1a\npayload").unwrap();

        // Direct persist succeeds for user-selected outside path and copies into identity-images.
        let copied = persist_identity_image(&paths, outside.to_str().unwrap()).unwrap();
        assert!(crate::paths::contains(
            Path::new(&copied),
            &paths.identity_images_dir()
        ));
        assert!(Path::new(&copied).is_file());

        // Calling persist again on an already-stored identity image reuses it without duplicating.
        let reused = persist_identity_image(&paths, &copied).unwrap();
        assert_eq!(
            Path::new(&reused).file_name(),
            Path::new(&copied).file_name()
        );

        // Non-image file is rejected.
        assert!(persist_identity_image(&paths, bad.to_str().unwrap()).is_err());

        // Tool fence rejects outside paths unless explicitly in allowed_extra (turn attachments).
        assert!(persist_tool_identity_image(&paths, outside.to_str().unwrap(), &[]).is_err());
        assert!(persist_tool_identity_image(
            &paths,
            outside.to_str().unwrap(),
            &[outside.display().to_string()]
        )
        .is_ok());
        assert!(persist_tool_identity_image(&paths, inside.to_str().unwrap(), &[]).is_ok());

        let _ = std::fs::remove_dir_all(paths.home);
    }

    #[test]
    fn patch_identity_resolves_latest_attachment_token() {
        let paths = temp_paths();
        std::fs::create_dir_all(&paths.support).unwrap();
        let attachment = paths.support.join("avatar.png");
        std::fs::write(&attachment, b"\x89PNG\r\n\x1a\npayload").unwrap();
        let allowed = vec![attachment.display().to_string()];
        let next = patch_identity_from_value(
            &SelfIdentity::default(),
            &json!({"addReferenceImage": "latest", "name": "我", "imageSeed": 9}),
            Some(&paths),
            &allowed,
        )
        .unwrap();
        assert!(is_latest_reference_token("latest"));
        assert!(is_latest_reference_token("最近一张"));
        assert!(!is_latest_reference_token("avatar.png"));
        assert_eq!(next.name, "我");
        assert_eq!(next.image_seed, Some(9));
        assert_eq!(next.reference_images.len(), 1);
        assert!(Path::new(&next.reference_images[0]).is_file());
        let _ = std::fs::remove_dir_all(paths.home);
    }

    #[test]
    fn identity_tools_definitions_and_guidance() {
        let defs = identity_tool_definitions();
        let names: Vec<&str> = defs
            .iter()
            .filter_map(|item| item["function"]["name"].as_str())
            .collect();
        assert_eq!(names, vec![TOOL_IDENTITY_GET, TOOL_IDENTITY_UPDATE]);
        assert!(is_identity_tool(TOOL_IDENTITY_GET));
        assert!(is_identity_tool(TOOL_IDENTITY_UPDATE));
        assert!(!is_identity_tool(TOOL_LIST));

        let native_guide = identity_guidance(true);
        assert!(native_guide.contains("identity.update"));
        assert!(!native_guide.contains("```tool"));

        let text_guide = identity_guidance(false);
        assert!(text_guide.contains("```tool"));
        assert!(text_guide.contains("identity.get"));
    }

    #[test]
    fn corrupt_personas_file_is_quarantined_instead_of_reseeded() {
        let paths = temp_paths();
        std::fs::create_dir_all(&paths.support).unwrap();
        let path = paths.personas_file();
        let broken = r#"{"version":1,"items":[{"id":"custom-one","name":"我的"#;
        std::fs::write(&path, broken).unwrap();

        let store = PersonaStore::load(&paths);
        // Built-ins still serve in memory, but the file (and the custom
        // personas inside it) is not overwritten by the seed set.
        assert_eq!(store.list().len(), 6);
        assert!(!path.exists());
        assert_eq!(
            std::fs::read_to_string(path.with_extension("corrupt")).unwrap(),
            broken
        );

        let _ = std::fs::remove_dir_all(paths.home);
    }

    #[test]
    fn create_does_not_commit_when_the_write_fails() {
        let paths = temp_paths();
        // A file where the support directory belongs makes every write fail.
        std::fs::create_dir_all(&paths.home).unwrap();
        std::fs::write(&paths.support, b"not a directory").unwrap();
        let store = PersonaStore::load(&paths);
        let before = store.list().len();

        assert!(store
            .create(PersonaDraft {
                name: "写不进去".into(),
                ..Default::default()
            })
            .is_err());
        assert_eq!(store.list().len(), before);

        let _ = std::fs::remove_dir_all(paths.home);
    }
}
