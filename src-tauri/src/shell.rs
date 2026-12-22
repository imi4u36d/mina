// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

//! 本机命令工具：让对话模型在用户电脑上执行一条 bash 命令。
//!
//! 这是用户明确要求的产品能力，不是解析漏洞；机械边界包括：独立进程组 +
//! 超时/取消整组终止、输出边读边限量缓存（`yes` 一类持续输出命令不会把
//! 内存堆爆）、PATH 补齐，以及一个**尽力而为**的危险命令拒绝表（fork
//! bomb、dd 写原始设备、mkfs、rm 递归删系统目录或家目录根——含家目录
//! 绝对路径字面值）。拒绝表只拦手滑，不是沙箱：真正的隔离边界是用户
//! 自己的机器与确认。

use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::io::AsyncReadExt;
use tokio_util::sync::CancellationToken;

use crate::chat::ToolCall;
use crate::paths::Paths;

pub const TOOL_NAME: &str = "run_shell_command";
pub const DEFAULT_TIMEOUT_SECS: u64 = 30;
pub const MAX_TIMEOUT_SECS: u64 = 300;
/// stdout+stderr 合并后的上限，超出部分以省略说明代替。
pub const MAX_OUTPUT_BYTES: usize = 64 * 1024;

pub fn is_shell_tool(name: &str) -> bool {
    name == TOOL_NAME
}

/// `images` 表示当前是否配置了图像模型：没有时描述里不能提
/// generate_images，否则模型会调用一个不存在的工具。
pub fn tool_definitions(images: bool) -> Vec<Value> {
    let copy_clause = if images {
        "、把 generate_images 生成的成图复制进作品目录"
    } else {
        ""
    };
    vec![json!({
        "type": "function",
        "function": {
            "name": TOOL_NAME,
            "description": format!(
                "在用户电脑上执行一条 bash 命令，返回退出码、耗时与 stdout/stderr。用于文件批量操作、格式转换、调用已安装的工具{copy_clause}等。默认超时 {DEFAULT_TIMEOUT_SECS} 秒（timeoutSeconds 最大 {MAX_TIMEOUT_SECS}），输出超过 {MAX_OUTPUT_BYTES} 字节截断。执行前想清楚后果：删除或覆盖用户文件之前先与用户确认。"
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "command": {
                        "type": "string",
                        "description": "要执行的 bash 命令；文件路径用绝对路径或 ~ 开头"
                    },
                    "timeoutSeconds": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": MAX_TIMEOUT_SECS,
                        "description": format!("超时秒数，默认 {DEFAULT_TIMEOUT_SECS}")
                    }
                },
                "required": ["command"]
            }
        }
    })]
}

/// 系统提示块。原生引擎拿到上面的 schema，目录行仍负责在用户开口前告诉
/// 模型命令能力存在；没有 `tool-use` 的引擎还需要 ```tool 线格式。
pub fn guidance(native: bool, images: bool) -> String {
    let copy_clause = if images {
        "、把 generate_images 生成的成图复制进作品目录"
    } else {
        ""
    };
    let mut lines = vec![
        "本机命令能力（run_shell_command）：".to_string(),
        format!("- 你可以在用户电脑上执行 bash 命令：批量文件操作、格式转换、调用已安装的工具{copy_clause}等。"),
        "- 返回包含退出码、耗时与 stdout/stderr；默认超时 30 秒（可传 timeoutSeconds，最大 300），输出超过 64KB 截断。"
            .to_string(),
        "- 执行前想清楚命令后果：删除、覆盖或修改用户文件之前先与用户确认；不确定的命令不要执行；清空系统目录或家目录根的命令会被系统拒绝。"
            .to_string(),
    ];
    if !native {
        lines.push(
            "需要执行命令时输出一个 ```tool 代码块：\n```tool\n{\"name\":\"run_shell_command\",\"arguments\":{\"command\":\"ls ~/Documents\"}}\n```"
                .to_string(),
        );
    }
    lines.join("\n")
}

/// 执行命令工具调用，返回给模型的纯文本结果（退出码、耗时与输出）。
pub async fn execute_tool(paths: &Paths, call: &ToolCall, cancel: &CancellationToken) -> String {
    let args: Value = serde_json::from_str(&call.arguments).unwrap_or(Value::Null);
    let Some(command) = str_field(&args, "command") else {
        return "执行失败：缺少命令参数 command。".into();
    };
    if let Some(reason) = refuse_dangerous(&command, &paths.home) {
        return format!("已拒绝执行：{reason}。删除或覆盖用户文件请先与用户确认，并使用明确路径。");
    }
    let timeout_secs = args
        .get("timeoutSeconds")
        .and_then(Value::as_u64)
        .map(|secs| secs.clamp(1, MAX_TIMEOUT_SECS))
        .unwrap_or(DEFAULT_TIMEOUT_SECS);
    match run_command(paths, &command, Duration::from_secs(timeout_secs), cancel).await {
        Ok(result) => result,
        Err(error) => format!("命令执行失败：{error}"),
    }
}

