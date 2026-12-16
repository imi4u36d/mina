// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

//! Formatting shared by the status summary and the `top` dashboard.
//!
//! Terminal lines carry ANSI colour, so width has to ignore escape sequences
//! and count wide glyphs as two columns.

use unicode_width::UnicodeWidthChar;

pub const RESET: &str = "\x1b[0m";
pub const BOLD: &str = "\x1b[1m";
pub const DIM: &str = "\x1b[38;5;244m";
pub const ACCENT: &str = "\x1b[38;5;209m";
pub const GOOD: &str = "\x1b[38;5;114m";
pub const WARN: &str = "\x1b[38;5;221m";
pub const BAD: &str = "\x1b[38;5;203m";
pub const INK: &str = "\x1b[38;5;252m";

#[derive(Clone, Copy, PartialEq)]
enum Escape {
    None,
    /// Saw ESC; the next byte decides whether this is CSI or a two-byte escape.
    Start,
    /// Inside `ESC [ …`; ends at the first byte in 0x40..=0x7E.
    Csi,
}

/// Columns a line occupies on screen, skipping SGR/CSI escape sequences.
pub fn visible_width(text: &str) -> usize {
    let mut width = 0;
    let mut escape = Escape::None;
    for ch in text.chars() {
        match escape {
            Escape::Start => {
                escape = if ch == '[' { Escape::Csi } else { Escape::None };
                continue;
            }
            Escape::Csi => {
                if ('@'..='~').contains(&ch) {
                    escape = Escape::None;
                }
                continue;
            }
            Escape::None => {}
        }
        if ch == '\x1b' {
            escape = Escape::Start;
            continue;
        }
        width += ch.width().unwrap_or(0);
    }
    width
}

/// Cut a coloured line to `width` columns, keeping escape sequences intact.
pub fn truncate(text: &str, width: usize) -> String {
    let mut out = String::with_capacity(text.len());
    let mut used = 0;
    let mut escape = Escape::None;
    for ch in text.chars() {
        match escape {
            Escape::Start => {
                out.push(ch);
                escape = if ch == '[' { Escape::Csi } else { Escape::None };
                continue;
            }
            Escape::Csi => {
                out.push(ch);
                if ('@'..='~').contains(&ch) {
                    escape = Escape::None;
                }
                continue;
            }
            Escape::None => {}
        }
        if ch == '\x1b' {
            escape = Escape::Start;
            out.push(ch);
            continue;
        }
        let cell = ch.width().unwrap_or(0);
        if used + cell > width {
            break;
        }
        used += cell;
        out.push(ch);
    }
    if visible_width(&out) < visible_width(text) {
        out.push_str(RESET);
    }
    out
}

/// Exactly `width` columns: truncate, then pad with spaces.
pub fn fit(text: &str, width: usize) -> String {
    let mut out = truncate(text, width);
    let used = visible_width(&out);
    if used < width {
        out.push_str(&" ".repeat(width - used));
    }
    out
}

/// Left label, right note, padded to the terminal width.
pub fn justify(left: &str, right: &str, width: usize) -> String {
    let left_width = visible_width(left);
    let right_width = visible_width(right);
    if left_width + right_width + 1 > width {
        return fit(left, width);
    }
    format!(
        "{left}{}{right}",
        " ".repeat(width - left_width - right_width)
    )
}

/// 12.3K / 692.8M / 1.4B, matching the app's `Format.tokens`.
pub fn tokens(value: f64) -> String {
    if !value.is_finite() || value <= 0.0 {
        return "0".into();
    }
    let units = ["", "K", "M", "B"];
    let mut size = value;
    let mut index = 0;
    while size >= 999.95 && index < units.len() - 1 {
        size /= 1000.0;
        index += 1;
    }
    if index == 0 {
        format!("{:.0}", size)
    } else {
        format!("{size:.1}{}", units[index])
    }
}

/// Whole-number context windows: 131072 → 131K.
pub fn tokens_short(value: u64) -> String {
    if value == 0 {
        return "—".into();
    }
    let units = ["", "K", "M", "B"];
    let mut size = value as f64;
    let mut index = 0;
    while size >= 999.5 && index < units.len() - 1 {
        size /= 1000.0;
        index += 1;
    }
    format!("{:.0}{}", size, units[index])
}

pub fn rate(value: Option<f64>) -> String {
    match value {
        Some(value) if value.is_finite() && value > 0.0 => {
            if value >= 10000.0 {
                format!("{:.0}K", value / 1000.0)
            } else if value >= 1000.0 {
                format!("{:.1}K", value / 1000.0)
            } else if value >= 100.0 {
                format!("{value:.0}")
            } else if value >= 10.0 {
                format!("{value:.1}")
            } else {
                format!("{value:.2}")
            }
        }
        _ => "—".into(),
    }
}

