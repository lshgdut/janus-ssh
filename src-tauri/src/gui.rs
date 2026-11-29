use crate::app_paths;
use crate::commands;
use crate::engine;
use crate::error::AppError;
use crate::ipc;
use crate::services::services_container::ServicesContainer;
use std::path::Path;
use std::sync::Arc;
use tauri::Manager;

/// The event the GUI emits after every mutating IPC call.
///
/// The frontend listens for it and refreshes — a change made in a
/// terminal has to show up in the open window (spec §9.3).
const STATE_CHANGED_EVENT: &str = "janus:state-changed";

/// Entry point for the GUI role — wires the Tauri shell around the engine.
pub fn run() {
    // Logging.
    //
    // There is exactly ONE global `log` logger in a process, and
    // `tauri-plugin-log` installs it (that is what writes the log file). So
    // the subscriber is installed by hand instead of through
    // `tracing_subscriber::fmt().try_init()`: `try_init` also installs
    // `tracing-log`'s `LogTracer`, which would take the global `log` logger
    // first and make the plugin fail to start ("attempted to set a logger
    // after the logging system was already initialized").
    //
    // The split is: our own `tracing` events go to stdout, `log` records
    // (Tauri and its plugins) go through the plugin to the log file.
    let subscriber = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .finish();
    // Fails only if a global subscriber is already installed — nothing we can
    // do about it, and it must not take the app down.
    let _ = tracing::subscriber::set_global_default(subscriber);

    // Only one process may own the engine (spec §4.2). The lock is taken
    // **before** the window exists: an engine that is already running must
    // not be joined by a second one — two owners would mean two writers
    // for the same files, and the CLI would have no way to tell whose
    // engine it is talking to.
    //
    // The lock is held for the whole lifetime of the app: `_lock` is a
    // binding, so it is dropped — and the lock released — only when this
    // function returns.
    let run_dir = app_paths::run_dir();
    let _lock = match ipc::lock::EngineLock::try_acquire(&run_dir) {
        Ok(lock) => lock,
        Err(e) => {
            // The user has to know *who* is in the way and what to do about
            // it — a window that silently refuses to start is a bug report
            // nobody can file.
            let message = ipc::lock::busy_message(&run_dir);
            tracing::error!(error = %e, "{message}");
            eprintln!("janus-ssh: {message}");
            std::process::exit(1);
        }
    };

    let app = tauri::Builder::default()
        .plugin(
            tauri_plugin_log::Builder::default()
                // `plugins.log` was removed from tauri.conf.json — the v2
                // plugin has no config type (its `TauriPlugin<R>` config
                // parameter defaults to `()`), so a config entry makes the
                // app panic at startup. The level is set here instead.
                .level(tauri_plugin_log::log::LevelFilter::Info)
                .build(),
        )
        .plugin(tauri_plugin_os::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_shell::init())
        // NOTE: `tauri-plugin-store` uses Tauri's own `app.path().app_data_dir()`,
        // which `JANUS_DATA_DIR` does not affect. The frontend does not use
        // this plugin today — if it ever does, its location needs a decision.
        // It also has no global configuration (each store's settings come from
        // its own `StoreBuilder`), which is why `tauri.conf.json` carries no
        // `plugins.store` entry.
        .plugin(tauri_plugin_store::Builder::default().build())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            // 用 app_paths 而不是 app.path().app_data_dir()：
            // GUI、守护进程、CLI 必须算出同一个路径。
            let app_data_dir = app_paths::app_data_dir();
            tracing::info!(app_data_dir = %app_data_dir.display(), "starting janus-ssh");

            let services = tauri::async_runtime::block_on(engine::bootstrap(&app_data_dir))
                .expect("failed to bootstrap services");

            // The commands reach the services through `State<ServicesContainer>`,
            // so it is the *value* that gets managed — Tauri matches managed
            // state by type. The IPC server gets a shallow copy: every
            // mutable field is already an `Arc` pointing at the same service
            // instance, so both sides drive one engine.
            app.manage(services.clone());

            // The CLI drives the same engine over local IPC. Tell the
            // frontend so the open window refreshes instead of showing
            // stale data.
            //
            // `block_on` — the socket bind needs a Tokio reactor, and the
            // setup hook runs on the main thread, outside any runtime.
            // The registration is written before this returns, so the CLI
            // can find the window as soon as it is up.
            let handle = app.handle().clone();
            let services_for_ipc = Arc::new(services);
            if let Err(e) =
                tauri::async_runtime::block_on(spawn_ipc_server(services_for_ipc, handle))
            {
                // The window still works on its own — but the CLI cannot
                // reach it, and it will say so rather than write the files
                // behind the engine's back (the lock is still held).
                tracing::error!(error = %e, "the local IPC server did not start");
            }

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
        .build(tauri::generate_context!())
        .expect("error while building the tauri application");

    app.run(move |_app, event| {
        // `Exit` is the "the app is really going away" event.
        // `ExitRequested` is **not** the place for the cleanup: it can be
        // prevented (`api.prevent_exit()`), and a registration that is
        // removed while the app keeps running would leave the CLI talking
        // to an engine it cannot find.
        //
        // A process that is killed outright never gets here — the
        // registration it leaves behind is stale, and the next CLI probe
        // removes it (spec §7.2).
        if matches!(event, tauri::RunEvent::Exit) {
            remove_engine_registration(&run_dir);
        }
    });
}

