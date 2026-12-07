pub mod commands;
pub mod config;
pub mod fs_utils;
pub mod models;
pub mod node_env;
pub mod plugins;
pub mod process;
pub mod registry;
pub mod state;
pub mod updater;

use crate::commands::startup_trash_cleanup;
use crate::state::AppState;
use crate::updater::cleanup_old_exe;
use std::sync::Arc;
use tauri::{Emitter, Manager, WindowEvent};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    cleanup_old_exe();
    let state = Arc::new(AppState::new());
    let state_for_setup = state.clone();

    tauri::Builder::default()
        .manage(state)
        .setup(move |app| {
            let handle = app.handle().clone();
            startup_trash_cleanup(handle.clone(), state_for_setup.clone());

            if let Some(win) = app.get_webview_window("main") {
                let win_state = state_for_setup.clone();
                let win_handle = handle.clone();
                win.on_window_event(move |event| {
                    if let WindowEvent::CloseRequested { api, .. } = event {
                        let skip = *win_state.skip_close_prompt.lock().unwrap();
                        if !skip && win_state.running_count() > 0 {
                            api.prevent_close();
                            let count = win_state.running_count();
                            let _ = win_handle.emit("close-requested", count);
                        }
                    }
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_bootstrap,
            commands::get_instances_list,
            commands::get_versions_list,
            commands::get_free_port_cmd,
            commands::set_theme,
            commands::set_registry,
            commands::fetch_registry_versions,
            commands::test_registry_speed,
            commands::test_all_registries_speed,
            commands::scan_nodes,
            commands::set_default_node,
            commands::browse_node_exe,
            commands::browse_directory,
            commands::check_start_conflict,
            commands::start_instance,
            commands::stop_instance,
            commands::open_instance_web,
            commands::create_instance,
            commands::add_source_instance,
            commands::remove_instance,
            commands::check_port,
            commands::edit_instance_port,
            commands::set_instance_node,
            commands::set_instance_home_mode,
            commands::sync_desktop_models,
            commands::open_instance_folder,
            commands::open_data_root,
            commands::open_versions_root,
            commands::set_versions_dir,
            commands::open_log_file,
            commands::import_local_instances,
            commands::install_version,
            commands::get_version_usage,
            commands::remove_version,
            commands::get_plugin_migration_context,
            commands::start_plugin_migration,
            commands::check_app_update,
            commands::apply_app_update,
            commands::restart_app,
            commands::get_running_count,
            commands::confirm_app_exit,
        ])
        .run(tauri::generate_context!())
        .expect("error while running dsh-launcher-rs");
}
