// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

//! `mina top`: the overview page as a live terminal dashboard.
//!
//! One worker thread polls `/v1/status` and `/v1/metrics` at the same one
//! second cadence as the app's overview; the UI thread only draws the latest
//! snapshot and handles keys, so a slow request never blocks input.

use std::io::{self, Write};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::control::Client;
use crate::format::{
    bar, clock, date_key, duration, fit, justify, memory, percent, rate, short_model, sparkline,
    tokens, tokens_short, truncate, uptime, visible_width, ACCENT, BAD, BOLD, DIM, GOOD, INK,
    RESET, WARN,
};

pub struct Snapshot {
    pub status: Option<Value>,
    pub metrics: Option<Value>,
    pub status_error: Option<String>,
    pub metrics_error: Option<String>,
    pub endpoint: String,
    pub fetched_at: f64,
}

pub fn run(once: bool) -> Result<(), String> {
    if once {
        let snapshot = fetch();
        let (width, height) = terminal_size();
        let mut out = io::stdout().lock();
        for line in render(&snapshot, width, height, now_secs()) {
            writeln!(out, "{line}").map_err(|error| error.to_string())?;
        }
        return Ok(());
    }
    if !is_tty() {
        return Err("top 需要交互式终端；脚本或日志里请用 `mina top --once`。".into());
    }

    let (tx, rx) = mpsc::channel();
    thread::spawn(move || loop {
        if tx.send(fetch()).is_err() {
            return;
        }
        thread::sleep(Duration::from_secs(1));
    });

    let raw = RawMode::enter()?;
    let screen = Screen::enter();
    let result = event_loop(rx);
    drop(screen);
    drop(raw);
    result
}

fn event_loop(rx: Receiver<Snapshot>) -> Result<(), String> {
    let mut snapshot = fetch();
    let mut last_size = (0_usize, 0_usize);
    let mut last_draw = Instant::now() - Duration::from_secs(10);
    loop {
        while let Ok(next) = rx.try_recv() {
            snapshot = next;
            last_draw = Instant::now() - Duration::from_secs(10);
        }
        let size = terminal_size();
        if size != last_size || last_draw.elapsed() >= Duration::from_secs(1) {
            draw(&snapshot, size)?;
            last_size = size;
            last_draw = Instant::now();
        }
        match read_key(100) {
            Some(b'q' | b'Q' | 3) => return Ok(()),
            Some(b'r' | b'R') => {
                snapshot = fetch();
                last_draw = Instant::now() - Duration::from_secs(10);
            }
            _ => {}
        }
    }
}

pub fn fetch() -> Snapshot {
    let mut snapshot = Snapshot {
        status: None,
        metrics: None,
        status_error: None,
        metrics_error: None,
        endpoint: String::new(),
        fetched_at: now_secs(),
    };
    let client = match Client::discover() {
        Ok(client) => client,
        Err(error) => {
            snapshot.status_error = Some(error);
            return snapshot;
        }
    };
    snapshot.endpoint = client.base_url().to_string();
    match client.get("/v1/status") {
        Ok(value) => snapshot.status = Some(value),
        Err(error) => snapshot.status_error = Some(error.to_string()),
    }
    match client.get("/v1/metrics") {
        Ok(value) => snapshot.metrics = Some(value),
        Err(error) => snapshot.metrics_error = Some(error.to_string()),
    }
    snapshot
}

fn draw(snapshot: &Snapshot, (width, height): (usize, usize)) -> Result<(), String> {
    let lines = render(snapshot, width, height, now_secs());
    let mut out = io::stdout().lock();
    write!(out, "\x1b[H").map_err(|error| error.to_string())?;
    for (index, line) in lines.iter().enumerate() {
        if index + 1 == lines.len() {
            write!(out, "{line}\x1b[K").map_err(|error| error.to_string())?;
        } else {
            write!(out, "{line}\x1b[K\r\n").map_err(|error| error.to_string())?;
        }
    }
    out.flush().map_err(|error| error.to_string())
}