async fn run_command(
    paths: &Paths,
    command: &str,
    timeout: Duration,
    cancel: &CancellationToken,
) -> Result<String, String> {
    let mut child = tokio::process::Command::new("/bin/bash")
        .arg("-c")
        .arg(command)
        .env("PATH", shell_path(&paths.home))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // 独立进程组：超时或取消时整组终止，而不是只杀 bash 本体。
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| error.to_string())?;
    let pid = child.id();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let started = Instant::now();
    let (stdout_out, stderr_out, status) = tokio::select! {
        outcome = tokio::time::timeout(timeout, async {
            // 两路并发读、各自最多缓存 MAX_OUTPUT_BYTES：`yes`、
            // `cat /dev/zero` 一类持续输出的命令会被排空但不再累积
            // 内存——wait_with_output 会在超时前无上限缓存数百 MB。
            let (stdout_out, stderr_out) = tokio::join!(
                read_capped(stdout, MAX_OUTPUT_BYTES),
                read_capped(stderr, MAX_OUTPUT_BYTES)
            );
            let status = child.wait().await.map_err(|error| error.to_string())?;
            Ok::<_, String>((stdout_out, stderr_out, status))
        }) => match outcome {
            Ok(result) => result?,
            Err(_) => {
                kill_process_group(pid);
                reap(pid);
                return Err(format!("命令超时（{} 秒），已终止。", timeout.as_secs()));
            }
        },
        _ = cancel.cancelled() => {
            kill_process_group(pid);
            reap(pid);
            return Err("命令已被取消。".into());
        }
    };
    let elapsed = started.elapsed().as_secs_f64();
    let total_bytes = stdout_out.total + stderr_out.total;
    let mut text = String::from_utf8_lossy(&stdout_out.kept).into_owned();
    if !stderr_out.kept.is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str("[stderr]\n");
        text.push_str(&String::from_utf8_lossy(&stderr_out.kept));
    }
    let mut body = text;
    if total_bytes > MAX_OUTPUT_BYTES as u64 {
        let mut end = MAX_OUTPUT_BYTES.min(body.len());
        while end > 0 && end < body.len() && (body.as_bytes()[end] & 0xC0) == 0x80 {
            end -= 1;
        }
        body = format!(
            "{}\n…[输出已截断：共 {} 字节，只保留前 {} 字节]",
            &body[..end],
            total_bytes,
            end
        );
    }
    let code = status.code().unwrap_or(-1);
    if body.is_empty() {
        return Ok(format!("退出码 {code}（耗时 {elapsed:.2}s，无输出）。"));
    }
    Ok(format!(
        "退出码 {code}（耗时 {elapsed:.2}s，输出 {total_bytes} 字节）：\n{body}"
    ))
}

struct CappedOutput {
    kept: Vec<u8>,
    total: u64,
}

/// 读到流结束，但最多缓存 `cap` 字节、同时统计总字节数：持续输出的命令
/// （`yes`、`cat /dev/zero`）被排空而不是无上限堆进内存。
async fn read_capped<R>(reader: Option<R>, cap: usize) -> CappedOutput
where
    R: tokio::io::AsyncRead + Unpin,
{
    let mut kept = Vec::new();
    let mut total = 0u64;
    let Some(mut reader) = reader else {
        return CappedOutput { kept, total };
    };
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) => break,
            Ok(count) => {
                total += count as u64;
                if kept.len() < cap {
                    let take = count.min(cap - kept.len());
                    kept.extend_from_slice(&chunk[..take]);
                }
            }
            Err(_) => break,
        }
    }
    CappedOutput { kept, total }
}

/// GUI 应用继承的 PATH 很精简；补上常见用户工具目录，让 homebrew、bun 与
/// `~/.local/bin` 里的命令无需 source profile 就能解析。
fn shell_path(home: &Path) -> String {
    let mut joined = std::env::var("PATH").unwrap_or_default();
    let extras = [
        "/opt/homebrew/bin".to_string(),
        "/usr/local/bin".to_string(),
        home.join(".local/bin").display().to_string(),
        home.join(".bun/bin").display().to_string(),
    ];
    for extra in extras {
        if !joined.split(':').any(|part| part == extra) {
            if !joined.is_empty() {
                joined.push(':');
            }
            joined.push_str(&extra);
        }
    }
    joined
}

