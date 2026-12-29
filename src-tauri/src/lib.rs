// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

// MINA is a provider-backed agent. Legacy local-engine modules stay compiled
// only for stored-data/type compatibility; they are not exposed as commands,
// started at launch, or reachable from the UI.
#![allow(dead_code)]

mod acp;
mod adult;
mod attachments;
mod audio;
mod auto_approval;
mod chat;
mod commands;
mod control;
mod downloads;
mod engine;
mod gateway;
mod hashing;
mod hub;
mod images;
mod logs;
mod metrics;
mod models;
mod omp;
mod packs;
mod paths;
mod personas;
mod providers;
mod settings;
mod sharing;
mod state;
mod text_tools;
mod tts;
mod upstream;
mod videos;
mod voices;
mod workspaces;

use std::sync::Arc;

use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::Manager;

use crate::paths::Paths;
use crate::state::AppState;

/// `kill` from an installer (or a crash) never runs Tauri's exit event, and
/// engines live in their own process group, so they would survive their parent
/// and be adopted as a second copy by the next launch. Route SIGTERM/SIGINT
/// through the same stop path as the tray menu.
fn install_termination_cleanup(state: Arc<AppState>) {
    tauri::async_runtime::spawn(async move {
        use tokio::signal::unix::{signal, SignalKind};
        let (Ok(mut terminate), Ok(mut interrupt)) = (
            signal(SignalKind::terminate()),
            signal(SignalKind::interrupt()),
        ) else {
            return;
        };
        tokio::select! {
            _ = terminate.recv() => {}
            _ = interrupt.recv() => {}
        }
        state.log_line("app", "info", "收到退出信号，正在退出");
        state.acp.shutdown();
        state.runtime.kill_all_now(&state);
        std::process::exit(0);
    });
}