pub fn render(snapshot: &Snapshot, width: usize, height: usize, now: f64) -> Vec<String> {
    let width = width.max(40);
    let height = height.max(6);
    let mut lines: Vec<String> = Vec::with_capacity(height);

    let status = snapshot.status.as_ref();
    let metrics = snapshot.metrics.as_ref();

    let app = status.and_then(|status| status.get("app"));
    let version = app
        .and_then(|app| text(app, "version"))
        .unwrap_or(env!("CARGO_PKG_VERSION"));
    let pid = app.and_then(|app| number(app, "pid"));
    let app_uptime = app.and_then(|app| number(app, "uptimeSeconds"));
    let gateway = status.and_then(|status| status.get("gateway"));
    let gateway_running = gateway
        .and_then(|gateway| gateway.get("running"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let gateway_port = gateway.and_then(|gateway| number(gateway, "port"));

    let left = format!(
        "{ACCENT}{BOLD}MINA{RESET} {version}  {DIM}pid{}  up {}{RESET}",
        pid.map(|pid| format!(" {pid}")).unwrap_or_default(),
        app_uptime.map(uptime).unwrap_or_else(|| "—".into())
    );
    let right = if gateway_running {
        format!(
            "{GOOD}● 网关 {}{RESET}",
            gateway_port
                .map(|port| format!(":{port}"))
                .unwrap_or_default()
        )
    } else {
        format!("{DIM}○ 网关停止{RESET}")
    };
    lines.push(justify(&left, &right, width));
    lines.push(rule(width));

    if let Some(error) = &snapshot.status_error {
        lines.push(format!(
            "{BAD}无法连接 MINA{RESET} {DIM}{}{RESET}",
            truncate(error, width.saturating_sub(16))
        ));
        lines.push(rule(width));
        lines.push(format!(
            "{DIM}先打开 MINA 应用；控制接口凭据在 {}。{RESET}",
            crate::control::support_dir().join("control.json").display()
        ));
        return finish(
            lines,
            width,
            height,
            &snapshot.endpoint,
            snapshot.fetched_at,
        );
    }

    let engine = pick_engine(status);
    let runtime = engine.and_then(|engine| engine.get("runtime"));
    let throughput = runtime.and_then(|runtime| runtime.get("throughput"));

    // Engine summary.
    if let Some(engine) = engine {
        let name = text(engine, "name").unwrap_or("—");
        let engine_version = text(engine, "version").unwrap_or("");
        let state = text(engine, "state").unwrap_or("stopped");
        let stage = text(engine, "stage").unwrap_or(state);
        let running = !matches!(state, "stopped" | "failed");
        let model = text(engine, "model").unwrap_or("");
        let port = number(engine, "port");
        let engine_pid = number(engine, "pid");
        let engine_uptime = number(engine, "uptimeSeconds").unwrap_or(0.0);
        let state_colour = if running {
            if matches!(state, "ready") {
                GOOD
            } else {
                WARN
            }
        } else {
            DIM
        };
        let mut line = format!(
            "{DIM}引擎{RESET} {BOLD}{name}{RESET} {DIM}{engine_version}{RESET}  {state_colour}{stage}{RESET}"
        );
        if !model.is_empty() {
            line.push_str(&format!(
                "  {INK}{}{RESET}",
                truncate(&short_model(model), 34)
            ));
        }
        if let Some(port) = port {
            line.push_str(&format!("  {DIM}port {port}{RESET}"));
        }
        if let Some(engine_pid) = engine_pid {
            line.push_str(&format!("  {DIM}pid {engine_pid}{RESET}"));
        }
        if running {
            line.push_str(&format!("  {DIM}up {}{RESET}", uptime(engine_uptime)));
        }
        lines.push(fit(&line, width));
    } else {
        lines.push(format!("{DIM}引擎 未安装{RESET}"));
    }

    // Context, memory, KV cache.
    let context_tokens = runtime
        .and_then(|runtime| number(runtime, "contextTokens"))
        .unwrap_or(0.0);
    let context_window = runtime
        .and_then(|runtime| number(runtime, "contextWindow"))
        .unwrap_or(0.0);
    let engine_memory = runtime
        .and_then(|runtime| number(runtime, "memoryBytes"))
        .map(|bytes| bytes as u64);
    let cache_rate = runtime.and_then(|runtime| number(runtime, "cacheHitRate"));
    let system_used = status
        .and_then(|status| status.get("systemMemory"))
        .and_then(|memory| number(memory, "usedBytes"))
        .map(|bytes| bytes as u64);
    let system_total = status
        .and_then(|status| status.get("systemMemory"))
        .and_then(|memory| number(memory, "totalBytes"))
        .map(|bytes| bytes as u64);

    let context_share = if context_window > 0.0 {
        Some((context_tokens / context_window).clamp(0.0, 1.0))
    } else {
        None
    };
    let mut line = format!(
        "{DIM}上下文{RESET} {INK}{}{RESET}/{DIM}{}{RESET}  {}  {}{RESET}",
        tokens(context_tokens),
        tokens_short(context_window as u64),
        context_share
            .map(|share| format!("{ACCENT}{}{RESET}", bar(share, 10)))
            .unwrap_or_else(|| format!("{DIM}{}{RESET}", bar(0.0, 10))),
        percent(context_share)
    );
    if system_total.unwrap_or(0) > 0 {
        let share = system_used.unwrap_or(0) as f64 / system_total.unwrap_or(1) as f64;
        line.push_str(&format!(
            "  {DIM}内存{RESET} {INK}{}{RESET}/{DIM}{}{RESET} {}",
            memory(system_used),
            memory(system_total),
            percent(Some(share))
        ));
    } else if engine_memory.is_some() {
        line.push_str(&format!("  {DIM}内存{RESET} {}", memory(engine_memory)));
    }
    if let Some(cache_rate) = cache_rate {
        line.push_str(&format!(
            "  {DIM}KV 命中{RESET} {}",
            percent(Some(cache_rate))
        ));
    }
    lines.push(fit(&line, width));

    lines.push(String::new());

    // Live prefill/decode rates.
    let live_decode = throughput
        .and_then(|throughput| number(throughput, "liveDecodeTps"))
        .or_else(|| metrics.and_then(|metrics| number(metrics, "liveTps")));
    let live_prefill = throughput.and_then(|throughput| number(throughput, "livePrefillTps"));
    let last_prefill = throughput.and_then(|throughput| number(throughput, "lastPrefillTps"));
    let active = metrics
        .and_then(|metrics| metrics.get("active"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let samples: Vec<f64> = metrics
        .and_then(|metrics| metrics.get("samples"))
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|row| row.get("tps").and_then(Value::as_f64))
                .collect()
        })
        .unwrap_or_default();

    let prefill_row = active.iter().find(|row| is_prefill(row));
    let prefill_rate = if prefill_row.is_some() {
        live_prefill.or_else(|| prefill_row.and_then(|row| number(row, "tps")))
    } else {
        last_prefill
    };
    let (processed, total) = prefill_row
        .map(|row| {
            (
                number(row, "promptProcessed").unwrap_or(0.0),
                number(row, "promptTokens").unwrap_or(0.0),
            )
        })
        .unwrap_or((0.0, 0.0));
    let prefill_share = if total > 0.0 {
        Some((processed / total).clamp(0.0, 1.0))
    } else {
        None
    };

    let spark_width = width.saturating_sub(46).clamp(8, 48);
    lines.push(fit(
        &format!(
            "{DIM}预填充{RESET} {ACCENT}{:>9}{RESET} {DIM}tok/s{RESET}  {}  {}  {DIM}{}/{}{RESET}",
            rate(prefill_rate),
            if prefill_row.is_some() {
                format!("{ACCENT}{}{RESET}", bar(prefill_share.unwrap_or(0.0), 12))
            } else {
                format!("{DIM}{}{RESET}", bar(0.0, 12))
            },
            percent(prefill_share),
            if prefill_row.is_some() {
                tokens(processed)
            } else {
                "0".into()
            },
            if total > 0.0 {
                tokens(total)
            } else {
                "—".into()
            }
        ),
        width,
    ));
    lines.push(fit(
        &format!(
            "{DIM}解码{RESET}   {ACCENT}{:>9}{RESET} {DIM}tok/s{RESET}  {}{RESET}  {DIM}{} 个进行中{RESET}",
            rate(live_decode),
            sparkline(&samples, spark_width),
            active.len()
        ),
        width,
    ));

    if let Some(error) = &snapshot.metrics_error {
        lines.push(format!(
            "{WARN}指标接口不可用{RESET} {DIM}{}{RESET}",
            truncate(error, width.saturating_sub(16))
        ));
    }

    lines.push(String::new());

    // Active requests.
    lines.push(format!(
        "{BOLD}进行中{RESET} {DIM}({}){RESET}",
        active.len()
    ));
    if active.is_empty() {
        lines.push(format!("{DIM}  当前没有请求{RESET}"));
    } else {
        for row in active.iter().take(3) {
            lines.push(fit(&active_line(row), width));
        }
        if active.len() > 3 {
            lines.push(format!("{DIM}  …还有 {} 个{RESET}", active.len() - 3));
        }
    }

    lines.push(String::new());

    // Recent requests, with as many rows as the terminal has room for.
    let recent: Vec<&Value> = metrics
        .and_then(|metrics| metrics.get("recent"))
        .and_then(Value::as_array)
        .map(|rows| rows.iter().collect())
        .unwrap_or_default();
    let reserved = lines.len() + 1 /* title */ + 1 /* header */ + 1 /* blank */ + 1 /* usage */
        + 1 /* footer */;
    let room = height.saturating_sub(reserved);
    let recent_rows = room.min(recent.len());

    lines.push(format!(
        "{BOLD}最近请求{RESET} {DIM}({} 条记录，显示 {}){RESET}",
        recent.len(),
        recent_rows
    ));
    let columns = columns(width);
    lines.push(format!("{DIM}{}{RESET}", recent_header(&columns)));
    for row in recent.iter().take(recent_rows) {
        lines.push(fit(&recent_line(row, &columns), width));
    }

    lines.push(String::new());
    lines.push(usage_line(metrics, now));

    if let Some(downloads) = status
        .and_then(|status| status.get("downloads"))
        .and_then(Value::as_array)
        .filter(|rows| !rows.is_empty())
    {
        lines.push(fit(&download_line(downloads), width));
    }

    finish(
        lines,
        width,
        height,
        &snapshot.endpoint,
        snapshot.fetched_at,
    )
}

/// Pad or clip to exactly `height` lines, keeping the footer on the last line.
fn finish(
    mut lines: Vec<String>,
    width: usize,
    height: usize,
    endpoint: &str,
    fetched_at: f64,
) -> Vec<String> {
    let right = format!("{DIM}更新 {}  {}{RESET}", clock(fetched_at), endpoint);
    let footer = justify(
        &format!("{DIM}q 退出 · r 刷新 · 每秒刷新{RESET}"),
        &right,
        width,
    );
    if lines.len() + 1 > height {
        lines.truncate(height.saturating_sub(1));
    }
    while lines.len() + 1 < height {
        lines.push(String::new());
    }
    lines.push(footer);
    lines
}

fn rule(width: usize) -> String {
    format!("{DIM}{}{RESET}", "─".repeat(width))
}

fn pick_engine(status: Option<&Value>) -> Option<&Value> {
    let status = status?;
    if let Some(engine) = status.get("engine").filter(|value| !value.is_null()) {
        return Some(engine);
    }
    let rows = status.get("engines")?.as_array()?;
    let running = |row: &&Value| {
        row.get("state")
            .and_then(Value::as_str)
            .is_some_and(|state| !matches!(state, "stopped" | "failed"))
    };
    if let Some(row) = rows.iter().find(running) {
        return Some(row);
    }
    rows.iter()
        .find(|row| {
            row.get("isInstalled")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        })
        .or_else(|| rows.first())
}

fn is_prefill(row: &Value) -> bool {
    if row
        .get("firstTokenSeconds")
        .is_some_and(|value| !value.is_null())
    {
        return false;
    }
    match row.get("enginePhase").and_then(Value::as_str) {
        Some("decode") => false,
        Some("prefill") => true,
        _ => row.get("firstTokenSeconds").is_none_or(Value::is_null),
    }
}

fn active_line(row: &Value) -> String {
    let prefill = is_prefill(row);
    let phase = if prefill { "预填充" } else { "解码" };
    let model = text(row, "model").map(short_model).unwrap_or_default();
    let tps = number(row, "tps");
    let elapsed = number(row, "elapsed").unwrap_or(0.0);
    let counts = if prefill {
        format!(
            "{}/{}",
            tokens(number(row, "promptProcessed").unwrap_or(0.0)),
            tokens(number(row, "promptTokens").unwrap_or(0.0))
        )
    } else {
        format!("{} tok", tokens(number(row, "tokens").unwrap_or(0.0)))
    };
    format!(
        "  {accent}{phase}{RESET}  {INK}{model}{RESET}  {DIM}{counts}{RESET}  {ACCENT}{rate}{RESET} {DIM}tok/s{RESET}  {DIM}{elapsed}{RESET}",
        accent = if prefill { WARN } else { GOOD },
        model = truncate(&model, 30),
        rate = rate(tps),
        elapsed = duration(elapsed),
    )
}

const TIME_WIDTH: usize = 5;
const PROMPT_WIDTH: usize = 6;
const COMPLETION_WIDTH: usize = 6;
const RATE_WIDTH: usize = 7;
const DURATION_WIDTH: usize = 7;
const PROTOCOL_WIDTH: usize = 9;

struct Columns {
    model: usize,
    protocol: bool,
}

fn columns(width: usize) -> Columns {
    let protocol = width >= 80;
    // Six one-column separators between the seven columns.
    let fixed = TIME_WIDTH
        + PROMPT_WIDTH
        + COMPLETION_WIDTH
        + RATE_WIDTH
        + DURATION_WIDTH
        + if protocol { PROTOCOL_WIDTH } else { 0 }
        + 6;
    let model = width.saturating_sub(fixed).clamp(10, 42);
    Columns { model, protocol }
}

/// Pad to `width` display columns; format widths count chars, which is wrong
/// for the Chinese headers and any wide glyph in a model name.
fn cell(text: &str, width: usize, right: bool) -> String {
    let text = truncate(text, width);
    let pad = " ".repeat(width.saturating_sub(visible_width(&text)));
    if right {
        format!("{pad}{text}")
    } else {
        format!("{text}{pad}")
    }
}

fn recent_header(columns: &Columns) -> String {
    let mut header = cell("时间", TIME_WIDTH, false);
    header.push(' ');
    header.push_str(&cell("模型", columns.model, false));
    header.push(' ');
    header.push_str(&cell("prompt", PROMPT_WIDTH, true));
    header.push(' ');
    header.push_str(&cell("完成", COMPLETION_WIDTH, true));
    header.push(' ');
    header.push_str(&cell("速度", RATE_WIDTH, true));
    header.push(' ');
    header.push_str(&cell("耗时", DURATION_WIDTH, true));
    if columns.protocol {
        header.push(' ');
        header.push_str(&cell("协议", PROTOCOL_WIDTH, false));
    }
    header
}

fn recent_line(row: &Value, columns: &Columns) -> String {
    let at = number(row, "at").unwrap_or(0.0);
    let model = text(row, "model").map(short_model).unwrap_or_default();
    let prompt = number(row, "promptTokens").unwrap_or(0.0);
    let completion = number(row, "completionTokens").unwrap_or(0.0);
    let speed = number(row, "decodeTps");
    let elapsed = number(row, "durationMs").unwrap_or(0.0) / 1000.0;
    let protocol = text(row, "protocol").unwrap_or("");
    let has_error = row
        .get("error")
        .and_then(Value::as_str)
        .is_some_and(|error| !error.is_empty());
    let colour = if has_error { BAD } else { INK };
    let mut line = cell(&clock(at), TIME_WIDTH, false);
    line.push(' ');
    line.push_str(&format!(
        "{colour}{}{RESET}",
        cell(&model, columns.model, false)
    ));
    line.push(' ');
    line.push_str(&cell(&tokens(prompt), PROMPT_WIDTH, true));
    line.push(' ');
    line.push_str(&cell(&tokens(completion), COMPLETION_WIDTH, true));
    line.push(' ');
    line.push_str(&cell(&rate(speed), RATE_WIDTH, true));
    line.push(' ');
    line.push_str(&cell(&duration(elapsed), DURATION_WIDTH, true));
    if columns.protocol {
        line.push(' ');
        line.push_str(&cell(protocol, PROTOCOL_WIDTH, false));
    }
    line
}

fn usage_line(metrics: Option<&Value>, now: f64) -> String {
    let day = metrics
        .and_then(|metrics| metrics.get("usage"))
        .and_then(|usage| usage.get("days"))
        .and_then(|days| days.get(date_key(now)));
    match day {
        Some(day) => {
            let requests = number(day, "requests").unwrap_or(0.0);
            let prompt = number(day, "promptTokens").unwrap_or(0.0);
            let completion = number(day, "completionTokens").unwrap_or(0.0);
            format!(
                "{BOLD}今日{RESET} {INK}{}{RESET} 请求  {DIM}prompt{RESET} {}  {DIM}完成{RESET} {} tok",
                tokens(requests),
                tokens(prompt),
                tokens(completion)
            )
        }
        None => format!("{BOLD}今日{RESET} {DIM}还没有请求{RESET}"),
    }
}

fn download_line(downloads: &[Value]) -> String {
    let first = &downloads[0];
    let model = text(first, "model")
        .map(short_model)
        .unwrap_or_else(|| "—".into());
    let fraction = number(first, "fraction");
    let mut line = format!(
        "{BOLD}下载{RESET} {} 个任务  {DIM}{}{RESET} {}",
        downloads.len(),
        truncate(&model, 30),
        percent(fraction)
    );
    if downloads.len() > 1 {
        line.push_str(&format!("  {DIM}+{} 个{RESET}", downloads.len() - 1));
    }
    line
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
}

fn number(value: &Value, key: &str) -> Option<f64> {
    value.get(key).and_then(Value::as_f64)
}

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs_f64())
        .unwrap_or(0.0)
}

