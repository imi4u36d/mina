mod pi;
mod pi_models;
mod pi_sessions;
mod workspace;

use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(pi::PiState::default())
        .plugin(tauri_plugin_opener::init())
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { .. } = event {
                if let Some(state) = window.app_handle().try_state::<pi::PiState>() {
                    state.stop_all();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            pi::pi_info,
            pi::pi_start,
            pi::pi_request,
            pi::pi_write,
            pi::pi_status,
            pi::pi_stop,
            pi::pi_stop_all,
            pi_sessions::pi_list_sessions,
            pi_sessions::pi_delete_session,
            pi_models::sync_pi_backends,
            workspace::workspace_default_dir,
            workspace::workspace_list_dir,
            workspace::workspace_pick_folder,
            workspace::workspace_git_summary,
            workspace::workspace_git_diff,
            workspace::workspace_read_file,
            workspace::workspace_open_external
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}