/// Build the menu bar icon. The icon exists for the whole run and only its
/// visibility follows the setting, so flipping "仅 Dock / Dock + 菜单栏"
/// in Settings takes effect without a restart.
fn install_tray(app: &mut tauri::App, state: Arc<AppState>) -> Option<tauri::tray::TrayIcon> {
    let Ok(show) = MenuItemBuilder::with_id("show", "显示 米娜").build(app) else {
        return None;
    };
    let Ok(quit) = MenuItemBuilder::with_id("quit", "退出 米娜").build(app) else {
        return None;
    };
    let Ok(menu) = MenuBuilder::new(app)
        .items(&[&show])
        .separator()
        .items(&[&quit])
        .build()
    else {
        return None;
    };
    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/128x128.png"))
        .ok()
        .map(|image| image.to_owned());
    // Read before the builder's event closure moves `state`.
    let tray_visible = state.settings.read().value.tray_icon != "dock";
    let mut builder = TrayIconBuilder::with_id("mina-tray")
        .menu(&menu)
        .tooltip("MINA")
        .show_menu_on_left_click(true);
    if let Some(icon) = icon {
        builder = builder.icon(icon);
    }
    let tray = builder
        .on_menu_event(move |app, event| match event.id.as_ref() {
            "show" => {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
            "quit" => {
                state.acp.shutdown();
                state.runtime.kill_all_now(&state);
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
        })
        .build(app)
        .ok();
    // "仅 Dock" hides the menu bar item instead of never creating it: the icon
    // stays registered, so toggling the setting later needs no restart.
    if let Some(icon) = &tray {
        let _ = icon.with_inner_tray_icon(move |inner| {
            let _ = inner.set_visible(tray_visible);
        });
    }
    tray
}

/// 解锁 macOS WKWebView 120Hz ProMotion 渲染上限：WebKit 默认开启内部特性
/// `PreferPageRenderingUpdatesNear60FPSEnabled`，会把 `requestAnimationFrame`
/// 限制在 60Hz。这里在运行时通过选择器检查后防御性关闭该特性；任何选择器
/// 缺失或变更时静默回退，不影响启动。
#[cfg(target_os = "macos")]
fn enable_high_refresh_rate(window: &tauri::WebviewWindow, state: &Arc<AppState>) {
    let state = state.clone();
    let _ = window.with_webview(move |webview| {
        use std::ffi::CStr;
        use std::os::raw::c_char;

        use objc2::msg_send;
        use objc2::runtime::{AnyClass, AnyObject, Bool};
        use objc2::sel;

        // Safety: executes on the main thread via Tauri's `with_webview` and
        // checks `respondsToSelector:` and null pointers before each message.
        unsafe {
            let wk: *mut AnyObject = webview.inner().cast();
            if wk.is_null() {
                return;
            }
            let responds: Bool = msg_send![wk, respondsToSelector: sel!(configuration)];
            if !responds.as_bool() {
                return;
            }
            let config: *mut AnyObject = msg_send![wk, configuration];
            if config.is_null() {
                return;
            }
            let responds: Bool = msg_send![config, respondsToSelector: sel!(preferences)];
            if !responds.as_bool() {
                return;
            }
            let prefs: *mut AnyObject = msg_send![config, preferences];
            if prefs.is_null() {
                return;
            }
            let Some(prefs_cls) = AnyClass::get(c"WKPreferences") else {
                return;
            };
            let responds: Bool = msg_send![prefs_cls, respondsToSelector: sel!(_features)];
            if !responds.as_bool() {
                return;
            }
            let responds: Bool =
                msg_send![prefs, respondsToSelector: sel!(_setEnabled:forFeature:)];
            if !responds.as_bool() {
                return;
            }
            let features: *mut AnyObject = msg_send![prefs_cls, _features];
            if features.is_null() {
                return;
            }
            let count: usize = msg_send![features, count];
            for idx in 0..count {
                let feature: *mut AnyObject = msg_send![features, objectAtIndex: idx];
                if feature.is_null() {
                    continue;
                }
                let has_key: Bool = msg_send![feature, respondsToSelector: sel!(key)];
                if !has_key.as_bool() {
                    continue;
                }
                let key: *mut AnyObject = msg_send![feature, key];
                if key.is_null() {
                    continue;
                }
                let has_utf8: Bool = msg_send![key, respondsToSelector: sel!(UTF8String)];
                if !has_utf8.as_bool() {
                    continue;
                }
                let c_ptr: *const c_char = msg_send![key, UTF8String];
                if c_ptr.is_null() {
                    continue;
                }
                if CStr::from_ptr(c_ptr).to_bytes() == b"PreferPageRenderingUpdatesNear60FPSEnabled"
                {
                    let _: () = msg_send![prefs, _setEnabled: Bool::NO, forFeature: feature];
                    state.log_line("app", "info", "已为 WKWebView 启用 120Hz 高刷渲染");
                    break;
                }
            }
        }
    });
}

#[cfg(not(target_os = "macos"))]
fn enable_high_refresh_rate(window: &tauri::WebviewWindow, state: &Arc<AppState>) {
    let _ = (window, state);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .setup(|app| {
            let paths = Paths::discover();
            let _ = paths.ensure();
            let state = AppState::new(app.handle().clone(), paths);
            app.manage(state.clone());

            state.log_line(
                "app",
                "info",
                &format!("MINA desktop {} 启动", env!("CARGO_PKG_VERSION")),
            );
            install_termination_cleanup(state.clone());

            // 解锁主窗口 WKWebView 120Hz ProMotion 渲染帧率，配合前端流式平滑器。
            if let Some(main_window) = app.get_webview_window("main") {
                enable_high_refresh_rate(&main_window, &state);
            }
            // The icon outlives the window: Settings can hide it later without
            // a restart, so the handle is kept on the state.
            if let Some(tray) = install_tray(app, state.clone()) {
                *state.tray.lock() = Some(tray);
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::log_js,
            commands::bootstrap,
            commands::refresh,
            commands::app_info,
            commands::update_settings,
            commands::providers,
            commands::provider_presets,
            commands::save_provider,
            commands::delete_provider,
            commands::test_provider,
            commands::refresh_provider_models,
            commands::set_provider_default,
            commands::switch_model,
            commands::synthesize_speech,
            commands::play_speech,
            commands::stop_speech,
            commands::chat_snapshot,
            commands::new_chat,
            commands::open_chat,
            commands::delete_chat,
            commands::rename_chat,
            commands::pin_chat,
            commands::move_chat,
            commands::set_chat_persona,
            commands::set_chat_voice,
            commands::set_chat_agent,
            commands::set_chat_permission_mode,
            commands::clear_chat,
            commands::send_message,
            commands::generate_video,
            commands::stop_message,
            commands::acp_send,
            commands::acp_cancel,
            commands::acp_stop,
            commands::acp_respond_permission,
            commands::acp_models,
            commands::acp_set_model,
            commands::workspaces,
            commands::add_workspace,
            commands::choose_workspace,
            commands::remove_workspace,
            commands::pin_workspace,
            commands::workspace_branch,
            commands::pick_images,
            commands::pick_attachments,
            commands::image_data_url,
            commands::save_pasted_image,
            commands::save_pasted_text,
            commands::save_image_as,
            commands::save_dropped_file,
            commands::paste_image_from_clipboard,
            commands::set_launch_at_login,
            commands::set_tray_icon,
            commands::open_path,
            commands::reveal_path,
            commands::delete_media,
            commands::adult_flags,
            commands::fullscreen_mode,
            commands::personas,
            commands::create_persona,
            commands::update_persona,
            commands::duplicate_persona,
            commands::delete_persona,
            commands::restore_builtin_personas,
            commands::reset_persona,
            commands::voices,
            commands::create_voice,
            commands::update_voice,
            commands::duplicate_voice,
            commands::delete_voice,
            commands::restore_builtin_voices,
            commands::reset_voice,
            commands::select_voice,
            commands::save_identity_image,
            commands::set_identity_reference,
            commands::generate_identity_portrait,
            commands::omp_status,
            commands::omp_install,
            commands::omp_check_update,
            commands::omp_update,
        ])
        .on_window_event(|window, event| {
            if window.label() == "main" {
                // 红色红绿灯只隐藏主窗口收进托盘；真正退出走托盘「退出」、
                // Cmd+Q 或 SIGTERM/SIGINT。
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building MINA");

    app.run(|app_handle, event| {
        match event {
            // 点 Dock 图标唤回应用：窗口收进托盘后没有可见窗口，这里重新显示。
            tauri::RunEvent::Reopen { .. } => {
                if let Some(window) = app_handle.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.unminimize();
                    let _ = window.set_focus();
                }
            }
            tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit => {
                if let Some(state) = app_handle.try_state::<Arc<AppState>>() {
                    state.tts_player.stop(&state);
                    state.acp.shutdown();
                    state.runtime.kill_all_now(&state);
                }
            }
            _ => {}
        }
    });
}
