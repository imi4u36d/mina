// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

//! 本地文件工具：让对话模型直接读写用户电脑上的文本文件、浏览目录。
//!
//! 边界：所有路径先做 `~` 展开；读取、写入与列目录都有字节/条目上限，
//! 因为工具结果会随会话历史在每一轮重放，无上限的大文件会撑爆上下文。
//! 读取按上限限量读取（`take`），几 GB 的日志或权重文件也只会进内存
//! 前 256KB。结果一律是纯文本，模型可以直接引用；破坏性操作由系统提示
//! 引导模型先与用户确认，本模块只做机械限制，不做审批。

use std::path::PathBuf;

use serde_json::{json, Value};

use crate::chat::ToolCall;
use crate::paths::Paths;

pub const TOOL_READ: &str = "read_text_file";
pub const TOOL_WRITE: &str = "write_text_file";
pub const TOOL_LIST: &str = "list_directory";

/// 单次读取上限。超过时在字符边界截断并附说明，避免超大日志灌满历史。
pub const MAX_READ_BYTES: usize = 256 * 1024;
/// 单次写入上限：一整本中文小说的 UTF-8 文本也远小于此。
pub const MAX_WRITE_BYTES: usize = 4 * 1024 * 1024;
/// 目录列表条目上限，超出部分以省略说明代替。
pub const MAX_LIST_ENTRIES: usize = 500;

pub fn is_file_tool(name: &str) -> bool {
    matches!(name, TOOL_READ | TOOL_WRITE | TOOL_LIST)
}

pub fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "type": "function",
            "function": {
                "name": TOOL_READ,
                "description": "读取用户电脑上某个文本文件的内容（UTF-8）。修改已有文件前先读原文；单次最多返回 256KB，超出会截断并注明。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "文件路径，支持 ~ 开头（如 ~/Documents/小说/第一章.md）"
                        }
                    },
                    "required": ["path"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": TOOL_WRITE,
                "description": "把文本内容写入用户电脑上的文件（自动创建缺失的上级目录）。写小说、长文、报告等需要保存的成品时用本工具落盘，写完在回复里告知完整路径。单次最多 4MB。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "文件路径，支持 ~ 开头；上级目录不存在时自动创建"
                        },
                        "content": {
                            "type": "string",
                            "description": "要写入的完整文本内容"
                        },
                        "append": {
                            "type": "boolean",
                            "description": "true 为追加到文件末尾（分章续写用），默认 false 覆盖写入"
                        }
                    },
                    "required": ["path", "content"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": TOOL_LIST,
                "description": "列出用户电脑上某个目录的内容（名称、类型与大小），写新文件前确认目标目录、避免覆盖已有文件时使用。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "目录路径，支持 ~ 开头；省略时列出主目录"
                        }
                    }
                }
            }
        }),
    ]
}

/// 系统提示块。原生引擎拿到上面的 schema，但目录行仍负责在用户开口前
/// 告诉模型这些能力存在；没有 `tool-use` 的引擎还需要 ```tool 线格式。
/// `images` 表示当前是否配置了图像模型：没有时不能在提示里承诺
/// generate_images，否则模型会调用一个不存在的工具。
pub fn guidance(native: bool, images: bool) -> String {
    let mut lines = vec![
        "本地文件能力（read_text_file / write_text_file / list_directory）：".to_string(),
        "- 你可以直接读写用户电脑上的文本文件、浏览目录：修改已有文件前先用 read_text_file 读原文，写新文件前用 list_directory 确认目标目录，避免覆盖。"
            .to_string(),
        "- 用户要你写小说、长文、报告等需要保存的内容时，用 write_text_file 把成品写入文件（Markdown 优先），写完在回复里告知完整路径。保存位置：用户指定目录优先；未指定时在 ~/Documents/MINA/ 下按主题建子目录（如 ~/Documents/MINA/小说/<书名>/）。长篇可按章分文件，或用 append: true 续写同一文件。"
            .to_string(),
    ];
    if images {
        lines.push("- 写小说等需要插画/封面的作品时：正文用 write_text_file 保存；封面与插图调用 generate_images 生成，需要随作品保存时，用 run_shell_command 把 generate_images 返回的成图路径复制进作品目录。".to_string());
    } else {
        lines.push("- 写小说等需要插画/封面的作品时：正文用 write_text_file 保存；当前没有可用的图像模型，封面无法生成——如实告诉用户需要先在设置里配置图像模型，不要承诺画不了的事。".to_string());
    }
    lines.push("- 路径支持 ~ 开头；单次读取最多返回 256KB（超出截断并注明，需要更长的内容可用 run_shell_command 分段读取），单次写入上限 4MB。".to_string());
    if !native {
        lines.push(
            "需要调用文件工具时输出一个 ```tool 代码块：\n```tool\n{\"name\":\"write_text_file\",\"arguments\":{\"path\":\"~/Documents/MINA/小说/第一章.md\",\"content\":\"# 第一章\\n…\"}}\n```"
                .to_string(),
        );
    }
    lines.join("\n")
}

