use crate::app_paths;
use crate::commands;
use crate::engine;
use tauri::Manager;

/// Entry point for the GUI role — wires the Tauri shell around the engine.
pub fn run() {
    // Logging
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .try_init();

    tauri::Builder::default()
        .plugin(tauri_plugin_log::Builder::default().build())
        .plugin(tauri_plugin_os::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_shell::init())
        // NOTE: `tauri-plugin-store` uses Tauri's own `app.path().app_data_dir()`,
        // which `JANUS_DATA_DIR` does not affect. The frontend does not use
        // this plugin today — if it ever does, its location needs a decision.
        .plugin(tauri_plugin_store::Builder::default().build())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            // 用 app_paths 而不是 app.path().app_data_dir()：
            // GUI、守护进程、CLI 必须算出同一个路径。
            let app_data_dir = app_paths::app_data_dir();
            tracing::info!(app_data_dir = %app_data_dir.display(), "starting janus-ssh");

            let services = tauri::async_runtime::block_on(engine::bootstrap(&app_data_dir))
                .expect("failed to bootstrap services");

            app.manage(services);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_profiles,
            commands::create_profile,
            commands::update_profile,
            commands::delete_profile,
            commands::duplicate_profile,
            commands::list_tunnels,
            commands::start_tunnel,
            commands::stop_tunnel,
            commands::stop_all_tunnels,
            commands::list_ssh_hosts,
            commands::resolve_ssh_host,
            commands::test_ssh_connection,
            commands::get_settings,
            commands::update_settings,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
