// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

//! Extract tool calls that a model writes into its visible text. Engines do not
//! share one token-level convention: Hermes/Qwen use XML-ish tags, Inkling 2
//! uses its own frame, Mistral uses `[TOOL_CALLS]`, Llama uses a python tag.
//! This parser is only consulted when the engine returned no native calls.

use serde_json::Value;

use crate::chat::ToolCall;

pub struct ParsedText {
    pub calls: Vec<ToolCall>,
    pub visible: String,
}

pub fn parse(text: &str) -> ParsedText {
    let mut calls = Vec::new();
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut visible = text.to_string();

    // 1. Explicit blocks: <tool_call>…</tool_call> and ```tool … ```.
    let complete = blocks(text);
    for (start, end, inner) in &complete {
        let parsed = calls_from_inner(inner);
        if !parsed.is_empty() {
            calls.extend(parsed);
        }
        ranges.push((*start, *end));
    }

    // 2. An opening tag whose closing tag never arrived. Qwen4 does this under
    // plain sampling: the JSON is complete and the model fakes a tool response
    // after it. Treat everything from the tag on as wire format, otherwise the
    // raw call JSON lands in the transcript.
    let complete_ranges: Vec<(usize, usize)> = complete
        .iter()
        .map(|(start, end, _)| (*start, *end))
        .collect();
    if let Some((start, inner)) = open_call(text, &complete_ranges) {
        let parsed = calls_from_open(inner);
        if !parsed.is_empty() {
            calls.extend(parsed);
        }
        // Parsed or not, the model has left prose behind an opening tag: drop
        // the wire tail so it never reaches the transcript.
        ranges.push((start, text.len()));
    }

    // 3. `<tool_response>` is the result side of the same wire format; a model
    // echo of it is never part of the visible answer.
    ranges.extend(response_blocks(text));

    // 4. A faked uTools result reference such as
    // `[utools:tools_result_33c44704482e4476]`. It points at a result from
    // another product's transcript; this app never produced that call, and the
    // reference is not prose either.
    ranges.extend(utools_references(text));

    // 5. Inkling 2 frame: <|message_model|>NAME<|content_invoke_tool_json|>{…}
    if let Some((start, end, call)) = inkling(text) {
        calls.push(call);
        ranges.push((start, end));
    }

    // 6. Mistral / Llama trailing markers.
    for marker in ["[TOOL_CALLS]", "<|python_tag|>"] {
        if let Some(index) = text.find(marker) {
            let tail = &text[index + marker.len()..];
            let trimmed = tail.trim_start();
            if let Some((value, consumed)) = first_json_value(trimmed) {
                calls.extend(calls_from_value(&value));
                let start = index;
                let end = index + marker.len() + (tail.len() - trimmed.len()) + consumed;
                ranges.push((start, end));
            }
        }
    }

    ranges.sort_by_key(|(start, _)| *start);
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (start, end) in ranges {
        match merged.last_mut() {
            Some(last) if start < last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    for (start, end) in merged.into_iter().rev() {
        if start < visible.len() && end <= visible.len() {
            visible.replace_range(start..end, "");
        }
    }
    while visible.contains("\n\n\n") {
        visible = visible.replace("\n\n\n", "\n\n");
    }
    ParsedText {
        calls,
        visible: visible.trim().to_string(),
    }
}

fn blocks(text: &str) -> Vec<(usize, usize, String)> {
    let mut found = Vec::new();
    if let Ok(regex) = regex::Regex::new(r"(?s)<tool_call>\s*(.*?)\s*</tool_call>") {
        for capture in regex.captures_iter(text) {
            let (Some(whole), Some(inner)) = (capture.get(0), capture.get(1)) else {
                continue;
            };
            found.push((whole.start(), whole.end(), inner.as_str().to_string()));
        }
    }
    // ```tool 围栏：JSON 字符串内容（小说正文、文档里的 markdown 代码块）
    // 自身可以包含 ```，非贪婪匹配到第一个 ``` 会把调用 JSON 截断、整条调用
    // 被静默丢弃。先用 first_json_value（字符串感知，跟踪引号与转义）定位
    // 第一个完整 JSON 并连同收尾围栏一起吞掉；扫描失败（畸形内容）的围栏
    // 回退旧的非贪婪捕获，保持「wire 格式不进可见文本」的旧语义。
    let mut scanned: Vec<usize> = Vec::new();
    if let Ok(opening) = regex::Regex::new(r"(?s)```(?:tool|tool_call)[ \t]*\r?\n") {
        for open in opening.find_iter(text) {
            let rest = &text[open.end()..];
            let Some((_, consumed)) = first_json_value(rest) else {
                continue;
            };
            scanned.push(open.start());
            let mut end = open.end() + consumed;
            let tail = &text[end..];
            let trimmed = tail.trim_start_matches([' ', '\t', '\r', '\n']);
            if trimmed.starts_with("```") {
                end += tail.len() - trimmed.len() + 3;
            }
            found.push((open.start(), end, rest[..consumed].to_string()));
        }
    }
    if let Ok(regex) = regex::Regex::new(r"(?s)```(?:tool|tool_call)[ \t]*\r?\n(.*?)```") {
        for capture in regex.captures_iter(text) {
            let (Some(whole), Some(inner)) = (capture.get(0), capture.get(1)) else {
                continue;
            };
            if scanned.contains(&whole.start()) {
                continue;
            }
            found.push((whole.start(), whole.end(), inner.as_str().to_string()));
        }
    }
    found.sort_by_key(|(start, _, _)| *start);
    found
}

fn utools_references(text: &str) -> Vec<(usize, usize)> {
    let Ok(regex) = regex::Regex::new(r"(?i)\[utools:tools_result_[0-9a-f]+\]") else {
        return Vec::new();
    };
    regex
        .find_iter(text)
        .map(|found| (found.start(), found.end()))
        .collect()
}

fn calls_from_inner(inner: &str) -> Vec<ToolCall> {
    let trimmed = inner.trim();
    if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
        return calls_from_value(&value);
    }
    qwen_calls(trimmed)
}

/// The text after an opening tag may hold prose or a faked tool response after
/// the call itself, so take the first JSON value instead of requiring the whole
/// tail to parse.
fn calls_from_open(inner: &str) -> Vec<ToolCall> {
    let trimmed = inner.trim_start();
    if let Some((value, _)) = first_json_value(trimmed) {
        let calls = calls_from_value(&value);
        if !calls.is_empty() {
            return calls;
        }
    }
    qwen_calls(trimmed)
}

/// The first `<tool_call>` that is not inside a complete block, with the text
/// after its tag.
fn open_call<'a>(text: &'a str, complete: &[(usize, usize)]) -> Option<(usize, &'a str)> {
    const TAG: &str = "<tool_call>";
    text.match_indices(TAG)
        .find(|(index, _)| {
            !complete
                .iter()
                .any(|(start, end)| *start <= *index && *index < *end)
        })
        .map(|(index, _)| (index, &text[index + TAG.len()..]))
}

