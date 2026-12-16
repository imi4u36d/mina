// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::path::PathBuf;

use serde::Serialize;

use crate::paths::Paths;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogLine {
    pub seq: u64,
    pub at: f64,
    pub source: String,
    pub level: String,
    pub text: String,
}

#[derive(Debug)]
pub struct LogStore {
    pub lines: VecDeque<LogLine>,
    seq: u64,
    files: HashMap<String, PathBuf>,
    directory: PathBuf,
}

impl LogStore {
    pub fn new(paths: &Paths) -> Self {
        let mut files = HashMap::new();
        for id in crate::engine::catalog_ids() {
            files.insert(id.to_string(), paths.log_file(id));
        }
        files.insert("gateway".into(), paths.logs.join("gateway.log"));
        files.insert("control".into(), paths.logs.join("control.log"));
        files.insert("app".into(), paths.logs.join("desktop.log"));

        let mut store = Self {
            lines: VecDeque::with_capacity(1024),
            seq: 0,
            files,
            directory: paths.logs.clone(),
        };
        for source in ["app", "gateway", "splash", "omlx", "mtplx", "mlx-serve"] {
            store.load_tail(source, 120);
        }
        store
    }

    pub fn push(&mut self, source: &str, level: &str, text: &str) -> Option<LogLine> {
        let text = text.trim_end_matches(['\r', '\n']);
        if text.is_empty() {
            return None;
        }
        self.seq += 1;
        let line = LogLine {
            seq: self.seq,
            at: now_seconds(),
            source: source.to_string(),
            level: level.to_string(),
            text: text.to_string(),
        };
        self.lines.push_back(line.clone());
        while self.lines.len() > 4000 {
            self.lines.pop_front();
        }
        self.append(source, &line);
        Some(line)
    }

    /// Engine output does not carry a level field; classify the line the way the
    /// native log page did so the filter is useful without engine-specific code.
    pub fn push_engine_line(&mut self, source: &str, text: &str) -> Option<LogLine> {
        let lower = text.to_ascii_lowercase();
        let level = if lower.contains("traceback")
            || lower.contains("error")
            || lower.contains("exception")
            || lower.contains("failed")
        {
            "error"
        } else if lower.contains("warn") {
            "warning"
        } else if lower.starts_with("debug") || lower.contains("debug:") {
            "debug"
        } else {
            "info"
        };
        self.push(source, level, text)
    }

    pub fn clear(&mut self, source: Option<&str>) {
        match source {
            Some(source) => {
                self.lines.retain(|line| line.source != source);
                if let Some(path) = self.files.get(source) {
                    let _ = std::fs::write(path, b"");
                }
            }
            None => {
                self.lines.clear();
                for path in self.files.values() {
                    let _ = std::fs::write(path, b"");
                }
            }
        }
    }

    fn append(&self, source: &str, line: &LogLine) {
        let Some(path) = self.files.get(source) else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let stamp = chrono::DateTime::from_timestamp(line.at as i64, 0)
            .map(|date| date.format("%Y-%m-%d %H:%M:%S").to_string())
            .unwrap_or_default();
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(file, "{stamp} [{}] {}", line.level, line.text);
        }
    }

    fn load_tail(&mut self, source: &str, limit: usize) {
        let Some(path) = self.files.get(source) else {
            return;
        };
        let Ok(text) = std::fs::read_to_string(path) else {
            return;
        };
        let tail: Vec<&str> = text.lines().rev().take(limit).collect();
        let parsed = tail.into_iter().rev().peekable();
        for row in parsed {
            self.seq += 1;
            let (at, level, body) = parse_stored_line(row);
            self.lines.push_back(LogLine {
                seq: self.seq,
                at,
                source: source.to_string(),
                level,
                text: body,
            });
        }
        let _ = &self.directory;
    }
}

fn parse_stored_line(row: &str) -> (f64, String, String) {
    // `<date> <time> [level] body`; tolerate older files with no prefix.
    let bytes = row.as_bytes();
    if row.len() > 20 && bytes.get(4) == Some(&b'-') && bytes.get(10) == Some(&b' ') {
        let stamp = &row[..19];
        if let Ok(date) = chrono::NaiveDateTime::parse_from_str(stamp, "%Y-%m-%d %H:%M:%S") {
            let at = date.and_utc().timestamp() as f64;
            if let Some(rest) = row[20..].strip_prefix('[') {
                if let Some(end) = rest.find(']') {
                    return (
                        at,
                        rest[..end].to_string(),
                        rest[end + 1..].trim_start().to_string(),
                    );
                }
            }
            return (at, "info".into(), row[20..].to_string());
        }
    }
    (now_seconds(), "info".into(), row.to_string())
}

pub fn now_seconds() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_secs_f64())
        .unwrap_or_default()
}
