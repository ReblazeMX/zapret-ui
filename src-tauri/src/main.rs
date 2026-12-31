#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autoselect;
mod config;
mod diagnostics;
mod doh;
mod elevation;
mod engine_settings;
mod error;
mod helper;
mod ipc;
mod logging;
mod monitor;
mod paths;
mod perf;
mod service;
mod service_ops;
mod state;
mod strategies;
mod tester;
mod tray;
mod updater;
mod voice;
mod voice_media;
mod watchdog;

use std::sync::Arc;
use tauri::Manager;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--broker") {
        let code = match args.get(pos + 1) {
            Some(dir) => elevation::run_broker(std::path::Path::new(dir)),
            None => 1,
        };
        std::process::exit(code);
    }
    if let Some(pos) = args.iter().position(|a| a == "--helper") {
        let code = match args.get(pos + 1) {
            Some(dir) => helper::run(std::path::Path::new(dir)),
            None => 1,
        };
        std::process::exit(code);
    }

    let mut config = config::AppConfig::load();
    if config.zapret_dir.is_none() {
        let default = paths::default_zapret_dir();
        if paths::is_valid_zapret_dir(&default) {
            config.zapret_dir = Some(default.to_string_lossy().to_string());
            let _ = config.save();
        }
    }
    if let Some(dir) = &config.zapret_dir {
        let path = std::path::Path::new(dir);
        if paths::is_valid_zapret_dir(path) {
            let _ = strategies::ensure_ui_strategies(path);
        }
    }
    let start_minimized = config.start_minimized;
    let state = Arc::new(state::AppState::new(config));
    let setup_state = state.clone();

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            tray::show_main(app);
        }))
        .plugin(
            tauri_plugin_log::Builder::new()
                .level(log::LevelFilter::Info)
                .target(tauri_plugin_log::Target::new(
                    tauri_plugin_log::TargetKind::Folder {
                        path: paths::logs_dir()
                            .unwrap_or_else(|_| std::env::temp_dir().join("zapret-ui-logs")),
                        file_name: Some("zapret-ui".into()),
                    },
                ))
                .target(tauri_plugin_log::Target::new(
                    tauri_plugin_log::TargetKind::Stdout,
                ))
                .build(),
        )
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(state)
        .setup(move |app| {
            let handle = app.handle().clone();
            tray::build(&handle)?;
            if start_minimized {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.hide();
                }
            }
            watchdog::spawn(handle.clone(), setup_state);
            let poll_handle = handle.clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    let _ = ipc::emit_status(&poll_handle).await;
                    elevation::touch_broker();
                    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                }
            });
            // When the app starts while the zapret service is already running,
            // probe real availability right away (system DNS may be poisoned,
            // so the probe resolves hosts through DoH).
            let probe_handle = handle.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                if let Ok(status) = service::query_status() {
                    if status.state == "RUNNING" && status.winws_running {
                        ipc::probe_availability(&probe_handle).await;
                    }
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<Arc<state::AppState>>();
                if state
                    .close_to_tray
                    .load(std::sync::atomic::Ordering::SeqCst)
                {
                    let _ = window.hide();
                    api.prevent_close();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            ipc::get_config,
            ipc::set_config,
            ipc::get_status,
            ipc::get_availability,
            ipc::get_voice_media,
            ipc::start_traffic_monitor,
            ipc::stop_traffic_monitor,
            ipc::get_traffic_stats,
            ipc::validate_zapret_folder,
            ipc::set_zapret_dir,
            ipc::download_pack,
            ipc::list_strategies,
            ipc::connect,
            ipc::disconnect,
            ipc::remove_services,
            ipc::auto_connect,
            ipc::test_strategy,
            ipc::run_ps_tests,
            ipc::test_all_strategies,
            ipc::cancel_operation,
            ipc::get_engine_settings,
            ipc::set_game_filter,
            ipc::set_youtube_ws,
            ipc::set_check_updates,
            ipc::set_ipset_mode,
            ipc::get_fakes,
            ipc::replace_fake,
            ipc::run_diagnostics,
            ipc::fix_diag,
            ipc::check_pack_update,
            ipc::update_pack,
            ipc::update_ipset,
            ipc::get_hosts_diff,
            ipc::apply_hosts,
            ipc::get_test_cache,
            ipc::import_bat,
            ipc::clear_discord_cache,
            ipc::get_log_history,
            ipc::open_logs_folder,
            ipc::list_files,
            ipc::open_list_file,
            ipc::open_url,
            ipc::get_app_version,
            ipc::prepare_for_update,
            ipc::restart_strategy,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Zapret UI");
}
