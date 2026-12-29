// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

//! 聊天附件：分类 picked/dropped 文件，并把文本正文读进请求。
//!
//! 输入框接受图片与文本/代码文件两类附件：图片走视觉通道（`image_url` 内容），
//! 文本文件在这里带上限读取，正文随消息作为额外文本 part 发出——历史里只存
//! 路径，模型服务永远看不到二进制块。音频/视频暂不开放入口。

use std::path::Path;

use serde::{Deserialize, Serialize};

/// 正文内联进 prompt 的上限：512 KB 的日志已经远超任何上下文窗口。
/// 读取在此截断而不是报错，超长文件不会整份进内存。
pub const MAX_TEXT_BYTES: u64 = 512 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AttachmentKind {
    Image,
    File,
    Code,
}

/// 与 `image_data_url` 的 mime 映射保持一致：映射表里没有的扩展名
/// （如 heic）会被错标成 png，宁可收不进选择器。
pub const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "webp", "gif"];

/// 前端 `attachmentKindOf` 镜像这份列表，两边同步改。
pub const CODE_EXTS: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "py", "go", "swift", "sh", "bash", "zsh", "c",
    "h", "cpp", "hpp", "cc", "cxx", "java", "kt", "kts", "rb", "php", "cs", "sql", "html", "css",
    "scss", "less", "vue", "svelte", "json", "jsonc", "yaml", "yml", "toml", "ini", "xml", "proto",
    "graphql",
];

pub const FILE_EXTS: &[&str] = &[
    "txt", "md", "markdown", "log", "csv", "tsv", "tex", "org", "rst", "adoc",
];

/// 按扩展名分类；不在支持列表里的文件（音频/视频/二进制）返回 None。
pub fn kind(path: &Path) -> Option<AttachmentKind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if IMAGE_EXTS.contains(&ext.as_str()) {
        Some(AttachmentKind::Image)
    } else if CODE_EXTS.contains(&ext.as_str()) {
        Some(AttachmentKind::Code)
    } else if FILE_EXTS.contains(&ext.as_str()) {
        Some(AttachmentKind::File)
    } else {
        None
    }
}

/// 带上限读文本正文：超过 `MAX_TEXT_BYTES` 截断而不是报错，几个 GB 的日志也
/// 只会读进上限那么多；截断点落在多字节字符中间时回退到字符起点；非 UTF-8
/// 字节按 lossy 替换，坏字节不会让附件发送失败。
pub fn read_text(path: &Path) -> Result<String, String> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut data = Vec::new();
    file.take(MAX_TEXT_BYTES + 1)
        .read_to_end(&mut data)
        .map_err(|error| error.to_string())?;
    if data.len() > MAX_TEXT_BYTES as usize {
        data.truncate(MAX_TEXT_BYTES as usize);
        trim_incomplete_utf8(&mut data);
    }
    Ok(String::from_utf8_lossy(&data).into_owned())
}

/// 截断点落在多字节 UTF-8 字符中间时，把末尾残缺序列（最多 3 字节）整段回退，
/// 避免 lossy 解码把半个字符变成末尾的 U+FFFD。
fn trim_incomplete_utf8(data: &mut Vec<u8>) {
    let len = data.len();
    if len == 0 {
        return;
    }
    let mut start = len;
    for _ in 0..3 {
        if start == 0 || data[start - 1] & 0xC0 != 0x80 {
            break;
        }
        start -= 1;
    }
    if start == 0 {
        return;
    }
    start -= 1;
    let expected = match data[start] {
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => return,
    };
    if len - start < expected {
        data.truncate(start);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions_decide_the_attachment_kind() {
        assert_eq!(kind(Path::new("a/b.png")), Some(AttachmentKind::Image));
        assert_eq!(kind(Path::new("notes.MD")), Some(AttachmentKind::File));
        assert_eq!(kind(Path::new("src/main.rs")), Some(AttachmentKind::Code));
        assert_eq!(kind(Path::new("movie.mp4")), None);
        assert_eq!(kind(Path::new("voice.mp3")), None);
        assert_eq!(kind(Path::new("noext")), None);
    }

    #[test]
    fn text_reads_stop_at_the_cap() {
        let dir = std::env::temp_dir().join(format!(
            "mina-attachments-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("big.log");
        std::fs::write(&path, vec![b'a'; MAX_TEXT_BYTES as usize + 4096]).unwrap();
        let text = read_text(&path).unwrap();
        assert_eq!(text.len(), MAX_TEXT_BYTES as usize);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn text_reads_do_not_split_multibyte_characters() {
        let dir = std::env::temp_dir().join(format!(
            "mina-attachments-cjk-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cjk.log");
        std::fs::write(&path, "汉".repeat(MAX_TEXT_BYTES as usize / 3 + 10)).unwrap();
        let text = read_text(&path).unwrap();
        assert!(!text.contains('\u{FFFD}'));
        assert_eq!(text.len(), MAX_TEXT_BYTES as usize - 2);
        assert!(text.chars().all(|ch| ch == '汉'));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