fn is_tty() -> bool {
    unsafe { libc::isatty(libc::STDIN_FILENO) == 1 }
}

fn terminal_size() -> (usize, usize) {
    let mut size: libc::winsize = unsafe { std::mem::zeroed() };
    let ok = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut size) == 0 };
    if ok && size.ws_col > 0 {
        (size.ws_col as usize, (size.ws_row as usize).max(6))
    } else {
        let width = std::env::var("COLUMNS")
            .ok()
            .and_then(|value| value.parse().ok())
            .filter(|width| *width >= 40)
            .unwrap_or(100);
        let height = std::env::var("LINES")
            .ok()
            .and_then(|value| value.parse().ok())
            .filter(|height| *height >= 6)
            .unwrap_or(34);
        (width, height)
    }
}

struct RawMode {
    original: libc::termios,
}

impl RawMode {
    fn enter() -> Result<Self, String> {
        unsafe {
            let mut original: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(libc::STDIN_FILENO, &mut original) != 0 {
                return Err(format!("读取终端模式失败：{}", io::Error::last_os_error()));
            }
            let mut raw = original;
            raw.c_lflag &= !(libc::ICANON | libc::ECHO | libc::ISIG | libc::IEXTEN);
            raw.c_iflag &= !(libc::IXON | libc::ICRNL);
            raw.c_cc[libc::VMIN] = 0;
            raw.c_cc[libc::VTIME] = 0;
            if libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &raw) != 0 {
                return Err(format!(
                    "设置终端原始模式失败：{}",
                    io::Error::last_os_error()
                ));
            }
            Ok(Self { original })
        }
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        unsafe {
            libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &self.original);
        }
    }
}

