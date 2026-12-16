// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

//! 米娜's terminal client.
//!
//! `top` renders the overview page in a shell block (rex, tmux, a plain
//! terminal); `mcp` exposes the same control API to MCP-aware agents. Both read
//! the app's `control.json`, so the desktop app stays the only process that
//! changes engine state.

mod control;
mod format;
mod mcp;
mod tui;

use std::process::ExitCode;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("mina: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(command) = args.first().map(String::as_str) else {
        print_help();
        return Ok(());
    };
    match command {
        "top" => tui::run(args.iter().any(|arg| arg == "--once")),
        "status" => {
            if args.iter().any(|arg| arg == "--json") {
                let client = control::Client::discover()?;
                let status = client
                    .get("/v1/status")
                    .map_err(|error| error.to_string())?;
                println!(
                    "{}",
                    serde_json::to_string_pretty(&status).unwrap_or_default()
                );
                Ok(())
            } else {
                tui::run(true)
            }
        }
        "mcp" => mcp::serve(),
        "version" | "--version" | "-V" => {
            println!("mina {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "help" | "--help" | "-h" => {
            print_help();
            Ok(())
        }
        other => Err(format!("未知命令 {other}（mina help 查看用法）")),
    }
}

fn print_help() {
    println!(
        "\
mina — 米娜 的终端客户端

用法:
  mina top              实时概览（q 退出、r 刷新）
  mina top --once       打印一帧后退出
  mina status           同 top --once
  mina status --json    /v1/status 原始 JSON
  mina mcp              以 stdio MCP 服务器运行
  mina version

在 rex 里开一屏概览:
  rex window new MINA -- mina top
  rex split -b \"$REX_BLOCK\" --split=right --ratio 35 -- mina top

接入 MCP 客户端（Claude Code 等）:
  claude mcp add mina -- mina mcp

控制接口凭据取自 {control}；
可用 MINA_CONTROL_URL / MINA_CONTROL_TOKEN 覆盖。",
        control = control::support_dir().join("control.json").display()
    );
}
