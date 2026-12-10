use crate::app_paths;
use crate::commands;
use crate::engine;
use crate::error::AppError;
use crate::ipc;
use crate::services::services_container::ServicesContainer;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::Manager;
use tracing_subscriber::layer::SubscriberExt;

/// The event the GUI emits after every mutating IPC call.
///
/// The frontend listens for it and refreshes — a change made in a
/// terminal has to show up in the open window (spec §9.3).
const STATE_CHANGED_EVENT: &str = "janus:state-changed";

/// The menu bar's "Settings…" — the frontend navigates to the settings
/// page.
const OPEN_SETTINGS_EVENT: &str = "janus:open-settings";

/// The menu bar's "Refresh SSH Config" — the frontend re-reads the hosts.
const REFRESH_HOSTS_EVENT: &str = "janus:refresh-hosts";

/// The id of the menu bar icon.
const TRAY_ID: &str = "main";

/// The window close policy of the shell.
///
/// `general.quit_on_window_close` decides what closing the window does:
/// quit the app (the tunnels go with it), or hide the window and leave
/// the app running in the menu bar.
///
/// The policy lives in the app's state because the close request is
/// handled on the event loop's thread — a place where the async
/// settings service cannot be awaited. The setting is mirrored here
/// whenever the settings change (see [`apply_shell_settings`]).
#[derive(Clone, Default)]
struct ClosePolicy(Arc<AtomicBool>);

impl ClosePolicy {
    /// Whether closing the window quits the app.
    fn quit_on_window_close(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    /// Follow the setting.
    fn set(&self, quit_on_window_close: bool) {
        self.0.store(quit_on_window_close, Ordering::Relaxed);
        tracing::info!(
            quit_on_window_close,
            "the window close behaviour follows the setting"
        );
    }
}

/// What closing a window does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CloseAction {
    /// The app quits — the window closes, and the app goes with it.
    Quit,
    /// The window is hidden and the app keeps running in the menu bar.
    Hide,
}

/// The action a window close request gets, from the setting.
///
/// **Checked** (`quit_on_window_close`) the app quits; **unchecked** the
/// window is hidden and the app lives on.
fn close_action(quit_on_window_close: bool) -> CloseAction {
    if quit_on_window_close {
        CloseAction::Quit
    } else {
        CloseAction::Hide
    }
}