struct Screen;

impl Screen {
    fn enter() -> Self {
        let mut out = io::stdout().lock();
        let _ = write!(out, "\x1b[?1049h\x1b[?25l\x1b[2J");
        let _ = out.flush();
        Self
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let mut out = io::stdout().lock();
        let _ = write!(out, "\x1b[?25h\x1b[?1049l");
        let _ = out.flush();
    }
}

fn read_key(timeout_ms: i32) -> Option<u8> {
    unsafe {
        let mut poll: libc::pollfd = std::mem::zeroed();
        poll.fd = libc::STDIN_FILENO;
        poll.events = libc::POLLIN;
        let ready = libc::poll(&mut poll, 1, timeout_ms);
        if ready <= 0 {
            return None;
        }
        let mut byte = 0_u8;
        let read = libc::read(libc::STDIN_FILENO, (&mut byte as *mut u8).cast(), 1);
        if read == 1 {
            Some(byte)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::visible_width;
    use serde_json::json;

    fn fixture() -> Snapshot {
        Snapshot {
            status: Some(json!({
                "app": { "version": "2.2.2", "pid": 42, "uptimeSeconds": 3725 },
                "engine": {
                    "id": "splash", "name": "Splash", "version": "1.7.5",
                    "state": "ready", "stage": "decode", "model": "mlx-community/Qwen3-4B",
                    "port": 8080, "pid": 99, "uptimeSeconds": 600,
                    "runtime": {
                        "contextTokens": 12400, "contextWindow": 131072,
                        "memoryBytes": 2400000000_u64, "cacheHitRate": 0.42,
                        "throughput": { "liveDecodeTps": 43.2, "livePrefillTps": 1200.0, "pendingPrefillTokens": 0 }
                    }
                },
                "systemMemory": { "usedBytes": 12884901888_u64, "totalBytes": 25769803776_u64 },
                "gateway": { "running": true, "port": 9000 },
                "downloads": []
            })),
            metrics: Some(json!({
                "liveTps": 43.2,
                "samples": [{ "at": 1.0, "tps": 10.0 }, { "at": 2.0, "tps": 40.0 }],
                "active": [{
                    "phase": "decode", "model": "Qwen3-4B", "tokens": 512,
                    "elapsed": 8.2, "tps": 43.2, "firstTokenSeconds": 0.4,
                    "enginePhase": "decode", "promptTokens": 1280, "promptProcessed": 1280
                }],
                "recent": [{
                    "at": 1_760_000_000.0, "model": "Qwen3-4B", "engine": "splash",
                    "protocol": "openai", "client": "MINA", "promptTokens": 1280,
                    "completionTokens": 512, "cachedTokens": 0, "firstTokenMs": 400.0,
                    "durationMs": 12400.0, "decodeTps": 43.2, "finishReason": "stop", "error": null
                }],
                "usage": { "days": { "2026-12-11": { "requests": 3, "promptTokens": 12800, "completionTokens": 3200 } } }
            })),
            status_error: None,
            metrics_error: None,
            endpoint: "http://127.0.0.1:9100".into(),
            fetched_at: 0.0,
        }
    }

    #[test]
    fn frame_is_exactly_terminal_sized_and_keeps_footer() {
        let lines = render(&fixture(), 100, 30, 1_766_000_000.0);
        assert_eq!(lines.len(), 30);
        assert!(visible_width(&lines[29]) <= 100);
        assert!(lines[29].contains("q 退出"), "footer: {:?}", lines[29]);
    }

    #[test]
    fn engine_and_live_numbers_render() {
        let lines = render(&fixture(), 100, 30, 1_766_000_000.0);
        let joined = lines.join("\n");
        assert!(joined.contains("Splash"));
        assert!(joined.contains("Qwen3-4B"));
        assert!(joined.contains("43.2"));
        assert!(joined.contains("网关 :9000"));
    }

    #[test]
    fn narrow_terminal_still_fits() {
        let lines = render(&fixture(), 40, 12, 1_766_000_000.0);
        assert_eq!(lines.len(), 12);
        for line in &lines {
            assert!(visible_width(line) <= 40, "line too wide: {line:?}");
        }
    }

    #[test]
    fn connection_error_is_shown() {
        let mut snapshot = fixture();
        snapshot.status = None;
        snapshot.metrics = None;
        snapshot.status_error = Some("control.json 不存在".into());
        let lines = render(&snapshot, 100, 20, 0.0);
        assert!(lines.join("\n").contains("无法连接 MINA"));
        assert_eq!(lines.len(), 20);
    }
}
