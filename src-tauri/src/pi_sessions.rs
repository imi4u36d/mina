//! Read-only index of pi coding-agent session files.
//!
//! Pi stores each session as a JSONL file under
//! `$PI_CODING_AGENT_SESSION_DIR` (or `~/.pi/agent/sessions`) in
//! `--<encoded cwd>--/<timestamp>_<id>.jsonl` directories. The first line is a
//! `session` header; later lines are entries such as `message` or
//! `session_info`. Nothing here mutates pi state: files are streamed line by
//! line and any unreadable file or line is skipped.

use serde::Serialize;
use serde_json::Value;
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Files above this size are treated as hostile and skipped.
const MAX_SESSION_FILE_BYTES: u64 = 64 * 1024 * 1024;
const DEFAULT_LIMIT: usize = 40;
const MAX_LIMIT: usize = 200;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiSessionSummary {
    pub path: String,
    pub session_id: String,
    pub cwd: String,
    pub name: Option<String>,
    pub first_user_text: String,
    pub updated_at: u64,
    pub message_count: usize,
    pub parent_session: Option<String>,
}

/// List recent pi sessions, newest first.
///
/// Errors only when the session root exists but cannot be read; a missing root
/// simply means there are no sessions yet. Individual files are best effort.
#[tauri::command]
pub fn pi_list_sessions(limit: Option<usize>) -> Result<Vec<PiSessionSummary>, String> {
    let root = session_root().ok_or_else(|| {
        "Could not locate the pi session directory (no home directory)".to_string()
    })?;

    match fs::read_dir(&root) {
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => {
            return Err(format!(
                "Failed to read pi session directory {}: {err}",
                root.display()
            ));
        }
    }

    // Sessions are ranked by file mtime, so statting everything and only
    // parsing the newest files keeps startup cheap on large session stores.
    let mut dated: Vec<(PathBuf, FileFacts)> = Vec::new();
    let mut undated: Vec<(PathBuf, Option<FileFacts>)> = Vec::new();
    for path in collect_session_files(&root) {
        match file_facts(&path) {
            Some(facts) if facts.modified_ms.is_some() => dated.push((path, facts)),
            facts => undated.push((path, facts)),
        }
    }
    dated.sort_by(|a, b| {
        b.1.modified_ms
            .cmp(&a.1.modified_ms)
            .then_with(|| a.0.cmp(&b.0))
    });

    let limit = effective_limit(limit);
    let mut sessions: Vec<PiSessionSummary> = Vec::with_capacity(limit);
    for (path, facts) in dated {
        if sessions.len() >= limit {
            break;
        }
        if let Some(summary) = read_session_file(&path, Some(facts)) {
            sessions.push(summary);
        }
    }
    // Files whose mtime is unavailable fall back to their header timestamp, so
    // they can still land anywhere in the final order.
    for (path, facts) in undated {
        if let Some(summary) = read_session_file(&path, facts) {
            sessions.push(summary);
        }
    }
    sessions.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| a.path.cmp(&b.path))
    });
    sessions.truncate(limit);
    Ok(sessions)
}

fn delete_session_in_root(root: &Path, raw_path: &str) -> Result<(), String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err("会话路径不能为空".to_string());
    }
    if !root.exists() {
        return Err("Pi 会话根目录不存在".to_string());
    }
    let canon_root = fs::canonicalize(root)
        .map_err(|e| format!("无法访问会话根目录 {}: {e}", root.display()))?;
    let target = PathBuf::from(trimmed);
    if !target.exists() {
        return Err("会话文件不存在".to_string());
    }
    let canon_path = fs::canonicalize(&target)
        .map_err(|e| format!("无法访问会话文件 {}: {e}", target.display()))?;

    if !canon_path.starts_with(&canon_root) {
        return Err("拒绝删除 Pi 会话目录之外的文件".to_string());
    }
    if !canon_path.is_file() || canon_path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
        return Err("仅允许删除 .jsonl 会话文件".to_string());
    }

    fs::remove_file(&canon_path)
        .map_err(|e| format!("删除会话文件失败 {}: {e}", canon_path.display()))?;

    if let Some(parent) = canon_path.parent()
        && parent != canon_root
        && parent.starts_with(&canon_root)
    {
        let _ = fs::remove_dir(parent);
    }
    Ok(())
}