/// Handle a window close request.
///
/// The setting decides what it does:
///
/// - **Quit** — the close goes through. The window is destroyed, and
///   the last window destroyed is what ends the event loop: the app
///   quits, and the tunnels go with it (the `Exit` event stops them).
/// - **Hide** — the close is prevented and the window is hidden. The
///   app lives on in the menu bar; the icon brings the window back.
fn on_close_requested<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    label: &str,
    api: &tauri::CloseRequestApi,
) {
    // No policy means no decision was made yet — the app stays alive,
    // which is what the setting says by default.
    let quit = app
        .try_state::<ClosePolicy>()
        .map(|policy| policy.quit_on_window_close())
        .unwrap_or(false);

    match close_action(quit) {
        CloseAction::Quit => {}
        CloseAction::Hide => {
            api.prevent_close();
            if let Some(window) = app.get_webview_window(label) {
                if let Err(e) = window.hide() {
                    tracing::warn!(error = %e, "the window could not be hidden");
                }
            }
            tracing::info!("the window was closed and the app keeps running");
        }
    }
}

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
    // The split is: our own `tracing` events go to stdout **and** to the
    // app's own log file, `log` records (Tauri and its plugins) go through
    // the plugin to the plugin's log file.
    //
    // **The file half is not a luxury.** A packaged `.app` started from
    // Finder has no terminal at all — stdout and stderr go nowhere — so
    // the message that says why the window did not open would be lost, and
    // a window that silently refuses to start is a bug report nobody can
    // file. The file is opened *before* the engine lock is taken, so the
    // "the engine is busy" message lands in it as well.
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));

    let log_path = app_paths::app_data_dir().join(crate::logging::GUI_LOG_FILE);
    let file_writer = match crate::logging::open_log_file(&log_path) {
        Ok(file) => FileWriter::new(file),
        Err(e) => {
            // No log file — the terminal output still works, and a log file
            // that cannot be opened must not take the app down.
            eprintln!(
                "janus-ssh: cannot open the log file {}: {e}",
                log_path.display()
            );
            FileWriter::none()
        }
    };

    let subscriber = tracing_subscriber::registry()
        .with(filter)
        .with(tracing_subscriber::fmt::layer().with_writer(std::io::stdout))
        .with(
            tracing_subscriber::fmt::layer()
                // No escape codes in the file: it is read by a person (or
                // by `grep`), not by a terminal that renders them.
                .with_ansi(false)
                .with_writer(move || file_writer.clone()),
        );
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
            //
            // The message goes to the log file as well as to the terminal:
            // a packaged `.app` started from Finder has neither.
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

            // The window close policy lives in the app's state — the
            // close request is handled where the settings service cannot
            // be awaited. The setting fills it in below.
            app.manage(ClosePolicy::default());

            let services = tauri::async_runtime::block_on(engine::bootstrap(&app_data_dir))
                .expect("failed to bootstrap services");

            // **The orphan sweep.** The app may have crashed the last time
            // it ran: its ssh children are still alive and still holding
            // the local ports the tunnels were given. The GUI owns the
            // engine — it has held the engine lock since before the
            // window existed — so every live entry in the registry
            // belongs to a previous session and is an orphan by
            // definition. They are taken down here (spec §7.2, risk R7).
            //
            // **The sweep is not a reason to refuse to start.** A sweep
            // that failed leaves the registry as it is; the engine still
            // works.
            match tauri::async_runtime::block_on(engine::reap_live_orphans(&services)) {
                Ok(killed) => {
                    if killed > 0 {
                        tracing::info!(killed, "the orphaned ssh processes were taken down");
                    }
                }
                Err(e) => {
                    tracing::warn!(error = %e, "the orphaned ssh processes could not be taken down");
                }
            }

            // The commands reach the services through `State<ServicesContainer>`,
            // so it is the *value* that gets managed — Tauri matches managed
            // state by type. The IPC server gets a shallow copy: every
            // mutable field is already an `Arc` pointing at the same service
            // instance, so both sides drive one engine.
            app.manage(services.clone());

            // The menu bar icon follows `general.show_menu_bar_icon`.
            // The icon itself was built before the app started (the setup
            // hook runs on the event loop's first tick, after `build`),
            // so it is already there — only the visibility is left.
            tauri::async_runtime::block_on(apply_shell_settings(
                app.handle(),
                &services,
            ));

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
            commands::list_projects,
            commands::create_project,
            commands::update_project,
            commands::delete_project,
            commands::reorder_projects,
            commands::assign_profiles,
            commands::start_project,
            commands::stop_project,
            commands::list_tunnels,
            commands::start_tunnel,
            commands::stop_tunnel,
            commands::stop_all_tunnels,
            commands::list_ssh_hosts,
            commands::resolve_ssh_host,
            commands::test_ssh_connection,
            commands::get_settings,
            // Not `commands::update_settings`: the shell has to know
            // about one thing the command does not — the menu bar icon
            // follows `general.show_menu_bar_icon`.
            update_settings,
        ])
        .build(tauri::generate_context!())
        .expect("error while building the tauri application");

    // The menu bar icon. Built here rather than from `tauri.conf.json`:
    // the config's `app.trayIcon` creates an icon with no menu and no
    // click handler — there was nothing to click, and the app icon used
    // as a template image renders as a solid blob (a template image is a
    // silhouette: only the alpha channel counts).
    if let Err(e) = build_tray(&app) {
        tracing::error!(error = %e, "the menu bar icon could not be created");
    }

    app.run(move |app, event| match event {
        // **The window close request.** The setting decides what it does:
        // quit the app, or hide the window and leave the app running in
        // the menu bar.
        //
        // Without this the close goes through, the last window is
        // destroyed, and the runtime ends the event loop — the app
        // quits, whatever `quit_on_window_close` says.
        tauri::RunEvent::WindowEvent {
            label,
            event: tauri::WindowEvent::CloseRequested { api, .. },
            ..
        } => on_close_requested(app, &label, &api),
        // The Dock icon: the app was activated with no visible window —
        // the window was closed, not the app. Bring it back.
        #[cfg(target_os = "macos")]
        tauri::RunEvent::Reopen { .. } => show_main_window(app),
        // `Exit` is the "the app is really going away" event.
        // `ExitRequested` is **not** the place for the cleanup: it can be
        // prevented (`api.prevent_exit()`), and a registration that is
        // removed while the app keeps running would leave the CLI talking
        // to an engine it cannot find.
        //
        // A process that is killed outright never gets here — the
        // registration it leaves behind is stale, and the next CLI probe
        // removes it (spec §7.2).
        tauri::RunEvent::Exit => {
            remove_engine_registration(&run_dir);
            // **The tunnels go with the app.** They are its children: an
            // ssh that stays alive after the app is gone keeps the local
            // ports the tunnels were given, and it looks like a tunnel
            // nobody owns. (Spec §11 R1: the tunnels die with the GUI.)
            stop_the_tunnels(app);
        }
        _ => {}
    });
}

