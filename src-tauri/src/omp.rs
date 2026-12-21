// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

//! Support for the omp coding-agent CLI: read-only detection, one-shot install,
//! and updates delegated to omp's own updater.
//!
//! MINA is never a second updater: `omp update` detects how the running
//! executable was installed and defers installs owned by another host (for
//! example one Tern installed and manages), so delegating to it keeps a single
//! writer for any given binary. Detection only spawns `--version`; nothing
//! here runs in the background.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde::Serialize;
use tokio::process::Command;
use tokio::sync::Mutex as AsyncMutex;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

/// Official installer script; places the standalone binary at `~/.local/bin/omp`.
pub const INSTALL_SCRIPT_URL: &str = "https://omp.sh/install";

/// Cap on captured command output: pipes are streamed into tail buffers of
/// this size, so memory stays bounded while a chatty child runs.
const OUTPUT_LIMIT: usize = 64 * 1024;

const VERSION_TIMEOUT: Duration = Duration::from_secs(10);
const INSTALL_DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);
const INSTALL_RUN_TIMEOUT: Duration = Duration::from_secs(900);
const CHECK_TIMEOUT: Duration = Duration::from_secs(120);
const UPDATE_TIMEOUT: Duration = Duration::from_secs(1800);
/// Short drain window after the child exits: a grandchild that inherited the
/// pipes can hold them open for a moment; after it the readers are aborted
/// and whatever tail they collected is kept, so the call still returns.
const DRAIN_GRACE: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OmpStatus {
    pub installed: bool,
    pub path: Option<String>,
    pub version: Option<String>,
    /// True while an install or update holds the process-level lock, so the
    /// UI can show a running operation after a remount.
    pub busy: bool,
    /// Set when a candidate existed but failed to run; explains why detection
    /// scanned past it.
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OmpOutput {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// Candidate install locations in priority order. The standalone default comes
/// first: the official installer (and hosts managing omp) usually writes there.
/// MINA targets macOS, so the list covers macOS locations.
pub fn candidate_paths(home: &Path) -> Vec<PathBuf> {
    vec![
        home.join(".local/bin/omp"),
        PathBuf::from("/opt/homebrew/bin/omp"),
        PathBuf::from("/usr/local/bin/omp"),
        home.join(".bun/bin/omp"),
    ]
}

/// Extracts the first `x.y[.z]` token from `--version` output such as
/// `omp/19.8.6`; `None` when the binary runs but prints no recognizable
/// version.
pub fn parse_version(text: &str) -> Option<String> {
    static VERSION_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\d+\.\d+(?:\.\d+)?").expect("version regex"));
    VERSION_RE
        .find(text)
        .map(|found| found.as_str().to_string())
}

/// Scans candidates in order: the first executable answering `--version` with
/// exit 0 wins; a broken candidate only leaves a note.
pub async fn detect(home: &Path) -> OmpStatus {
    detect_candidates(&candidate_paths(home)).await
}

/// Same scan over an explicit candidate list; tests pass hermetic lists so
/// they never touch the real Homebrew or user directories.
pub async fn detect_candidates(candidates: &[PathBuf]) -> OmpStatus {
    let mut note = None;
    for path in candidates {
        if !is_executable_file(path) {
            continue;
        }
        match run(path, &["--version"], VERSION_TIMEOUT).await {
            Ok(captured) if captured.exit_code == Some(0) => {
                return OmpStatus {
                    installed: true,
                    path: Some(path.display().to_string()),
                    version: parse_version(&format!("{}\n{}", captured.stdout, captured.stderr)),
                    busy: false,
                    note: None,
                };
            }
            Ok(captured) => {
                note = Some(
                    captured
                        .stderr
                        .lines()
                        .chain(captured.stdout.lines())
                        .next()
                        .unwrap_or("omp --version exited non-zero")
                        .to_string(),
                );
            }
            Err(error) => note = Some(error),
        }
    }
    OmpStatus {
        installed: false,
        path: None,
        version: None,
        busy: false,
        note,
    }
}

/// Runs the official installer end to end, then re-detects.
pub async fn install(home: &Path) -> Result<OmpStatus, String> {
    install_from(home, INSTALL_SCRIPT_URL).await
}

/// Downloads `script_url` to a temp file and runs it with `/bin/sh`, passing
/// `home` as `HOME` so the installer writes into the same home detection reads.
/// Download and run are separate steps so a failure names the broken one; the
/// temp script is removed on every path, including cancellation.
pub async fn install_from(home: &Path, script_url: &str) -> Result<OmpStatus, String> {
    let script = TempScript(
        std::env::temp_dir().join(format!("mina-omp-install-{}.sh", uuid::Uuid::new_v4())),
    );
    let script_arg = script.0.display().to_string();
    // curl 与 sh 用绝对路径调用：从 Dock 启动的应用不继承用户 shell 的 PATH。
    let curl = Path::new("/usr/bin/curl");
    match run(
        curl,
        &["-fsSL", script_url, "-o", script_arg.as_str()],
        INSTALL_DOWNLOAD_TIMEOUT,
    )
    .await
    {
        Ok(captured) if captured.exit_code == Some(0) => {}
        Ok(captured) => {
            return Err(format!(
                "下载安装脚本失败：{}",
                truncate(&captured.stderr, 512)
            ));
        }
        Err(error) => return Err(error),
    }
    // HOME 显式传给安装器，让它写进与探测一致的 home；测试把它指向临时目录。
    match run_with_home(
        Path::new("/bin/sh"),
        &[script_arg.as_str()],
        INSTALL_RUN_TIMEOUT,
        Some(home),
    )
    .await
    {
        Ok(captured) if captured.exit_code == Some(0) => {}
        Ok(captured) => {
            return Err(format!(
                "安装脚本执行失败：{}",
                truncate(&captured.stderr, 512)
            ));
        }
        Err(error) => return Err(error),
    }
    Ok(detect(home).await)
}

/// Removes the temp installer script when dropped, so failure and cancellation
/// paths clean up too.
struct TempScript(PathBuf);

impl Drop for TempScript {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Delegates an update (or `--check`) to omp's own updater after detection.
/// The updater picks the mechanism matching how the binary was installed and
/// declines installs owned by another host; whatever it prints is what the UI
/// shows. A non-zero exit comes back as output, not as an error.
pub async fn delegated_update(home: &Path, check_only: bool) -> Result<OmpOutput, String> {
    update_for(detect(home).await, check_only).await
}

/// Runs the delegated update against an already-detected status.
pub(crate) async fn update_for(status: OmpStatus, check_only: bool) -> Result<OmpOutput, String> {
    let path = status
        .path
        .ok_or_else(|| "未检测到 omp，请先安装".to_string())?;
    let args: &[&str] = if check_only {
        &["update", "--check"]
    } else {
        &["update"]
    };
    let limit = if check_only {
        CHECK_TIMEOUT
    } else {
        UPDATE_TIMEOUT
    };
    let captured = run(Path::new(&path), args, limit).await?;
    Ok(OmpOutput {
        exit_code: captured.exit_code,
        stdout: captured.stdout,
        stderr: captured.stderr,
    })
}

struct Captured {
    exit_code: Option<i32>,
    stdout: String,
    stderr: String,
}

/// Runs `program args` to completion with a hard timeout, streaming both pipes
/// into bounded tail buffers.
async fn run(program: &Path, args: &[&str], limit: Duration) -> Result<Captured, String> {
    run_with_home(program, args, limit, None).await
}

/// Spawns the child in its own process group so a timeout can SIGKILL the whole
/// tree: installers and self-updaters spawn grandchildren that a single-pid
/// kill would leave running. Output is streamed into tail buffers, so memory
/// stays bounded while the child runs.
async fn run_with_home(
    program: &Path,
    args: &[&str],
    limit: Duration,
    home: Option<&Path>,
) -> Result<Captured, String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        // Own process group: the timeout below SIGKILLs the whole tree.
        .process_group(0);
    if let Some(home) = home {
        command.env("HOME", home);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("无法执行 {}: {}", program.display(), error))?;
    let pid = child.id();
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "stdout 未管道化".to_string())?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "stderr 未管道化".to_string())?;
    let out_buffer = Arc::new(AsyncMutex::new(Vec::new()));
    let err_buffer = Arc::new(AsyncMutex::new(Vec::new()));
    let cancel = CancellationToken::new();
    let stdout_task = tokio::spawn(read_tail(
        stdout,
        OUTPUT_LIMIT,
        out_buffer.clone(),
        cancel.clone(),
    ));
    let stderr_task = tokio::spawn(read_tail(
        stderr,
        OUTPUT_LIMIT,
        err_buffer.clone(),
        cancel.clone(),
    ));
    let status = match timeout(limit, child.wait()).await {
        Ok(result) => {
            result.map_err(|error| format!("{} 执行失败：{}", program.display(), error))?
        }
        Err(_) => {
            // killpg(0) would signal our own group, so only kill a real pid.
            if let Some(pid) = pid {
                unsafe {
                    libc::killpg(pid as libc::pid_t, libc::SIGKILL);
                }
            }
            // Reap after the kill so the child does not linger as a zombie.
            let _ = child.wait().await;
            // A grandchild holding the pipes must not keep the readers alive.
            cancel.cancel();
            return Err(format!("{} 超时", program.display()));
        }
    };
    // Give the readers a short window to hit EOF (a grandchild may hold the
    // pipes open for a moment), then cancel them and keep the collected tail
    // so the call returns even when the pipes never close.
    let _ = timeout(DRAIN_GRACE, async {
        let _ = tokio::join!(stdout_task, stderr_task);
    })
    .await;
    cancel.cancel();
    Ok(Captured {
        exit_code: status.code(),
        stdout: take_tail(&out_buffer).await,
        stderr: take_tail(&err_buffer).await,
    })
}