fn str_field(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
}

/// 尽力而为的手滑拦截，见模块注释：不是沙箱，只拒绝几种灾难形态。
fn refuse_dangerous(command: &str, home: &Path) -> Option<String> {
    let collapsed: String = command.chars().filter(|c| !c.is_whitespace()).collect();
    if collapsed.contains(":(){:|:&};:") {
        return Some("检测到 fork bomb（:(){:|:&};:）".into());
    }
    if collapsed.contains("of=/dev/") {
        return Some("检测到向原始磁盘设备写入（dd of=/dev/…）".into());
    }
    if command
        .split_whitespace()
        .any(|token| token == "mkfs" || token.starts_with("mkfs.") || token.ends_with("/mkfs"))
    {
        return Some("检测到磁盘格式化工具（mkfs）".into());
    }
    if let Some(hit) = refuses_rm_system_root(command, home) {
        return Some(format!("检测到递归删除系统目录的命令（rm … {hit}）"));
    }
    None
}

/// rm 类命令的拒绝前缀：sudo/command/env 等包装词跳过后，段首程序才是 rm。
const RM_PREFIXES: &[&str] = &["sudo", "command", "env", "nohup", "time"];

fn refuses_rm_system_root(command: &str, home: &Path) -> Option<String> {
    for segment in command.split([';', '|', '&', '\n']) {
        let tokens: Vec<&str> = segment.split_whitespace().collect();
        let mut index = 0;
        while index < tokens.len() && RM_PREFIXES.contains(&tokens[index]) {
            index += 1;
        }
        if index >= tokens.len() {
            continue;
        }
        let program = tokens[index];
        if program != "rm" && !program.ends_with("/rm") {
            continue;
        }
        let mut recursive = false;
        let mut force = false;
        let mut no_preserve_root = false;
        let mut targets: Vec<String> = Vec::new();
        for token in &tokens[index + 1..] {
            let Some(flags) = token.strip_prefix('-') else {
                targets.push(token.to_string());
                continue;
            };
            if flags.is_empty() || flags == "-" {
                continue;
            }
            if let Some(long) = flags.strip_prefix('-') {
                match long {
                    "recursive" => recursive = true,
                    "force" => force = true,
                    "no-preserve-root" => no_preserve_root = true,
                    _ => {}
                }
                continue;
            }
            if flags.contains('r') || flags.contains('R') {
                recursive = true;
            }
            if flags.contains('f') {
                force = true;
            }
        }
        if !(recursive || force || no_preserve_root) {
            continue;
        }
        for target in &targets {
            if let Some(hit) = system_root_hit(target, home) {
                return Some(hit);
            }
        }
    }
    None
}

/// 系统目录前缀：命中其下任意深度都拒绝。
const SYSTEM_PREFIXES: &[&str] = &[
    "/usr", "/etc", "/bin", "/sbin", "/dev", "/proc", "/System", "/Library", "/private", "/var",
];

/// rm 目标是否指向系统根或家目录根（含家目录绝对路径的字面值，
/// `rm -rf /Users/<name>` 与 `rm -rf ~` 等价）。深层用户路径
/// （~/Documents/…、/Users/<name>/Documents/…、/tmp/…）放行——那是
/// 用户自己的文件，是否删除由系统提示引导模型先与用户确认。
fn system_root_hit(target: &str, home: &Path) -> Option<String> {
    let cleaned = target.trim_matches(['"', '\'']);
    let candidate = cleaned
        .strip_suffix("/*")
        .unwrap_or(cleaned)
        .trim_end_matches('/');
    if candidate.is_empty() {
        return Some("/".into());
    }
    if candidate == "~" || candidate == "$HOME" || candidate == "${HOME}" || candidate == "/Users" {
        return Some(candidate.into());
    }
    // 家目录字面路径：大小写不敏感，与 macOS 文件系统一致。
    let home_literal = home.display().to_string();
    if candidate.eq_ignore_ascii_case(home_literal.trim_end_matches('/')) {
        return Some(candidate.into());
    }
    SYSTEM_PREFIXES
        .iter()
        .find(|root| candidate == **root || candidate.starts_with(&format!("{root}/")))
        .map(ToString::to_string)
}

/// 超时/取消后杀整个进程组；`process_group(0)` 让子进程成为新组长，
/// 组 id 即其 pid。
fn kill_process_group(pid: Option<u32>) {
    let Some(pid) = pid else { return };
    unsafe {
        libc::killpg(pid as libc::pid_t, libc::SIGKILL);
    }
}