/// The menu bar icon and its menu.
///
/// The icon is a **template image** — a black silhouette with an alpha
/// channel, which macOS renders in the right colour for the menu bar it
/// sits in. The app icon cannot be used for this: it is a coloured
/// squircle, and as a template it would show up as a filled blob.
///
/// The artwork is the Janus mark (two arcs facing each other around a
/// dot), the same design the Swift app drew at runtime and the same one
/// its app icon carries. It has to fill the canvas: macOS scales a status
/// item to the height of the menu bar, so an icon that only fills half of
/// its canvas ends up half the size of the one next to it.
///
/// The menu is what makes the icon worth clicking: a left click opens it.
/// It lists the running tunnels at the top — the Swift app's popover had
/// the same section, and a menu bar app has nowhere else to say "one of
/// them is up".
fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    use tauri::tray::TrayIconBuilder;

    let menu = build_menu(app.handle(), &[])?;

    let tray = TrayIconBuilder::with_id(TRAY_ID)
        .icon(tauri::image::Image::from_bytes(include_bytes!(
            "../icons/tray-icon.png"
        ))?)
        .icon_as_template(true)
        .menu(&menu)
        .tooltip("Janus SSH")
        // A left click opens the menu — the same as every other macOS
        // menu bar app.
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => show_main_window(app),
            "settings" => {
                show_main_window(app);
                emit_to_frontend(app, OPEN_SETTINGS_EVENT);
            }
            "refresh" => emit_to_frontend(app, REFRESH_HOSTS_EVENT),
            "quit" => app.exit(0),
            // The running tunnels are menu items of their own — their id
            // carries the profile's uuid, and clicking one stops it.
            id if id.starts_with(RUNNING_PREFIX) => {
                if let Some(profile_id) = id.strip_prefix(RUNNING_PREFIX) {
                    stop_tunnel(app, profile_id);
                }
            }
            _ => {}
        })
        .build(app)?;

    // **The icon has to be kept alive.** `TrayIcon` is reference-counted
    // and the menu bar entry goes away when the last handle is dropped —
    // and `build()` hands back the only one.
    app.manage(tray);

    // The menu has to follow the tunnels: the running ones are listed in
    // it. The engine's state changes on its own (an ssh dies, a reconnect
    // is scheduled), so the menu is rebuilt when the list changes.
    spawn_menu_watcher(app.handle().clone());

    tracing::info!("the menu bar icon was created");
    Ok(())
}