/// 执行一个文件工具调用，返回给模型的纯文本结果。
pub fn execute_tool(paths: &Paths, call: &ToolCall) -> String {
    let args: Value = serde_json::from_str(&call.arguments).unwrap_or(Value::Null);
    match call.name.as_str() {
        TOOL_READ => read_text_file(paths, &args),
        TOOL_WRITE => write_text_file(paths, &args),
        TOOL_LIST => list_directory(paths, &args),
        _ => format!("没有名为 {} 的文件工具。", call.name),
    }
}

/// `~` 与 `~/…` 展开到主目录；其余路径按字面使用（相对路径落在应用工作
/// 目录，系统提示已要求模型使用绝对路径或 ~ 开头）。
fn resolve_path(paths: &Paths, raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("路径不能为空".into());
    }
    if trimmed == "~" {
        return Ok(paths.home.clone());
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        return Ok(paths.home.join(rest.trim_start_matches('/')));
    }
    Ok(PathBuf::from(trimmed))
}

fn str_field(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
}

fn read_text_file(paths: &Paths, args: &Value) -> String {
    let Some(raw) = str_field(args, "path") else {
        return "读取失败：缺少路径参数 path。".into();
    };
    let path = match resolve_path(paths, &raw) {
        Ok(path) => path,
        Err(error) => return format!("读取失败：{error}"),
    };
    if !path.is_file() {
        return format!("读取失败：文件不存在或不是普通文件：{}", path.display());
    }
    let metadata = match std::fs::metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) => return format!("读取失败：{}", error),
    };
    if metadata.len() == 0 {
        return format!("{} 是空文件（0 字节）。", path.display());
    }
    // 限量读取：最多 MAX_READ_BYTES+1 字节，多出的 1 字节只用于判断是否需要
    // 截断。几 GB 的日志或权重文件绝不整体进内存——工具结果还会随会话历史
    // 在每一轮重放。
    use std::io::Read;
    let mut buf = Vec::new();
    if let Err(error) = std::fs::File::open(&path)
        .and_then(|file| file.take((MAX_READ_BYTES + 1) as u64).read_to_end(&mut buf))
    {
        return format!("读取失败：{}", error);
    }
    // 前 8KB 里有 NUL 字节即判定为二进制；判定只依赖已限量读入的头部。
    if buf.iter().take(8192).any(|byte| *byte == 0) {
        return format!(
            "读取失败：{} 不是文本文件（含二进制内容），请用 run_shell_command 处理。",
            path.display()
        );
    }
    if buf.len() <= MAX_READ_BYTES {
        return match String::from_utf8(buf) {
            Ok(text) => text,
            Err(error) => {
                return format!("读取失败：{} 不是 UTF-8 文本（{error}）。", path.display())
            }
        };
    }
    // 截断点回退到字符边界再校验 UTF-8；总量以 metadata 为准，不是读取量。
    let mut end = MAX_READ_BYTES;
    while end > 0 && (buf[end] & 0xC0) == 0x80 {
        end -= 1;
    }
    let text = match String::from_utf8(buf[..end].to_vec()) {
        Ok(text) => text,
        Err(error) => return format!("读取失败：{} 不是 UTF-8 文本（{error}）。", path.display()),
    };
    format!(
        "{text}\n\n[已截断：文件共 {} 字节，只返回前 {} 字节；需要后续内容可用 run_shell_command 分段读取]",
        metadata.len(),
        end
    )
}