fn response_blocks(text: &str) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    if let Ok(regex) = regex::Regex::new(r"(?s)<tool_response>.*?</tool_response>") {
        for matched in regex.find_iter(text) {
            found.push((matched.start(), matched.end()));
        }
    }
    if let Some(index) = text.find("<tool_response>") {
        if !found
            .iter()
            .any(|(start, end)| *start <= index && index < *end)
        {
            found.push((index, text.len()));
        }
    }
    found
}

fn calls_from_value(value: &Value) -> Vec<ToolCall> {
    if let Some(rows) = value.as_array() {
        return rows.iter().flat_map(calls_from_value).collect();
    }
    let object = match value {
        Value::Object(object) => object,
        _ => return Vec::new(),
    };
    let function = object.get("function").and_then(Value::as_object);
    let name = object
        .get("name")
        .or_else(|| object.get("tool"))
        .and_then(Value::as_str)
        .or_else(|| {
            function
                .and_then(|row| row.get("name"))
                .and_then(Value::as_str)
        });
    let Some(name) = name else {
        return Vec::new();
    };
    let arguments = object
        .get("arguments")
        .or_else(|| object.get("parameters"))
        .or_else(|| object.get("input"))
        .or_else(|| function.and_then(|row| row.get("arguments")));
    let arguments = match arguments {
        Some(Value::String(text)) => text.clone(),
        Some(value) => value.to_string(),
        None => "{}".into(),
    };
    vec![ToolCall {
        id: format!("text-{}", uuid::Uuid::new_v4().simple()),
        name: name.to_string(),
        arguments,
    }]
}

