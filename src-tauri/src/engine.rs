use crate::error::AppError;
use crate::persistence::atomic_json_store::AtomicJsonStore;
use crate::persistence::managed_pid_dao::{JsonManagedPIDDAO, ManagedPIDDAO};
use crate::persistence::profile_dao::{JsonProfileDAO, ProfileDAO};
use crate::persistence::project_dao::{JsonProjectDAO, ProjectDAO};
use crate::persistence::settings_dao::{JsonSettingsDAO, SettingsDAO};
use crate::services::services_container::ServicesContainer;
use crate::ssh::ssh_process_manager::{SshProcessManager, SshProcessManaging};
use std::path::Path;
use std::sync::Arc;
use tracing::warn;

/// Build the engine — DAOs, services and the shared SSH process manager.
///
/// This is the single place where the engine is assembled. The GUI role and
/// the headless daemon role both call it, which is what lets the engine run
/// without a Tauri event loop.
pub async fn bootstrap(app_data_dir: &Path) -> Result<ServicesContainer, AppError> {
    let store = AtomicJsonStore::new(app_data_dir).await?;

    let profile_dao: Arc<dyn ProfileDAO> = Arc::new(JsonProfileDAO::new(store.clone()));
    let settings_dao: Arc<dyn SettingsDAO> = Arc::new(JsonSettingsDAO::new(store.clone()));
    let project_dao: Arc<dyn ProjectDAO> = Arc::new(JsonProjectDAO::new(store.clone()));
    let managed_pid_dao: Arc<dyn ManagedPIDDAO> = Arc::new(JsonManagedPIDDAO::new(store));

    let ssh_manager: Arc<dyn SshProcessManaging> = Arc::new(SshProcessManager::new());

    let services = ServicesContainer::bootstrap(
        profile_dao,
        settings_dao,
        managed_pid_dao,
        project_dao,
        ssh_manager,
    )
    .await?;

    // **The dead entries of the registry are pruned when the engine
    // starts.** The registry may carry the entries of an engine that died
    // — a crash, a reboot — and the processes those entries name are
    // gone. Pruning them here is what keeps a stale entry from refusing
    // every later start: offline the registry is the only authority, and
    // nothing else would ever clear it.
    //
    // **Only the dead ones.** Pruning is safe wherever it happens: it
    // never signals anything. *Killing* the live ones is not — that is
    // [`reap_live_orphans`], and it belongs to the process that owns the
    // engine.
    if let Err(e) = services.managed_pid_service.prune_dead_entries().await {
        // A sweep that failed is not a reason to refuse to start: the
        // registry is still readable, and the engine still works.
        warn!(error = %e, "the pid registry could not be pruned");
    }

    Ok(services)
}

/// Stop every tunnel the engine owns — the app is going away.
///
/// The ssh processes are the engine's children: they must not outlive
/// it. An ssh that is left behind keeps the local ports the tunnels were
/// given, and it looks like a tunnel nobody owns — the next engine finds
/// it as an orphan, but the port is taken until then.
///
/// The **graceful** path comes first — `SIGTERM`, and `SIGKILL` for the
/// ones that do not go away. It is bounded: a stop gives up after eight
/// seconds, and the tunnels are stopped one after the other.
///
/// The hard kill is the last resort: the app is going away either way,
/// and a process that outlives it is a port that stays taken.
///
/// Returns the number of tunnels that were stopped — and the error of
/// the first one that refused, if any.
pub async fn stop_every_tunnel(services: &ServicesContainer) -> Result<usize, AppError> {
    match services.tunnel_service.stop_all().await {
        Ok(count) => Ok(count),
        Err(e) => {
            // The engine is going away either way — but the processes
            // that did not stop would stay behind, holding their ports.
            services.ssh_manager.terminate_all().await.ok();
            Err(e)
        }
    }
}

/// The orphan sweep — kill the ssh processes that are still alive.
///
/// The app crashed, its ssh children are still running, and they are still
/// holding the local ports the tunnels were given. A fresh engine has to
/// take them down — otherwise the port stays taken and the next start
/// fails with "address already in use" (the Swift engine's `sweep`).
///
/// **Only a process that owns the engine may call this.** The caller
/// holds the engine lock (`engine.lock`), so nobody else can own the
/// engine, and every live entry in the registry belongs to a **previous**
/// session: by definition an orphan. The CLI's offline path must not call
/// it — there, a live entry may belong to a tunnel that is still
/// forwarding, and killing it would break a running tunnel. That path
/// prunes the dead entries instead
/// ([`ManagedPIDService::prune_dead_entries`]).
///
/// Returns the number of processes that were killed.
pub async fn reap_live_orphans(services: &ServicesContainer) -> Result<usize, AppError> {
    services.managed_pid_service.reap_live_orphans().await
}