fn write_text_file(paths: &Paths, args: &Value) -> String {
    let Some(raw) = str_field(args, "path") else {
        return "写入失败：缺少路径参数 path。".into();
    };
    let Some(content) = args.get("content").and_then(Value::as_str) else {
        return "写入失败：缺少内容参数 content。".into();
    };
    if content.len() > MAX_WRITE_BYTES {
        return format!(
            "写入失败：内容共 {} 字节，超过上限 {} 字节；请分章写入或用 append 续写。",
            content.len(),
            MAX_WRITE_BYTES
        );
    }
    let append = args.get("append").and_then(Value::as_bool).unwrap_or(false);
    let path = match resolve_path(paths, &raw) {
        Ok(path) => path,
        Err(error) => return format!("写入失败：{error}"),
    };
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            if let Err(error) = std::fs::create_dir_all(parent) {
                return format!("写入失败：无法创建目录 {}：{error}", parent.display());
            }
        }
    }
    let result = if append {
        use std::io::Write;
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut file| file.write_all(content.as_bytes()))
    } else {
        std::fs::write(&path, content)
    };
    match result {
        Ok(()) => format!(
            "已写入 {}（{} 字节，{}）。",
            path.display(),
            content.len(),
            if append { "追加" } else { "覆盖" }
        ),
        Err(error) => format!("写入失败：{error}"),
    }
}

fn list_directory(paths: &Paths, args: &Value) -> String {
    let raw = str_field(args, "path").unwrap_or_else(|| "~".into());
    let path = match resolve_path(paths, &raw) {
        Ok(path) => path,
        Err(error) => return format!("浏览失败：{error}"),
    };
    if !path.is_dir() {
        return format!("浏览失败：目录不存在：{}", path.display());
    }
    let mut entries: Vec<(String, bool, u64)> = Vec::new();
    let mut total = 0usize;
    let dir = match std::fs::read_dir(&path) {
        Ok(dir) => dir,
        Err(error) => return format!("浏览失败：{error}"),
    };
    for entry in dir {
        let Ok(entry) = entry else { continue };
        total += 1;
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(metadata) = entry.metadata() else {
            entries.push((name, entry.path().is_dir(), 0));
            continue;
        };
        entries.push((name, metadata.is_dir(), metadata.len()));
    }
    if total == 0 {
        return format!("{} 是空目录。", path.display());
    }
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    let mut rows = vec![format!("{}（共 {} 项）：", path.display(), total)];
    for (index, (name, is_dir, size)) in entries.iter().enumerate() {
        if index >= MAX_LIST_ENTRIES {
            rows.push(format!(
                "……另有 {} 项未列出。",
                entries.len() - MAX_LIST_ENTRIES
            ));
            break;
        }
        if *is_dir {
            rows.push(format!("[目录] {name}/"));
        } else {
            rows.push(format!("[文件] {name}（{}）", human_size(*size)));
        }
    }
    rows.join("\n")
}