/// 非阻塞收尸：kill_on_drop 已发 SIGKILL，这里只把已退出的直接子进程从
/// 进程表摘掉，避免长驻应用积累僵尸 PID。尚未退出时 WNOHANG 直接返回，
/// 不阻塞异步运行时。
fn reap(pid: Option<u32>) {
    let Some(pid) = pid else { return };
    let mut status: libc::c_int = 0;
    unsafe {
        libc::waitpid(pid as libc::pid_t, &mut status, libc::WNOHANG);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_paths(tag: &str) -> Paths {
        let root = std::env::temp_dir().join(format!("mina-shell-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).expect("create temp root");
        Paths {
            home: root.clone(),
            support: root.join("support"),
            logs: root.join("logs"),
        }
    }

    fn call(arguments: Value) -> ToolCall {
        ToolCall {
            id: "call-1".into(),
            name: TOOL_NAME.into(),
            arguments: arguments.to_string(),
        }
    }

    #[tokio::test]
    async fn echo_reports_exit_code_and_output() {
        let paths = temp_paths("echo");
        let cancel = CancellationToken::new();
        let result = execute_tool(
            &paths,
            &call(json!({"command": "echo hello 米娜"})),
            &cancel,
        )
        .await;
        assert!(result.contains("退出码 0"), "{result}");
        assert!(result.contains("hello 米娜"), "{result}");
        let _ = std::fs::remove_dir_all(&paths.home);
    }

    #[tokio::test]
    async fn non_zero_exit_and_stderr_are_reported() {
        let paths = temp_paths("exit");
        let cancel = CancellationToken::new();
        let result = execute_tool(
            &paths,
            &call(json!({"command": "echo err >&2; exit 3"})),
            &cancel,
        )
        .await;
        assert!(result.contains("退出码 3"), "{result}");
        assert!(result.contains("[stderr]"), "{result}");
        assert!(result.contains("err"), "{result}");
        let _ = std::fs::remove_dir_all(&paths.home);
    }

    #[tokio::test]
    async fn timeout_kills_whole_process_group() {
        let paths = temp_paths("timeout");
        let cancel = CancellationToken::new();
        let pid_file = paths.home.join("sleeppid");
        // `sleep 30 & …; wait`：sleep 是 bash fork 出的子进程而非 exec 替换，
        // 只有整组终止才能把它和 bash 一起杀掉——kill_on_drop 单独不够。
        let command = format!("sleep 30 & echo $! > '{}'; wait", pid_file.display());
        let result = execute_tool(
            &paths,
            &call(json!({"command": command, "timeoutSeconds": 1})),
            &cancel,
        )
        .await;
        assert!(result.contains("命令超时"), "{result}");
        let pid: u32 = std::fs::read_to_string(&pid_file)
            .expect("pid file written")
            .trim()
            .parse()
            .expect("pid");
        // killpg 是异步的：短暂重试确认 sleep 子进程已不存在。
        let mut alive = true;
        for _ in 0..40 {
            alive = unsafe { libc::kill(pid as libc::pid_t, 0) } == 0;
            if !alive {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!alive, "sleep {pid} 应随进程组一起被终止");
        let _ = std::fs::remove_dir_all(&paths.home);
    }

    #[tokio::test]
    async fn cancellation_stops_command() {
        let paths = temp_paths("cancel");
        let cancel = CancellationToken::new();
        cancel.cancel();
        let result = execute_tool(&paths, &call(json!({"command": "sleep 30"})), &cancel).await;
        assert!(result.contains("命令执行失败"), "{result}");
        assert!(result.contains("取消"), "{result}");
        let _ = std::fs::remove_dir_all(&paths.home);
    }

    #[tokio::test]
    async fn output_is_truncated_with_note() {
        let paths = temp_paths("truncate");
        let cancel = CancellationToken::new();
        // seq 1 30000 约 180KB，超过 64KB 上限。
        let result = execute_tool(&paths, &call(json!({"command": "seq 1 30000"})), &cancel).await;
        assert!(result.contains("输出已截断"), "{result}");
        assert!(result.contains("退出码 0"), "{result}");
        let _ = std::fs::remove_dir_all(&paths.home);
    }

    #[tokio::test]
    async fn continuous_output_is_capped_while_draining() {
        let paths = temp_paths("flood");
        let cancel = CancellationToken::new();
        // `yes | head -c 50MB`：持续输出远超上限，必须边读边限量排空并正常
        // 结束，而不是像 wait_with_output 那样把几十 MB 缓存进内存。
        let result = execute_tool(
            &paths,
            &call(json!({"command": "yes | head -c 50000000", "timeoutSeconds": 30})),
            &cancel,
        )
        .await;
        assert!(result.contains("退出码 0"), "{result}");
        assert!(result.contains("输出已截断"), "{result}");
        let _ = std::fs::remove_dir_all(&paths.home);
    }

    #[tokio::test]
    async fn missing_command_is_rejected() {
        let paths = temp_paths("missing");
        let cancel = CancellationToken::new();
        let result = execute_tool(&paths, &call(json!({})), &cancel).await;
        assert!(result.contains("缺少命令参数"), "{result}");
        let _ = std::fs::remove_dir_all(&paths.home);
    }

    #[test]
    fn dangerous_commands_are_refused() {
        let home = Path::new("/Users/tester");
        for command in [
            "rm -rf /",
            "rm -rf --no-preserve-root /",
            "sudo rm -rf $HOME",
            "rm -rf /usr/local",
            "rm -rf \"~\"",
            // 家目录绝对路径字面值与 `rm -rf ~` 等价，同样拒绝。
            "rm -rf /Users/tester",
            "rm -rf /Users/tester/*",
            ":(){ :|:& };:",
            "dd if=/dev/zero of=/dev/disk0",
            "mkfs.ext4 /dev/disk1",
            "ls; rm -rf /etc",
        ] {
            assert!(
                refuse_dangerous(command, home).is_some(),
                "{command} 应被拒绝"
            );
        }
        // 用户自己目录里的常规清理、读取与演示不拦。
        for command in [
            "rm -rf ~/Documents/MINA/小说/旧稿",
            "rm -rf /Users/tester/Documents",
            "rm -f /tmp/build/cache",
            "rm note.txt",
            "ls ~/Documents",
            "cat ~/note.md",
            "echo rm -rf /",
            "git status",
        ] {
            assert!(
                refuse_dangerous(command, home).is_none(),
                "{command} 应放行"
            );
        }
    }

    #[test]
    fn system_root_hit_covers_roots_prefixes_and_user_paths() {
        let home = Path::new("/Users/tester");
        assert!(system_root_hit("/", home).is_some());
        assert!(system_root_hit("/*", home).is_some());
        assert!(system_root_hit("~", home).is_some());
        assert!(system_root_hit("$HOME", home).is_some());
        assert!(system_root_hit("/Users", home).is_some());
        assert!(system_root_hit("/usr/local", home).is_some());
        // 根目录本身（无子路径）同样命中，`rm -rf /etc` 不能漏。
        assert!(system_root_hit("/etc", home).is_some());
        assert!(system_root_hit("/var", home).is_some());
        // 家目录绝对路径字面值命中，大小写不敏感（与 macOS 文件系统一致）。
        assert!(system_root_hit("/Users/tester", home).is_some());
        assert!(system_root_hit("/Users/tester/*", home).is_some());
        assert!(system_root_hit("/users/tester", home).is_some());
        // 家目录与深层用户路径放行。
        assert!(system_root_hit("~/Documents", home).is_none());
        assert!(system_root_hit("$HOME/novels", home).is_none());
        assert!(system_root_hit("/tmp/build", home).is_none());
        assert!(system_root_hit("/Users/tester/Documents", home).is_none());
        assert!(system_root_hit("/Users/other/Documents", home).is_none());
    }

    #[test]
    fn shell_path_adds_common_tool_dirs() {
        let path = shell_path(Path::new("/home/test"));
        assert!(path.contains("/opt/homebrew/bin"), "{path}");
        assert!(path.contains("/usr/local/bin"), "{path}");
        assert!(path.contains("/home/test/.local/bin"), "{path}");
        assert!(path.contains("/home/test/.bun/bin"), "{path}");
    }

    #[test]
    fn tool_definitions_and_guidance_expose_shell_tool() {
        let definitions = tool_definitions(true);
        assert_eq!(definitions.len(), 1);
        assert_eq!(definitions[0]["function"]["name"], TOOL_NAME);
        assert!(definitions[0]["function"]["description"]
            .as_str()
            .unwrap()
            .contains("generate_images"));
        // 未配置图像模型时，描述与提示都不提 generate_images。
        let without_images = tool_definitions(false);
        assert!(!without_images[0]["function"]["description"]
            .as_str()
            .unwrap()
            .contains("generate_images"));
        let block = guidance(true, true);
        assert!(block.contains(TOOL_NAME));
        assert!(block.contains("generate_images"));
        assert!(!guidance(true, false).contains("generate_images"));
        assert!(guidance(false, true).contains("```tool"));
    }
}