fn qwen_calls(block: &str) -> Vec<ToolCall> {
    let Ok(function_regex) = regex::Regex::new(r"(?s)<function=([^>\s]+)>(.*?)</function>") else {
        return Vec::new();
    };
    let Ok(parameter_regex) =
        regex::Regex::new(r"(?s)<parameter=([^>\s]+)>\s*(.*?)\s*</parameter>")
    else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for function in function_regex.captures_iter(block) {
        let Some(name) = function.get(1).map(|value| value.as_str()) else {
            continue;
        };
        let body = function.get(2).map(|value| value.as_str()).unwrap_or("");
        let mut arguments = serde_json::Map::new();
        for parameter in parameter_regex.captures_iter(body) {
            let (Some(key), Some(raw)) = (parameter.get(1), parameter.get(2)) else {
                continue;
            };
            let raw = raw.as_str().trim();
            let value =
                serde_json::from_str::<Value>(raw).unwrap_or_else(|_| Value::String(raw.into()));
            arguments.insert(key.as_str().to_string(), value);
        }
        result.push(ToolCall {
            id: format!("text-{}", uuid::Uuid::new_v4().simple()),
            name: name.to_string(),
            arguments: Value::Object(arguments).to_string(),
        });
    }
    result
}

fn inkling(text: &str) -> Option<(usize, usize, ToolCall)> {
    let start = text.find("<|message_model|>")?;
    let rest = &text[start + "<|message_model|>".len()..];
    let (name, after_name) = rest.split_once("<|content_invoke_tool_json|>")?;
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let after_name_start = start + "<|message_model|>".len() + (rest.len() - after_name.len());
    let trimmed = after_name.trim_start();
    let (value, consumed) = first_json_value(trimmed)?;
    let arguments = serde_json::to_string(&value).ok()?;
    let call = ToolCall {
        id: format!("text-{}", uuid::Uuid::new_v4().simple()),
        name: name.to_string(),
        arguments,
    };
    let end_marker = "<|end_message|>";
    let end = (after_name_start + (after_name.len() - trimmed.len()) + consumed).min(text.len());
    let end = if text[end..].starts_with(end_marker) {
        end + end_marker.len()
    } else {
        end
    };
    Some((start, end, call))
}