fn human_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;
    if bytes >= MB {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    } else if bytes >= KB {
        format!("{:.1} KB", bytes as f64 / KB as f64)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn temp_paths(tag: &str) -> (Paths, PathBuf) {
        let root = std::env::temp_dir().join(format!("mina-files-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).expect("create temp root");
        let paths = Paths {
            home: root.clone(),
            support: root.join("support"),
            logs: root.join("logs"),
        };
        (paths, root)
    }

    fn call(name: &str, arguments: Value) -> ToolCall {
        ToolCall {
            id: "call-1".into(),
            name: name.into(),
            arguments: arguments.to_string(),
        }
    }

    fn cleanup(root: &Path) {
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn resolve_path_expands_tilde_and_rejects_empty() {
        let (paths, root) = temp_paths("resolve");
        assert_eq!(resolve_path(&paths, "~").unwrap(), root);
        assert_eq!(
            resolve_path(&paths, "~/Documents/小说").unwrap(),
            root.join("Documents/小说")
        );
        assert_eq!(
            resolve_path(&paths, "relative.txt").unwrap(),
            PathBuf::from("relative.txt")
        );
        assert!(resolve_path(&paths, "  ").is_err());
        cleanup(&root);
    }

    #[test]
    fn read_returns_content_and_rejects_missing_binary_and_dir() {
        let (paths, root) = temp_paths("read");
        std::fs::write(root.join("chapter.md"), "# 第一章\n月光落在窗台。").unwrap();
        let result = execute_tool(&paths, &call(TOOL_READ, json!({"path": "~/chapter.md"})));
        assert_eq!(result, "# 第一章\n月光落在窗台。");

        let missing = execute_tool(&paths, &call(TOOL_READ, json!({"path": "~/nope.md"})));
        assert!(missing.contains("文件不存在"), "{missing}");

        std::fs::write(root.join("blob.bin"), b"\x00\x01\x02binary").unwrap();
        let binary = execute_tool(&paths, &call(TOOL_READ, json!({"path": "~/blob.bin"})));
        assert!(binary.contains("不是文本文件"), "{binary}");

        let dir = execute_tool(&paths, &call(TOOL_READ, json!({"path": "~"})));
        assert!(dir.contains("文件不存在"), "{dir}");

        let no_path = execute_tool(&paths, &call(TOOL_READ, json!({})));
        assert!(no_path.contains("缺少路径参数"), "{no_path}");
        cleanup(&root);
    }

    #[test]
    fn read_truncates_at_char_boundary_with_note() {
        let (paths, root) = temp_paths("truncate");
        // 超过上限的多字节文本：截断点必须落在字符边界上。
        let big: String = "小说".repeat(MAX_READ_BYTES);
        std::fs::write(root.join("big.md"), &big).unwrap();
        let result = execute_tool(&paths, &call(TOOL_READ, json!({"path": "~/big.md"})));
        assert!(result.contains("[已截断"), "{result}");
        let head = result.split("\n\n[已截断").next().unwrap();
        assert!(head.len() <= MAX_READ_BYTES);
        // 截断点落在字符边界上：按 head 长度切片原文，非边界索引会直接 panic。
        assert_eq!(head, &big[..head.len()]);
        cleanup(&root);
    }

    #[test]
    fn read_caps_large_files_instead_of_buffering_them() {
        let (paths, root) = temp_paths("large");
        // 40MB 重复文本：结果必须有界，且截断说明里的总量来自 metadata
        // 而不是实际读取量——整读大文件的旧行为会直接撑爆内存。
        let chunk = "小说正文。".repeat(64);
        let chunks = (40 * 1024 * 1024) / chunk.len() + 1;
        let total = chunk.len() * chunks;
        {
            use std::io::Write;
            let mut file = std::fs::File::create(root.join("huge.md")).unwrap();
            for _ in 0..chunks {
                file.write_all(chunk.as_bytes()).unwrap();
            }
        }
        let result = execute_tool(&paths, &call(TOOL_READ, json!({"path": "~/huge.md"})));
        assert!(result.contains("[已截断"), "{result}");
        assert!(result.contains(&format!("文件共 {total} 字节")), "{result}");
        let head = result.split("\n\n[已截断").next().unwrap();
        assert!(head.len() <= MAX_READ_BYTES);

        // 大二进制文件：前 8KB 的 NUL 即拒绝，与文件大小无关。
        {
            use std::io::Write;
            let mut file = std::fs::File::create(root.join("huge.bin")).unwrap();
            file.write_all(&[0u8; 8192]).unwrap();
            file.write_all(&vec![b'a'; 4 * 1024 * 1024]).unwrap();
        }
        let binary = execute_tool(&paths, &call(TOOL_READ, json!({"path": "~/huge.bin"})));
        assert!(binary.contains("不是文本文件"), "{binary}");
        cleanup(&root);
    }

    #[test]
    fn write_creates_parents_overwrites_and_appends() {
        let (paths, root) = temp_paths("write");
        let first = execute_tool(
            &paths,
            &call(
                TOOL_WRITE,
                json!({"path": "~/Documents/MINA/小说/书名/第一章.md", "content": "# 第一章\n"}),
            ),
        );
        assert!(first.contains("已写入"), "{first}");
        assert!(first.contains("覆盖"), "{first}");
        assert!(root.join("Documents/MINA/小说/书名/第一章.md").is_file());

        let second = execute_tool(
            &paths,
            &call(
                TOOL_WRITE,
                json!({"path": "~/Documents/MINA/小说/书名/第一章.md", "content": "续写。", "append": true}),
            ),
        );
        assert!(second.contains("追加"), "{second}");
        let text =
            std::fs::read_to_string(root.join("Documents/MINA/小说/书名/第一章.md")).unwrap();
        assert_eq!(text, "# 第一章\n续写。");

        let no_content = execute_tool(&paths, &call(TOOL_WRITE, json!({"path": "~/x.md"})));
        assert!(no_content.contains("缺少内容参数"), "{no_content}");

        let oversize = "x".repeat(MAX_WRITE_BYTES + 1);
        let rejected = execute_tool(
            &paths,
            &call(TOOL_WRITE, json!({"path": "~/x.md", "content": oversize})),
        );
        assert!(rejected.contains("超过上限"), "{rejected}");
        cleanup(&root);
    }

    #[test]
    fn list_formats_entries_caps_and_defaults_to_home() {
        let (paths, root) = temp_paths("list");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("note.md"), "hello").unwrap();
        let result = execute_tool(&paths, &call(TOOL_LIST, json!({"path": "~"})));
        assert!(result.contains("[目录] sub/"), "{result}");
        assert!(result.contains("[文件] note.md"), "{result}");
        assert!(result.contains("共 2 项"), "{result}");

        // 单独目录里放 501 项：列出前 500，省略说明恰好报 1。
        let bulk_root = root.join("bulk");
        std::fs::create_dir_all(&bulk_root).unwrap();
        for index in 0..(MAX_LIST_ENTRIES + 1) {
            std::fs::write(bulk_root.join(format!("bulk-{index:04}.txt")), "x").unwrap();
        }
        let capped = execute_tool(&paths, &call(TOOL_LIST, json!({"path": "~/bulk"})));
        assert!(capped.contains("另有 1 项未列出"), "{capped}");

        let missing = execute_tool(&paths, &call(TOOL_LIST, json!({"path": "~/nope"})));
        assert!(missing.contains("目录不存在"), "{missing}");

        // 省略 path 时默认列出主目录。
        let defaulted = execute_tool(&paths, &call(TOOL_LIST, json!({})));
        assert!(
            defaulted.contains(root.display().to_string().as_str()),
            "{defaulted}"
        );
        cleanup(&root);
    }

    #[test]
    fn human_size_formats_units() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(2048), "2.0 KB");
        assert_eq!(human_size(5 * 1024 * 1024), "5.0 MB");
    }

    #[test]
    fn tool_definitions_and_guidance_expose_all_file_tools() {
        let definitions = tool_definitions();
        assert_eq!(definitions.len(), 3);
        let names: Vec<&str> = definitions
            .iter()
            .map(|tool| tool["function"]["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, vec![TOOL_READ, TOOL_WRITE, TOOL_LIST]);
        let block = guidance(true, true);
        for name in [TOOL_READ, TOOL_WRITE, TOOL_LIST] {
            assert!(block.contains(name), "{name} missing from guidance");
        }
        assert!(
            block.contains("小说"),
            "guidance should cover the novel workflow"
        );
        assert!(guidance(false, true).contains("```tool"));
        // 未配置图像模型时不承诺 generate_images，避免调用不存在的工具。
        let without_images = guidance(true, false);
        assert!(!without_images.contains("generate_images"));
        assert!(without_images.contains("图像模型"));
    }
}