/// Permanently delete a pi `.jsonl` session file inside the pi session root.
#[tauri::command]
pub fn pi_delete_session(path: String) -> Result<(), String> {
    let root = session_root().ok_or_else(|| "无法定位 Pi 会话目录（未找到主目录）".to_string())?;
    delete_session_in_root(&root, &path)
}

fn effective_limit(limit: Option<usize>) -> usize {
    limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT)
}

#[derive(Clone, Copy)]
struct FileFacts {
    size: u64,
    modified_ms: Option<u64>,
}

fn file_facts(path: &Path) -> Option<FileFacts> {
    let metadata = fs::metadata(path).ok()?;
    Some(FileFacts {
        size: metadata.len(),
        modified_ms: metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|age| age.as_millis() as u64),
    })
}

fn session_root() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("PI_CODING_AGENT_SESSION_DIR")
        && !dir.to_string_lossy().trim().is_empty()
    {
        return Some(PathBuf::from(dir));
    }
    home_dir().map(|home| home.join(".pi").join("agent").join("sessions"))
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
}

/// Depth-first walk; directory levels are walked in place and unreadable
/// subdirectories are ignored. Symlinked directories are not followed.
fn collect_session_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if file_type.is_dir() {
                stack.push(path);
            } else if file_type.is_file() && path.extension().is_some_and(|ext| ext == "jsonl") {
                files.push(path);
            }
        }
    }
    files
}

struct SessionHeader {
    id: String,
    cwd: String,
    parent_session: Option<String>,
    timestamp: Option<String>,
}

fn parse_session_header(text: &str) -> Option<SessionHeader> {
    let value: Value = serde_json::from_str(text).ok()?;
    if value.get("type").and_then(Value::as_str) != Some("session") {
        return None;
    }
    let id = value
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())?
        .to_string();
    let cwd = value
        .get("cwd")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let parent_session = value
        .get("parentSession")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|parent| !parent.is_empty())
        .map(str::to_string);
    let timestamp = value
        .get("timestamp")
        .and_then(Value::as_str)
        .map(str::to_string);
    Some(SessionHeader {
        id,
        cwd,
        parent_session,
        timestamp,
    })
}

fn read_session_file(path: &Path, facts: Option<FileFacts>) -> Option<PiSessionSummary> {
    if facts.is_some_and(|facts| facts.size > MAX_SESSION_FILE_BYTES) {
        return None;
    }
    let modified_ms = facts.and_then(|facts| facts.modified_ms);

    let file = File::open(path).ok()?;
    // When the caller could not stat the file, enforce the size cap here.
    if facts.is_none()
        && let Ok(meta) = file.metadata()
        && meta.len() > MAX_SESSION_FILE_BYTES
    {
        return None;
    }
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut buf: Vec<u8> = Vec::with_capacity(1024);

    let header = loop {
        match next_line(&mut reader, &mut buf) {
            Line::Text(text) => break parse_session_header(text)?,
            Line::Blank => continue,
            Line::Eof | Line::Unreadable | Line::IoError => return None,
        }
    };

    let mut message_count = 0usize;
    let mut name: Option<String> = None;
    let mut first_user_text: Option<String> = None;

    loop {
        match next_line(&mut reader, &mut buf) {
            Line::Text(text) => {
                // Most entries (model changes, tool calls, thinking levels) are
                // irrelevant; a substring test avoids parsing them.
                if !text.contains("message") && !text.contains("session_info") {
                    continue;
                }
                let Ok(value) = serde_json::from_str::<Value>(text) else {
                    continue;
                };
                match value.get("type").and_then(Value::as_str) {
                    Some("message") => {
                        message_count += 1;
                        if first_user_text.is_none() {
                            let message = value.get("message");
                            if message
                                .and_then(|msg| msg.get("role"))
                                .and_then(Value::as_str)
                                == Some("user")
                            {
                                first_user_text = message.and_then(extract_text);
                            }
                        }
                    }
                    Some("session_info") => {
                        if let Some(candidate) = value.get("name").and_then(Value::as_str) {
                            let candidate = candidate.trim();
                            if !candidate.is_empty() {
                                name = Some(candidate.to_string());
                            }
                        }
                    }
                    _ => {}
                }
            }
            Line::Blank => continue,
            Line::Eof => break,
            Line::Unreadable => continue,
            Line::IoError => break,
        }
    }

    Some(PiSessionSummary {
        path: path.to_string_lossy().into_owned(),
        session_id: header.id,
        cwd: header.cwd,
        name,
        first_user_text: first_user_text.unwrap_or_default(),
        updated_at: modified_ms
            .or_else(|| header.timestamp.as_deref().and_then(parse_rfc3339_millis))
            .unwrap_or(0),
        message_count,
        parent_session: header.parent_session,
    })
}