/// Streams a pipe into a shared tail buffer: at most `limit` bytes are kept
/// (the head is dropped as it overflows) and the pipe keeps draining, so a
/// chatty child neither grows MINA's memory nor blocks on a full pipe. The
/// buffer is shared so the caller can recover the tail after cancellation.
async fn read_tail<R>(
    mut reader: R,
    limit: usize,
    buffer: Arc<AsyncMutex<Vec<u8>>>,
    cancel: CancellationToken,
) where
    R: tokio::io::AsyncRead + Unpin,
{
    use tokio::io::AsyncReadExt;
    let mut chunk = [0u8; 8192];
    loop {
        let outcome = tokio::select! {
            _ = cancel.cancelled() => break,
            result = reader.read(&mut chunk) => result,
        };
        match outcome {
            Ok(0) => break,
            Ok(count) => {
                let mut guard = buffer.lock().await;
                guard.extend_from_slice(&chunk[..count]);
                let len = guard.len();
                if len > limit {
                    guard.drain(..len - limit);
                }
            }
            Err(_) => break,
        }
    }
}

/// Takes the tail a read task collected into its shared buffer.
async fn take_tail(buffer: &Arc<AsyncMutex<Vec<u8>>>) -> String {
    String::from_utf8_lossy(&buffer.lock().await).into_owned()
}