/// Find one JSON value at the start of `text`, returning it and the bytes used.
fn first_json_value(text: &str) -> Option<(Value, usize)> {
    let trimmed = text.trim_start();
    let offset = text.len() - trimmed.len();
    let first = trimmed.chars().next()?;
    if first != '{' && first != '[' {
        return None;
    }
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    for (index, ch) in trimmed.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' | '[' => depth += 1,
            '}' | ']' => {
                depth -= 1;
                if depth == 0 {
                    let end = index + ch.len_utf8();
                    let value = serde_json::from_str(&trimmed[..end]).ok()?;
                    return Some((value, offset + end));
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn hermes_block_is_parsed_and_removed() {
        let text = "先看看\n<tool_call>{\"name\":\"fs.list\",\"arguments\":{\"path\":\".\"}}</tool_call>\n再回答";
        let parsed = parse(text);
        assert_eq!(parsed.calls.len(), 1);
        assert_eq!(parsed.calls[0].name, "fs.list");
        assert!(!parsed.visible.contains("<tool_call>"));
        assert!(parsed.visible.contains("先看看"));
    }

    #[test]
    fn qwen_xml_parameters_keep_json_types() {
        let text = "<tool_call><function=fs.delete><parameter=path>a.txt</parameter><parameter=recursive>true</parameter></function></tool_call>";
        let parsed = parse(text);
        assert_eq!(parsed.calls.len(), 1);
        let args: Value = serde_json::from_str(&parsed.calls[0].arguments).unwrap();
        assert_eq!(args["path"], "a.txt");
        assert_eq!(args["recursive"], true);
    }

    #[test]
    fn inkling_frame_is_parsed() {
        let text = "我来列目录\n<|message_model|>fs.list<|content_invoke_tool_json|>{\"path\":\".\"}<|end_message|>";
        let parsed = parse(text);
        assert_eq!(parsed.calls.len(), 1);
        assert_eq!(parsed.calls[0].name, "fs.list");
        assert!(parsed.visible.contains("我来列目录"));
        assert!(!parsed.visible.contains("message_model"));
    }

    #[test]
    fn mistral_array_is_parsed() {
        let text = "ok [TOOL_CALLS] [{\"name\":\"fs.read\",\"arguments\":{\"path\":\"a\"}}]";
        let parsed = parse(text);
        assert_eq!(parsed.calls.len(), 1);
        assert_eq!(parsed.calls[0].name, "fs.read");
        assert!(!parsed.visible.contains("TOOL_CALLS"));
    }

    #[test]
    fn unclosed_qwen_block_still_runs_and_hides_wire_text() {
        let text = "会难过呀，那我就要蹲在角落里画圈圈了。不过你舍不得删我对不对？<tool_call>\n{\"name\":\"fs.read\",\"arguments\":{\"path\":\"notes.md\"}}\n```\n\nThe above fs.read tool call is valid.";
        let parsed = parse(text);
        assert_eq!(parsed.calls.len(), 1);
        assert_eq!(parsed.calls[0].name, "fs.read");
        let args: Value = serde_json::from_str(&parsed.calls[0].arguments).unwrap();
        assert_eq!(args["path"], "notes.md");
        assert_eq!(
            parsed.visible,
            "会难过呀，那我就要蹲在角落里画圈圈了。不过你舍不得删我对不对？"
        );
    }

    #[test]
    fn tool_response_echo_is_stripped() {
        let text = "查完了。\n<tool_response>\n{\"ok\":true}\n</tool_response>";
        let parsed = parse(text);
        assert!(parsed.calls.is_empty());
        assert_eq!(parsed.visible, "查完了。");
    }

    #[test]
    fn utools_result_reference_is_stripped_without_becoming_a_call() {
        let text =
            "西安事变和平解决标志着十年内战基本结束。\n[utools:tools_result_33c44704482e4476]";
        let parsed = parse(text);
        assert!(parsed.calls.is_empty());
        assert_eq!(parsed.visible, "西安事变和平解决标志着十年内战基本结束。");
    }

    #[test]
    fn utools_result_reference_is_stripped_inside_prose() {
        let parsed = parse("答案是 B[utools:tools_result_deadbeef]，不是 A。");
        assert!(parsed.calls.is_empty());
        assert_eq!(parsed.visible, "答案是 B，不是 A。");
    }

    #[test]
    fn fenced_tool_call_with_backticks_inside_json_string_is_parsed() {
        // 小说正文里的 markdown 代码块：JSON 字符串自带 ```，旧的非贪婪
        // 围栏匹配会在此截断，整条 write_text_file 调用被静默丢弃。
        let content = "# 第一章\n\n正文里有个代码块：\n\n```rust\nfn main() {}\n```\n\n完。";
        let call = json!({
            "name": "write_text_file",
            "arguments": {"path": "~/a.md", "content": content}
        });
        let text = format!("好的，我来写。\n```tool\n{call}\n```\n写好了。");
        let parsed = parse(&text);
        assert_eq!(parsed.calls.len(), 1);
        assert_eq!(parsed.calls[0].name, "write_text_file");
        let args: Value = serde_json::from_str(&parsed.calls[0].arguments).unwrap();
        assert_eq!(args["content"], content);
        assert_eq!(args["path"], "~/a.md");
        assert!(!parsed.visible.contains("```tool"));
        assert_eq!(parsed.visible, "好的，我来写。\n\n写好了。");
    }

    #[test]
    fn fenced_array_of_calls_is_parsed() {
        let text = "```tool\n[{\"name\":\"a.list\",\"arguments\":{}},{\"name\":\"b.run\",\"arguments\":{\"cmd\":\"ls\"}}]\n```";
        let parsed = parse(text);
        assert_eq!(parsed.calls.len(), 2);
        assert_eq!(parsed.calls[0].name, "a.list");
        assert_eq!(parsed.calls[1].name, "b.run");
    }

    #[test]
    fn malformed_fenced_block_is_still_swallowed() {
        // 扫描失败的畸形围栏回退旧行为：仍按 wire 格式吞掉，不进可见文本。
        let text = "看看\n```tool\n{\"name\": broken\n```\n回答";
        let parsed = parse(text);
        assert!(parsed.calls.is_empty());
        assert!(!parsed.visible.contains("```tool"));
    }

    #[test]
    fn fenced_block_with_prose_before_json_falls_back_to_swallow() {
        let text = "```tool\n马上调用：{\"name\":\"a.list\",\"arguments\":{}}\n```";
        let parsed = parse(text);
        assert!(parsed.calls.is_empty());
        assert!(!parsed.visible.contains("```tool"));
    }

    #[test]
    fn ordinary_json_in_text_is_untouched() {
        let parsed = parse("这里是一个配置：{\"a\": 1}");
        assert!(parsed.calls.is_empty());
        assert_eq!(parsed.visible, "这里是一个配置：{\"a\": 1}");
    }
}