/// A running tunnel's menu item id — the profile's uuid behind this
/// prefix.
const RUNNING_PREFIX: &str = "running:";

/// One running tunnel, as the menu shows it.
struct RunningTunnel {
    profile_id: String,
    name: String,
    state: String,
}

/// Build the tray menu.
///
/// The running tunnels come first — that is the one thing a menu bar app
/// has to say at a glance. There is deliberately **no "Start All"**: it
/// would start profiles that fight over the same local ports, and it was
/// never used.
fn build_menu(
    app: &tauri::AppHandle,
    running: &[RunningTunnel],
) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{IsMenuItem, Menu, MenuItem, PredefinedMenuItem};

    let mut running_items: Vec<MenuItem<tauri::Wry>> = Vec::new();
    if running.is_empty() {
        running_items.push(MenuItem::with_id(
            app,
            "no-running",
            "No active tunnels",
            false,
            None::<&str>,
        )?);
    } else {
        for tunnel in running {
            // The bullet is the state — a native menu cannot colour a
            // row, and macOS renders a leading dot as "here".
            running_items.push(MenuItem::with_id(
                app,
                format!("{RUNNING_PREFIX}{}", tunnel.profile_id),
                format!("● {}  ({})", tunnel.name, tunnel.state),
                true,
                None::<&str>,
            )?);
        }
    }

    let separator = PredefinedMenuItem::separator(app)?;
    let open = MenuItem::with_id(app, "open", "Open Application", true, Some("CmdOrCtrl+1"))?;
    let settings = MenuItem::with_id(app, "settings", "Settings…", true, Some("CmdOrCtrl+Comma"))?;
    let refresh = MenuItem::with_id(app, "refresh", "Refresh SSH Config", true, Some("CmdOrCtrl+R"))?;
    let separator_end = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, Some("CmdOrCtrl+Q"))?;

    let mut items: Vec<&dyn IsMenuItem<tauri::Wry>> = Vec::new();
    for item in &running_items {
        items.push(item);
    }
    items.push(&separator);
    items.push(&open);
    items.push(&settings);
    items.push(&refresh);
    items.push(&separator_end);
    items.push(&quit);

    Menu::with_items(app, &items)
}

/// Rebuild the tray menu when the running tunnels change.
///
/// The engine owns the tunnel states, and they change on their own — an
/// ssh exits, a reconnect is scheduled, a stop times out. Nothing tells
/// the shell about it, so the list is polled; it is an in-memory map, so
/// the poll is cheap.
fn spawn_menu_watcher(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut last: Option<Vec<(String, String)>> = None;
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;

            let Some(tray) = app.tray_by_id(TRAY_ID) else {
                return; // the app is going away
            };
            // The engine is not up yet on the first ticks.
            let Some(state) = app.try_state::<ServicesContainer>() else {
                continue;
            };

            let profiles = state.profile_service.read().await.list().await;
            let tunnels = state.tunnel_service.list().await;

            let running: Vec<RunningTunnel> = tunnels
                .iter()
                .filter(|t| t.state != crate::domain::TunnelState::Stopped)
                .map(|t| RunningTunnel {
                    profile_id: t.profile_id.to_string(),
                    name: profiles
                        .iter()
                        .find(|p| p.id == t.profile_id)
                        .map(|p| p.name.clone())
                        .unwrap_or_else(|| t.profile_id.to_string()),
                    state: format!("{:?}", t.state),
                })
                .collect();

            // Only rebuild when something actually changed — a new menu
            // object on every tick would fight the one the user has open.
            let summary: Vec<(String, String)> = running
                .iter()
                .map(|t| (t.profile_id.clone(), t.state.clone()))
                .collect();
            if last.as_ref() == Some(&summary) {
                continue;
            }
            last = Some(summary);

            match build_menu(&app, &running) {
                Ok(menu) => {
                    if let Err(e) = tray.set_menu(Some(menu)) {
                        tracing::warn!(error = %e, "the menu bar menu could not be replaced");
                    } else {
                        tracing::info!(running = running.len(), "the menu bar menu was rebuilt");
                    }
                }
                Err(e) => tracing::warn!(error = %e, "the menu bar menu could not be built"),
            }
        }
    });
}