pub fn memory(bytes: Option<u64>) -> String {
    match bytes {
        Some(bytes) if bytes > 0 => {
            let gib = bytes as f64 / 1024.0 / 1024.0 / 1024.0;
            if gib >= 1.0 {
                format!("{gib:.1} GB")
            } else {
                format!("{:.0} MB", bytes as f64 / 1024.0 / 1024.0)
            }
        }
        _ => "—".into(),
    }
}

pub fn duration(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return "—".into();
    }
    if seconds < 1.0 {
        format!("{:.0}ms", seconds * 1000.0)
    } else if seconds < 60.0 {
        format!("{seconds:.1}s")
    } else {
        let total = seconds.round() as u64;
        format!("{}m{:02}s", total / 60, total % 60)
    }
}

pub fn uptime(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return "—".into();
    }
    if seconds < 60.0 {
        format!("{:.0}s", seconds)
    } else if seconds < 3600.0 {
        format!("{:.0}m", seconds / 60.0)
    } else {
        format!("{:.0}h{:.0}m", seconds / 3600.0, (seconds % 3600.0) / 60.0)
    }
}

pub fn percent(fraction: Option<f64>) -> String {
    match fraction {
        Some(value) if value.is_finite() => format!("{:.0}%", (value * 100.0).clamp(0.0, 999.0)),
        _ => "—".into(),
    }
}

fn local_tm(unix: f64) -> libc::tm {
    let stamp = unix.max(0.0) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        libc::localtime_r(&stamp, &mut tm);
    }
    tm
}

/// Local wall clock, `HH:MM`.
pub fn clock(unix: f64) -> String {
    let tm = local_tm(unix);
    format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
}

/// Local date key, `YYYY-MM-DD`, used by the usage summary.
pub fn date_key(unix: f64) -> String {
    let tm = local_tm(unix);
    format!(
        "{:04}-{:02}-{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday
    )
}

const SPARK: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

/// Meter samples → a one-row waveform, oldest on the left.
pub fn sparkline(values: &[f64], width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let start = values.len().saturating_sub(width);
    let window = &values[start..];
    let max = window
        .iter()
        .copied()
        .filter(|value| value.is_finite())
        .fold(0.0_f64, f64::max);
    let mut out = String::new();
    for index in 0..width {
        let value = if index < width - window.len() {
            0.0
        } else {
            window[index - (width - window.len())]
        };
        let level = if max <= 0.0 || !value.is_finite() || value <= 0.0 {
            0
        } else {
            ((value / max * (SPARK.len() - 1) as f64).round() as usize).min(SPARK.len() - 1)
        };
        out.push(SPARK[level]);
    }
    out
}

/// Solid bar for a 0..1 fraction.
pub fn bar(fraction: f64, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let filled = (fraction.clamp(0.0, 1.0) * width as f64).round() as usize;
    let filled = filled.min(width);
    format!("{}{}", "█".repeat(filled), "░".repeat(width - filled))
}

/// The last path component of a repo id, with any `:variant` suffix removed.
pub fn short_model(model: &str) -> String {
    let base = model.split(':').next().unwrap_or(model);
    let short = base.rsplit('/').next().unwrap_or(base);
    if short.is_empty() {
        model.to_string()
    } else {
        short.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_ignores_colour_and_counts_wide_glyphs() {
        assert_eq!(visible_width(&format!("{ACCENT}引擎{RESET}")), 4);
        assert_eq!(visible_width("abc"), 3);
    }

    #[test]
    fn fit_fills_exactly() {
        let line = fit(&format!("{GOOD}好{RESET}"), 6);
        assert_eq!(visible_width(&line), 6);
        assert!(line.ends_with("    "));
    }

    #[test]
    fn tokens_round_like_the_app() {
        assert_eq!(tokens(0.0), "0");
        assert_eq!(tokens(999.0), "999");
        assert_eq!(tokens(12800.0), "12.8K");
        assert_eq!(tokens(3_400_000.0), "3.4M");
        assert_eq!(tokens_short(131072), "131K");
    }

    #[test]
    fn sparkline_keeps_one_row() {
        let line = sparkline(&[0.0, 1.0, 2.0, 4.0], 6);
        assert_eq!(line.chars().count(), 6);
        assert!(line.ends_with('█'));
    }

    #[test]
    fn clock_and_date_are_local_strings() {
        assert_eq!(clock(0.0).len(), 5);
        assert_eq!(date_key(0.0).len(), 10);
    }
}