/// Start the local IPC server for the GUI role.
///
/// The daemon role does the same thing in `cli/daemon.rs`; the difference
/// is that the GUI pushes a `janus:state-changed` event to the frontend
/// after every mutating call, so a change made in a terminal shows up in
/// the open window (spec §9.3).
///
/// **Must run inside a Tokio runtime** — binding the socket registers it
/// with the reactor, and the setup hook runs on the main thread, outside
/// any runtime.
#[cfg(unix)]
async fn spawn_ipc_server(
    engine: Arc<ServicesContainer>,
    app_handle: tauri::AppHandle,
) -> Result<(), AppError> {
    use crate::ipc::server::serve;

    let run_dir = app_paths::run_dir();

    let on_mutated: Option<Box<dyn Fn(&str) + Send + Sync>> =
        Some(Box::new(move |_method: &str| {
            use tauri::Emitter;
            let _ = app_handle.emit(STATE_CHANGED_EVENT, ());
        }));

    // The engine lock is held, so nobody else can own the engine and the
    // socket is ours to take. `bind_unix` still refuses to steal a socket
    // somebody is listening on: a leftover file from an engine that was
    // killed is removed, a live one is not.
    let (listener, ctx) = ipc::server::register(engine, ipc::role::GUI, &run_dir, on_mutated)?;

    tauri::async_runtime::spawn(async move {
        // The sender has to outlive the server: a `watch` receiver whose
        // senders are all gone reports "changed" as an error, and the
        // accept loop would take that for a shutdown.
        let (_shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
        serve(listener, ctx, shutdown_rx).await;
    });
    Ok(())
}

/// There is no IPC transport on this platform yet (spec §5.1) — the CLI
/// cannot reach this window, so there is nothing to serve.
#[cfg(not(unix))]
async fn spawn_ipc_server(
    _engine: Arc<ServicesContainer>,
    _app_handle: tauri::AppHandle,
) -> Result<(), AppError> {
    tracing::warn!("this platform has no IPC transport — the CLI cannot reach this window");
    Ok(())
}

/// Remove the GUI's IPC registration on the way out.
///
/// The endpoint file and the socket belong to this process alone — the
/// engine lock is still held while this runs, so nobody can have taken
/// them over. Leaving them behind would make the CLI believe an engine is
/// running (spec §4.2).
fn remove_engine_registration(run_dir: &Path) {
    if let Err(e) = ipc::endpoint::remove_registration(run_dir) {
        tracing::warn!(error = %e, "could not remove the engine registration");
    }
}