/// Stop one tunnel — the menu's running items stop the tunnel they name.
fn stop_tunnel(app: &tauri::AppHandle, profile_id: &str) {
    let handle = app.clone();
    let profile_id = profile_id.to_string();
    tauri::async_runtime::spawn(async move {
        let state = handle.state::<ServicesContainer>();
        let Ok(uuid) = uuid::Uuid::parse_str(&profile_id) else {
            return;
        };
        if let Err(e) = state.tunnel_service.stop(uuid).await {
            tracing::warn!(error = %e, "the tunnel did not stop");
        }
        emit_to_frontend(&handle, STATE_CHANGED_EVENT);
    });
}

/// Tell the frontend something happened that it has to react to.
fn emit_to_frontend(app: &tauri::AppHandle, event: &str) {
    use tauri::Emitter;
    let _ = app.emit(event, ());
}

/// Bring the main window to the front.
fn show_main_window(app: &tauri::AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();
}

/// The shell's reactions to the settings.
///
/// Two of them are shell concerns — the service knows nothing about
/// them: the menu bar icon's visibility, and what closing the window
/// does.
async fn apply_shell_settings(app: &tauri::AppHandle, services: &ServicesContainer) {
    let settings = services.settings_service.read().await.get().await;
    apply_tray_visibility(app, settings.general.show_menu_bar_icon);
    apply_close_behavior(app, settings.general.quit_on_window_close);
}

/// The menu bar icon follows `general.show_menu_bar_icon`.
///
/// The setting was there from the start and did nothing: the icon was
/// always there, whatever the setting said.
fn apply_tray_visibility(app: &tauri::AppHandle, visible: bool) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        tracing::warn!("the menu bar icon was not found");
        return;
    };
    if let Err(e) = tray.set_visible(visible) {
        tracing::warn!(error = %e, "the menu bar icon's visibility could not be changed");
    } else {
        tracing::info!(visible, "the menu bar icon's visibility follows the setting");
    }
}

/// The window close behaviour follows `general.quit_on_window_close`.
///
/// **Checked** it means: closing the window quits the app, and the
/// tunnels go with it. **Unchecked** it means: closing the window hides
/// it and the app keeps running in the menu bar.
fn apply_close_behavior(app: &tauri::AppHandle, quit_on_window_close: bool) {
    match app.try_state::<ClosePolicy>() {
        Some(policy) => policy.set(quit_on_window_close),
        None => tracing::warn!("the window close policy is not managed"),
    }
}

/// `update_settings`, plus the things the shell has to know about.
///
/// The command itself is a thin wrapper over the service — this adds the
/// menu bar icon's visibility and the window close behaviour, which are
/// shell concerns and not the service's business.
#[tauri::command]
async fn update_settings(
    state: tauri::State<'_, ServicesContainer>,
    settings: crate::settings::AppSettings,
    app: tauri::AppHandle,
) -> Result<(), String> {
    commands::api::update_settings(state.inner(), settings)
        .await
        .map_err(|e| e.to_string())?;
    apply_shell_settings(&app, state.inner()).await;
    Ok(())
}

