mod checkpoint;
mod checks;
mod git_ops;
mod mcp;
mod pi;
mod pi_models;
mod pi_sessions;
mod policy;
mod release;
mod rules;
mod search;
mod workspace;
mod worktree;

use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(pi::PiState::default())
        .plugin(tauri_plugin_opener::init())
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { .. } = event
                && let Some(state) = window.app_handle().try_state::<pi::PiState>()
            {
                state.stop_all();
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
            workspace::workspace_open_external,
            policy::policy_get,
            policy::policy_set,
            policy::policy_audit_append,
            policy::policy_audit_list,
            policy::policy_audit_clear,
            policy::policy_paths,
            checkpoint::checkpoint_create,
            checkpoint::checkpoint_list,
            checkpoint::checkpoint_restore,
            checkpoint::checkpoint_diff,
            checkpoint::checkpoint_revert_patch,
            checks::checks_get,
            checks::checks_detect,
            checks::checks_save,
            checks::checks_run,
            search::search_files,
            search::search_text,
            git_ops::git_stage,
            git_ops::git_unstage,
            git_ops::git_commit,
            git_ops::git_branches,
            git_ops::git_checkout,
            git_ops::git_push,
            worktree::worktree_create,
            worktree::worktree_list,
            mcp::mcp_config_get,
            mcp::mcp_config_save,
            rules::rules_get,
            rules::rules_save,
            release::check_update
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