/// Extract plain text from a `message` value. Only `text` blocks count, so
/// thinking and tool blocks never leak into the preview.
fn extract_text(message: &Value) -> Option<String> {
    let text = match message.get("content") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(blocks)) => {
            let mut joined = String::new();
            for block in blocks {
                if block.get("type").and_then(Value::as_str) != Some("text") {
                    continue;
                }
                let Some(piece) = block.get("text").and_then(Value::as_str) else {
                    continue;
                };
                if piece.trim().is_empty() {
                    continue;
                }
                if !joined.is_empty() {
                    joined.push('\n');
                }
                joined.push_str(piece);
            }
            joined
        }
        _ => return None,
    };
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

enum Line<'a> {
    Text(&'a str),
    Blank,
    Eof,
    /// Invalid UTF-8: skipped per line.
    Unreadable,
    /// Read failure: the rest of the file is abandoned.
    IoError,
}

fn next_line<'a>(reader: &mut BufReader<File>, buf: &'a mut Vec<u8>) -> Line<'a> {
    buf.clear();
    match reader.read_until(b'\n', buf) {
        Ok(0) => Line::Eof,
        Ok(_) => {
            while matches!(buf.last(), Some(b'\n') | Some(b'\r')) {
                buf.pop();
            }
            match std::str::from_utf8(buf) {
                Ok(text) if text.trim().is_empty() => Line::Blank,
                Ok(text) => Line::Text(text.trim()),
                Err(_) => Line::Unreadable,
            }
        }
        Err(_) => Line::IoError,
    }
}

/// Minimal RFC 3339 parser for session header timestamps (`...Z`). Only used
/// when the file mtime is unavailable, hence no timezone-offset support.
fn parse_rfc3339_millis(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    if bytes.len() < 20 || bytes[4] != b'-' || bytes[7] != b'-' || bytes[10] != b'T' {
        return None;
    }
    if bytes[13] != b':' || bytes[16] != b':' {
        return None;
    }
    let field = |range: std::ops::Range<usize>| -> Option<i64> {
        let raw = std::str::from_utf8(bytes.get(range)?).ok()?;
        if !raw.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        raw.parse().ok()
    };
    let (year, month, day) = (field(0..4)?, field(5..7)?, field(8..10)?);
    let (hour, minute, second) = (field(11..13)?, field(14..16)?, field(17..19)?);
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => return None,
    };
    if !(1..=max_day).contains(&day) || hour > 23 || minute > 59 {
        return None;
    }
    if second > 60 {
        return None;
    }
    let millis = if bytes.len() > 20 && bytes[19] == b'.' {
        let digits: String = text[20..]
            .chars()
            .take_while(char::is_ascii_digit)
            .take(3)
            .collect();
        if digits.len() < 3 {
            let mut padded = digits.clone();
            padded.push_str(&"0".repeat(3 - digits.len()));
            padded.parse().ok()?
        } else {
            digits.parse().ok()?
        }
    } else {
        0
    };
    let days = days_from_civil(year, month, day);
    if days < 0 {
        return None;
    }
    let seconds = days * 86_400 + hour * 3_600 + minute * 60 + second;
    u64::try_from(seconds)
        .ok()?
        .checked_mul(1_000)?
        .checked_add(millis)
}

fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// Days since 1970-01-01 for a proleptic Gregorian date (Howard Hinnant's
/// `days_from_civil`).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_header_timestamp() {
        assert_eq!(
            parse_rfc3339_millis("2026-08-30T03:31:27.910Z"),
            Some(1_788_060_687_910)
        );
        assert_eq!(
            parse_rfc3339_millis("2026-08-30T03:31:27Z"),
            Some(1_788_060_687_000)
        );
        assert_eq!(parse_rfc3339_millis("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_rfc3339_millis("2024-02-29T23:59:59.5Z"),
            Some(1_709_251_199_500)
        );
        assert_eq!(parse_rfc3339_millis("2024-02-30T00:00:00Z"), None);
        assert_eq!(parse_rfc3339_millis("2026-08-30 03:31:27.910Z"), None);
        assert_eq!(parse_rfc3339_millis("not a timestamp"), None);
    }

    #[test]
    fn extracts_only_text_blocks() {
        assert_eq!(
            extract_text(&json!({"content": "  hello  "})),
            Some("hello".into())
        );
        assert_eq!(
            extract_text(&json!({
                "content": [
                    {"type": "thinking", "thinking": "secret"},
                    {"type": "text", "text": "first"},
                    {"type": "toolCall", "name": "bash"},
                    {"type": "text", "text": "second"}
                ]
            })),
            Some("first\nsecond".into())
        );
        assert_eq!(extract_text(&json!({"content": []})), None);
        assert_eq!(
            extract_text(&json!({"content": [{"type": "toolCall"}]})),
            None
        );
        assert_eq!(extract_text(&json!({})), None);
    }

    #[test]
    fn header_requires_session_type_and_id() {
        let header = parse_session_header(
            r#"{"type":"session","id":"abc","cwd":"/tmp/x","timestamp":"2026-01-01T00:00:00Z"}"#,
        )
        .expect("valid header");
        assert_eq!(header.id, "abc");
        assert_eq!(header.cwd, "/tmp/x");
        assert!(header.parent_session.is_none());

        assert!(parse_session_header(r#"{"type":"message","id":"abc"}"#).is_none());
        assert!(parse_session_header(r#"{"type":"session","id":"  "}"#).is_none());
        assert!(parse_session_header("not json").is_none());
    }

    #[test]
    fn limit_defaults_and_clamps() {
        assert_eq!(effective_limit(None), 40);
        assert_eq!(effective_limit(Some(0)), 1);
        assert_eq!(effective_limit(Some(7)), 7);
        assert_eq!(effective_limit(Some(5_000)), 200);
    }

    #[test]
    fn deletes_session_jsonl_and_empty_parent_but_rejects_outside_paths() {
        let base =
            std::env::temp_dir().join(format!("mina-pi-sessions-del-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("sessions");
        let project_dir = root.join("--tmp-proj--");
        fs::create_dir_all(&project_dir).unwrap();
        let session_file = project_dir.join("2026-12-14_abc.jsonl");
        fs::write(&session_file, "{}\n").unwrap();

        let outside = base.join("outside.jsonl");
        fs::write(&outside, "{}\n").unwrap();

        let non_jsonl = project_dir.join("notes.txt");
        fs::write(&non_jsonl, "keep").unwrap();

        assert!(delete_session_in_root(&root, outside.to_str().unwrap()).is_err());
        assert!(outside.exists());

        assert!(delete_session_in_root(&root, non_jsonl.to_str().unwrap()).is_err());
        assert!(non_jsonl.exists());
        fs::remove_file(&non_jsonl).unwrap();

        delete_session_in_root(&root, session_file.to_str().unwrap()).unwrap();
        assert!(!session_file.exists());
        assert!(!project_dir.exists());

        let _ = fs::remove_dir_all(&base);
    }
}