/// Stop the tunnels on the way out.
///
/// The ssh processes are the app's children, and they must not outlive
/// it: an ssh that is left behind holds the local ports the tunnels were
/// given, and the next engine finds it as an orphan — but the port is
/// taken until then (spec §11 R1: the tunnels die with the GUI).
///
/// The routine does the work — the graceful stop first, the hard kill
/// for the ones that refuse.
fn stop_the_tunnels(app: &tauri::AppHandle) {
    // `try_state`, not `state`: this runs on the way out, and a panic
    // here would keep the app from exiting at all.
    let Some(services) = app.try_state::<ServicesContainer>() else {
        return;
    };
    match tauri::async_runtime::block_on(engine::stop_every_tunnel(&services)) {
        Ok(count) => tracing::info!(count, "the tunnels were stopped"),
        Err(e) => {
            tracing::warn!(error = %e, "some tunnels did not stop — they were killed");
        }
    }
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
        Some(Box::new(move |method: &str| {
            use tauri::Emitter;
            let _ = app_handle.emit(STATE_CHANGED_EVENT, ());
            // The menu bar icon follows a setting — a change made in a
            // terminal has to reach it too.
            if method == ipc::method::UPDATE_SETTINGS {
                let handle = app_handle.clone();
                tauri::async_runtime::spawn(async move {
                    if let Some(state) = handle.try_state::<ServicesContainer>() {
                        apply_shell_settings(&handle, state.inner()).await;
                    }
                });
            }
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

/// The file half of the GUI's tracing output.
///
/// The file is optional — a log file that cannot be opened must not take
/// the app down — and a write that fails is dropped: the terminal half of
/// the output must not break because the file half did.
#[derive(Clone)]
struct FileWriter {
    file: Option<Arc<Mutex<std::fs::File>>>,
    /// Whether a failed write has already been reported.
    complained: Arc<AtomicBool>,
}

impl FileWriter {
    fn new(file: std::fs::File) -> Self {
        Self {
            file: Some(Arc::new(Mutex::new(file))),
            complained: Arc::new(AtomicBool::new(false)),
        }
    }

    fn none() -> Self {
        Self {
            file: None,
            complained: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl Write for FileWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let Some(file) = &self.file else {
            return Ok(buf.len());
        };
        // A poisoned lock must not silence the log: the file is still
        // writable, and the poison is a leftover of a panic elsewhere.
        let mut file = file.lock().unwrap_or_else(|e| e.into_inner());
        // The failure is said once — a log file that cannot be written is
        // worth saying, but not worth saying on every event.
        if file.write_all(buf).is_err() && !self.complained.swap(true, Ordering::Relaxed) {
            eprintln!("janus-ssh: cannot write to the log file");
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The message that explains a refusal to start has to reach the log
    /// file — a packaged `.app` has no terminal to print it on.
    #[test]
    fn the_log_file_gets_what_the_writer_is_given() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gui.log");
        let file = crate::logging::open_log_file(&path).unwrap();
        let mut writer = FileWriter::new(file);

        writer.write_all(b"the engine is busy\n").unwrap();

        let written = std::fs::read_to_string(&path).unwrap();
        assert!(written.contains("the engine is busy"), "got: {written}");
    }

    /// No log file is not a reason to lose the output.
    #[test]
    fn a_writer_without_a_file_keeps_the_output() {
        let mut writer = FileWriter::none();

        writer.write_all(b"anything\n").unwrap();
    }

    /// The setting decides what closing the window does.
    ///
    /// This is the regression guard for the bug the setting was born
    /// with: it was stored, shown in the settings page and settable from
    /// the CLI — and nothing ever read it, so closing the window always
    /// quit the app.
    #[test]
    fn the_close_action_follows_the_setting() {
        assert_eq!(close_action(true), CloseAction::Quit);
        assert_eq!(close_action(false), CloseAction::Hide);
    }

    /// The mirror the close handler reads is the setting, not a
    /// hardcoded value.
    #[test]
    fn the_close_behaviour_mirror_follows_the_setting() {
        let policy = ClosePolicy::default();

        policy.set(true);
        assert!(policy.quit_on_window_close());
        assert_eq!(
            close_action(policy.quit_on_window_close()),
            CloseAction::Quit
        );

        policy.set(false);
        assert!(!policy.quit_on_window_close());
        assert_eq!(
            close_action(policy.quit_on_window_close()),
            CloseAction::Hide
        );
    }

    /// What closing the main window did.
    #[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
    struct CloseOutcome {
        /// The close request reached the shell.
        requested: bool,
        /// The app was asked to quit — the last window was destroyed.
        quit: bool,
    }

    /// What the mock app's event loop reported.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Step {
        /// The event loop is running.
        Ready,
        /// The close request reached the shell.
        CloseRequested,
        /// The app was asked to quit.
        ExitRequested,
    }

    /// Close the main window of a mock app and report what happened.
    ///
    /// The mock runtime behaves like the real one here: a close request
    /// that is not prevented destroys the window, and the last window
    /// destroyed asks the app to quit. That ask is what "the app
    /// quits" means — the event loop ends when it is not prevented.
    fn close_the_main_window(quit_on_window_close: bool) -> CloseOutcome {
        use std::sync::mpsc;
        use std::time::Duration;
        use tauri::test::{mock_builder, mock_context, noop_assets};

        let app = mock_builder()
            .build(mock_context(noop_assets()))
            .expect("the mock app could not be built");
        let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("the mock window could not be built");

        // The policy the shell would have read out of the settings.
        let policy = ClosePolicy::default();
        policy.set(quit_on_window_close);
        app.manage(policy.clone());

        // The mock runtime's event loop runs in its own thread: it only
        // ends when the app exits, and a test that waits for that would
        // hang when the app is supposed to stay alive.
        let (tx, rx) = mpsc::channel();
        let runner = std::thread::spawn(move || {
            app.run(move |app, event| match event {
                tauri::RunEvent::Ready => {
                    let _ = tx.send(Step::Ready);
                }
                tauri::RunEvent::WindowEvent {
                    label,
                    event: tauri::WindowEvent::CloseRequested { api, .. },
                    ..
                } => {
                    on_close_requested(app, &label, &api);
                    let _ = tx.send(Step::CloseRequested);
                }
                tauri::RunEvent::ExitRequested { .. } => {
                    let _ = tx.send(Step::ExitRequested);
                }
                _ => {}
            });
        });

        // The runtime only queues window messages once its loop runs, so
        // the close waits for it. The wait is bounded: a test that hangs
        // is worse than a test that fails.
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(10)).ok(),
            Some(Step::Ready),
            "the mock app did not start"
        );

        // The close request the red button produces.
        window.close().expect("the close request could not be sent");

        let mut outcome = CloseOutcome::default();
        // The close request reaches the shell. The mock runtime sleeps a
        // second per iteration, so the waits are generous.
        if let Ok(Step::CloseRequested) = rx.recv_timeout(Duration::from_secs(10)) {
            outcome.requested = true;
        }
        // Did the app ask to quit? It only does when the window was
        // really closed.
        if let Ok(Step::ExitRequested) = rx.recv_timeout(Duration::from_secs(2)) {
            outcome.quit = true;
        }

        // The app is still running in the "hide" case — the mock's loop
        // only ends when the app exits, so the window is destroyed to
        // let it finish.
        if !outcome.quit {
            let _ = window.destroy();
        }
        let _ = runner.join();

        outcome
    }

    /// Closing the window must not take the app down when the setting
    /// says so — the window goes away, the app lives on in the menu
    /// bar.
    ///
    /// This is the regression guard for the bug the setting was born
    /// with: it was stored, shown in the settings page and settable from
    /// the CLI — and nothing ever read it, so closing the window always
    /// quit the app.
    #[test]
    fn closing_the_window_keeps_the_app_alive_when_the_setting_is_off() {
        let outcome = close_the_main_window(false);

        assert!(outcome.requested, "the close request never reached the shell");
        assert!(
            !outcome.quit,
            "closing the window asked the app to quit, whatever the setting said"
        );
    }

    /// Checked, the close goes through and the app quits with it.
    #[test]
    fn closing_the_window_quits_the_app_when_the_setting_is_on() {
        let outcome = close_the_main_window(true);

        assert!(outcome.requested, "the close request never reached the shell");
        assert!(
            outcome.quit,
            "closing the window did not ask the app to quit"
        );
    }
}