/// Keeps the tail of oversized output: updaters print the interesting part
/// last, and the cut lands on a character boundary.
fn truncate(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_string();
    }
    let mut start = text.len() - limit;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    text[start..].to_string()
}

fn is_executable_file(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("mina-omp-test-{}-{}", name, uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_script(path: &Path, body: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn parse_version_reads_the_first_version_token() {
        assert_eq!(parse_version("omp/19.8.6").as_deref(), Some("19.8.6"));
        assert_eq!(parse_version("omp 1.2").as_deref(), Some("1.2"));
        assert_eq!(parse_version("v0.3.1-beta").as_deref(), Some("0.3.1"));
        assert_eq!(parse_version("no digits"), None);
    }

    #[test]
    fn candidate_paths_prefer_the_standalone_default() {
        let home = Path::new("/tmp/mina-omp-home");
        let paths = candidate_paths(home);
        assert_eq!(paths.first(), Some(&home.join(".local/bin/omp")));
        assert!(paths.contains(&PathBuf::from("/opt/homebrew/bin/omp")));
    }

    #[test]
    fn truncate_keeps_the_tail_on_a_character_boundary() {
        let text = "汉".repeat(40); // 120 字节，每字符 3 字节
        let cut = truncate(&text, 10);
        assert!(cut.len() <= 10);
        assert_eq!(cut, "汉".repeat(cut.len() / 3));
        assert_eq!(truncate("short", 10), "short");
    }

    #[tokio::test]
    async fn detect_finds_a_candidate_and_reads_its_version() {
        let bin = temp_dir("detect").join("omp");
        write_script(&bin, "echo omp/9.9.9");
        let status = detect_candidates(std::slice::from_ref(&bin)).await;
        assert!(status.installed);
        assert_eq!(status.version.as_deref(), Some("9.9.9"));
        assert_eq!(status.path.as_deref(), Some(bin.to_str().unwrap()));
        let _ = std::fs::remove_dir_all(bin.parent().unwrap());
    }

    #[tokio::test]
    async fn detect_reports_missing_without_touching_the_real_home() {
        let missing = temp_dir("missing").join(".local/bin/omp");
        let status = detect_candidates(&[missing]).await;
        assert!(!status.installed);
        assert_eq!(status.path, None);
        assert_eq!(status.note, None);
    }

    #[tokio::test]
    async fn detect_keeps_scanning_past_a_broken_candidate() {
        let root = temp_dir("broken");
        let broken = root.join("omp");
        write_script(&broken, "echo boom >&2; exit 3");
        let good = root.join("good-omp");
        write_script(&good, "echo omp/8.8.8");
        let status = detect_candidates(&[broken.clone(), good.clone()]).await;
        assert!(status.installed);
        assert_eq!(status.version.as_deref(), Some("8.8.8"));
        assert_eq!(status.path.as_deref(), Some(good.to_str().unwrap()));
        // 成功即胜出：坏候选的 note 不污染结果。
        assert_eq!(status.note, None);
        let broken_only = detect_candidates(&[broken]).await;
        assert!(!broken_only.installed);
        assert_eq!(broken_only.note.as_deref(), Some("boom"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn install_from_runs_a_local_installer_and_re_detects() {
        let home = temp_dir("install-home");
        let script = temp_dir("install-script").join("installer.sh");
        std::fs::write(
            &script,
            "#!/bin/sh\nset -e\nmkdir -p \"$HOME/.local/bin\"\nprintf '#!/bin/sh\\necho omp/7.7.7\\n' > \"$HOME/.local/bin/omp\"\nchmod +x \"$HOME/.local/bin/omp\"\n",
        )
        .unwrap();
        let status = install_from(&home, &format!("file://{}", script.display()))
            .await
            .unwrap();
        assert!(status.installed);
        assert_eq!(status.version.as_deref(), Some("7.7.7"));
        assert!(home.join(".local/bin/omp").is_file());
        let _ = std::fs::remove_dir_all(&home);
        let _ = std::fs::remove_dir_all(script.parent().unwrap());
    }

    #[tokio::test]
    async fn delegated_update_passes_arguments_to_the_binary() {
        let home = temp_dir("update");
        let bin = home.join(".local/bin/omp");
        write_script(
            &bin,
            "case \"$1 $2\" in\n  --version*) echo omp/9.9.9;;\n  update\\ --check) echo Already up to date.;;\n  update*) echo Updated to 9.9.10;;\nesac",
        );
        let output = delegated_update(&home, true).await.unwrap();
        assert_eq!(output.exit_code, Some(0));
        assert!(output.stdout.contains("Already up to date"));
        let output = delegated_update(&home, false).await.unwrap();
        assert!(output.stdout.contains("Updated to 9.9.10"));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[tokio::test]
    async fn delegated_update_reports_a_failed_run_as_output() {
        let home = temp_dir("update-fail");
        let bin = home.join(".local/bin/omp");
        write_script(
            &bin,
            "case \"$1 $2\" in\n  --version*) echo omp/1.0.0;;\n  update*) echo boom >&2; exit 3;;\nesac",
        );
        let output = delegated_update(&home, false).await.unwrap();
        assert_eq!(output.exit_code, Some(3));
        assert!(output.stderr.contains("boom"));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[tokio::test]
    async fn read_tail_caps_memory_and_keeps_the_tail() {
        let path = temp_dir("tail").join("big.bin");
        std::fs::write(&path, vec![b'x'; 200_000]).unwrap();
        let file = tokio::fs::File::open(&path).await.unwrap();
        let buffer = Arc::new(AsyncMutex::new(Vec::new()));
        read_tail(file, 64, buffer.clone(), CancellationToken::new()).await;
        let text = take_tail(&buffer).await;
        assert_eq!(text.len(), 64);
        assert!(text.chars().all(|ch| ch == 'x'));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[tokio::test]
    async fn run_returns_when_a_grandchild_holds_the_pipes() {
        let bin = temp_dir("grandchild").join("omp");
        // 后台 sleep 继承两条管道并比子进程活得久；宽限加取消必须在它
        // 结束之前就返回，否则就是「孙进程占管道导致挂死」的回归。
        write_script(&bin, "echo tail-marker\nsleep 5 &\nexit 0");
        let started = std::time::Instant::now();
        let captured = run(&bin, &[], Duration::from_secs(5)).await.unwrap();
        let elapsed = started.elapsed();
        assert_eq!(captured.exit_code, Some(0));
        assert!(captured.stdout.contains("tail-marker"));
        assert!(elapsed >= Duration::from_secs(2));
        assert!(elapsed < Duration::from_secs(4), "took {:?}", elapsed);
        let _ = std::fs::remove_dir_all(bin.parent().unwrap());
    }

    #[tokio::test]
    async fn update_requires_a_detected_binary() {
        let status = detect_candidates(&[]).await;
        assert!(!status.installed);
        let error = update_for(status, true).await.unwrap_err();
        assert!(error.contains("omp"));
    }
}
