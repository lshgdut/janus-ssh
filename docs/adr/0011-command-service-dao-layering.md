# ADR-0011: Command / Service / DAO Layering

## Status

Accepted · 2026-10-02 · Revised 2026-11-30 (the CLI and the local engine IPC;
`engine::bootstrap()` replaces the Tauri `setup()` hook as the assembly
point; the POSIX layer is hand-written)

## Context

When janus-ssh was a Swift/macOS app (v0.3.x), the engine had structural problems that this pattern was originally designed to fix. After the v0.4.0 pivot to Tauri, this ADR is **re-applied** as the canonical Rust architecture.

The problems:
1. The orchestrator (was `TunnelManager`, now `TunnelService`) accumulated too many responsibilities — SSH process management, state machine, backoff scheduling, orphan sweep.
2. The container held 13 leaf dependencies with no service aggregator.
3. Persistence was inconsistent — JSON repos were actors but consumed inline rather than through DAO protocols.
4. No service protocols meant tests required `#DEBUG`-only mock injection.

## Decision

The Tauri backend uses a strict three-layer split:

```
commands/  → services/  → persistence/ (DAOs)
```

**Conventions:**
- **DAOs are Send + Sync** with `async_trait`. They do pure CRUD on JSON files via `AtomicJsonStore`.
- **Services** wrap one or more DAOs and provide business logic. State-publishing services use `Arc<RwLock<…>>` (TanStack Query polls the frontend).
- **Commands** are thin `#[tauri::command]` wrappers — they get `State<'_, ServicesContainer>` and delegate to a service method.
- **Domain types** are `serde::Serialize + serde::Deserialize` with `chrono::DateTime<Utc>` and `uuid::Uuid` everywhere.
- **The command bodies are transport-agnostic.** `commands/api.rs` holds them without the Tauri types, so the Tauri commands *and* the local engine IPC server (`ipc/server.rs`) call the same functions — the GUI and the CLI cannot drift apart. The layering is unchanged: `commands → services → DAOs` on both paths.

## Rationale

**Protocol-first:** The `trait ProfileDAO: Send + Sync` abstraction lets tests inject in-memory fakes (`MockProfileDAO`) without touching disk or production paths.

**Per-capability services:** `TunnelService` is now narrowly scoped (state machine + lifecycle only). Backoff decisions are `ReconnectService`'s concern. Orphan sweeps are `ManagedPIDService`'s concern. Each is independently testable.

**`ServicesContainer` as aggregator:** Mirrors cc-switch's `AppState`. All services wire in one place — and that one place is `engine::bootstrap()` (`src-tauri/src/engine.rs`), not the Tauri `setup()` hook. The GUI's `setup()` hook *calls* `bootstrap()` and then hands the container to Tauri with `app.manage(s)`; the headless daemon (`janus-ssh serve`) calls the very same `bootstrap()`, which is what lets the engine run without a Tauri event loop.

**`unsafe` is confined to one hand-written POSIX layer.** The crate has **no `libc` dependency** — the CLI and the engine added `clap`, `dirs` and `fs2` (the cross-platform engine lock) and nothing else — so the POSIX calls the backend needs (`kill`, `setsid`, `process_is_alive`, …) are **declared by hand** in `src-tauri/src/posix.rs`. That file is the one place where the signatures are written out: one copy to get right, one place to look. Every other `unsafe` in the crate is a call *into* that layer — `SshProcessManager`'s terminate paths, `ManagedPIDService`'s orphan sweep, the daemon's `SIGTERM`, the CLI's `setsid` inside `pre_exec` — plus the Windows-only console attach in `cli/mod.rs`. Nothing else declares an `unsafe` function of its own.

## Consequences

**Good:**
- Each service is independently testable
- Adding a new capability = new DAO + new Service + new Command, all in their own files
- `AtomicJsonStore` is the single I/O primitive — backup rotation, atomic rename, envelope migration all live there
- One engine assembly point (`engine::bootstrap()`), shared by the two engine roles — the GUI and the headless daemon

**Cost:**
- More files vs a single-file monolith
- `Arc<RwLock<…>>` everywhere introduces some ceremony for state reads
- The POSIX calls are ours to get right: `posix.rs` declares `kill`, `setsid`, `process_is_alive`, … by hand, because `libc` is not on the dependency list

**Reversal:** None needed — this is the standard Tauri pattern.
