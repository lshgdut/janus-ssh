# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project

janus-ssh — a menu bar SSH tunnel manager. One **profile** = one SSH process = N local→remote port forwards.

v0.4.0 is a **Tauri 2 rewrite** (Rust backend + React 18/TypeScript frontend) of the previous Swift/macOS app, which is preserved on the `archive/swift-legacy` branch. The Rust engine is a deliberate port: nearly every Rust file carries a "Mirrors `X` from the Swift engine" comment, and the invariants below were carried over from the Swift implementation. When changing engine behaviour, check the Swift branch for the original semantics.

Canonical design docs: `docs/architecture.md` and `docs/adr/0011-0013` (layering, unified error, schema migration).

## Commands

`make help` lists the same commands as targets (`make dev`, `make test`,
`make lint`, `make ci`, `make cli ARGS="profile list"`, …) — the Makefile is
a thin wrapper, the commands below are the source of truth.

```bash
pnpm install                  # Node 22+, pnpm 10 (packageManager pinned to pnpm@10.12.3)

pnpm tauri:dev                # full app, hot reload (Vite :1420 + cargo)
pnpm tauri:build              # release bundle
pnpm dev                     # frontend only (no Tauri shell)
pnpm build                   # tsc --noEmit && vite build
pnpm lint                    # tsc --noEmit (see "ESLint is a placeholder" below)
pnpm test:run                # vitest, single shot (pnpm test = watch mode)
pnpm test:run src/lib/query  # one directory
pnpm test:run src/lib/api/profiles.test.ts   # one file
pnpm test:run -t "creates"   # filter by test name
pnpm coverage

cd src-tauri && cargo test --no-default-features   # Rust tests (what CI runs)
cd src-tauri && cargo check --all-targets
```

Rust 1.85+ and the Xcode CLT are needed for the Tauri commands. The `gui`
feature pulls in the whole Tauri dependency tree, so the headless test suite
runs with `--no-default-features`; a `gui` build also needs `dist/` to
exist (run `pnpm build` first), because `tauri::generate_context!` embeds
the frontend assets.

CI (`.github/workflows/ci.yml`) has three jobs: `cargo test --locked
--no-default-features` (ubuntu), `tsc --noEmit` + `pnpm build` (ubuntu), and
`pnpm tauri build --bundles app,dmg` (macOS). CI does **not** run vitest.

The release commands are in `scripts/release.sh` — the Makefile targets are
`make version`, `make bump`, `make release`, `make tag` and `make
changelog`. The version is written in **four** files, and that script is the
only thing that knows where: `src-tauri/Cargo.toml` (the source of truth —
`env!("CARGO_PKG_VERSION")` reads it), `src-tauri/Cargo.lock` (CI runs
`cargo test --locked`, so it has to follow), `src-tauri/tauri.conf.json`
(the bundle) and `package.json`. `scripts/release.sh show` reports the
drift, and CI runs it.

## Architecture

### Backend (`src-tauri/src/`)

The service side is three layers; the CLI and the IPC layer sit beside them.

```
commands/  →  services/  →  persistence/ (DAOs)
cli/       →  ipc/       →  the same services
```

- **`commands/`** — thin `#[tauri::command]` IPC handlers. They parse/validate UUIDs, call a service, and map `AppError → String` for transport. Every command must also be listed in the `generate_handler!` block in `gui.rs` (`src-tauri/src/gui.rs`) — that is the block the app routes them through. `commands/api.rs` holds the same bodies without the Tauri types, so the local IPC server can call them too — that is how the CLI reaches the engine.
- **`cli/`** — the clap command tree (`command.rs`) plus one module per subcommand (`profile.rs`, `tunnel.rs`, `settings.rs`, `host.rs`, `daemon.rs`). `owner.rs` decides who owns the data files; `engine_link.rs` finds a running engine or starts one.
- **`ipc/`** — the local engine transport: a Unix socket plus a token (`client.rs`, `server.rs`, `endpoint.rs`, `lock.rs`).
- **`engine.rs`** — `bootstrap()`: the one place the engine (DAOs + services + the shared process manager) is assembled.
- **`gui.rs`** — the GUI role: the Tauri shell around the engine, the `generate_handler!` block, and the GUI's log subscriber.
- **`services/`** — business logic and state. `ServicesContainer` is the aggregator: it owns the DAO traits, the service instances, and the shared `SshProcessManager`. Commands reach services via `State<'_, ServicesContainer>`.
- **`persistence/`** — DAO traits (`ProfileDAO`, `SettingsDAO`, `ManagedPIDDAO`) over `AtomicJsonStore`, which does tmp-file + fsync + rename writes, rolling backups in `backups/`, and a per-path mutex.
- **`ssh/`** — `SshCommandBuilder` assembles `/usr/bin/ssh -N -T -L …` argv; `SshProcessManager` spawns it via tokio and streams `SshEvent`s over an mpsc channel.
- **`app_paths.rs`** — the data directory (`JANUS_DATA_DIR`), computed the same way for all three roles; **`logging.rs`** — the `daemon.log` / `gui.log` files; **`posix.rs`** — the hand-declared POSIX calls (`kill`, `setsid`, `process_is_alive`, …). The crate has no `libc` dependency, so they are written out by hand — one file, one place to get the signatures right.
- **`error.rs`** — one `AppError` enum (thiserror) for the whole backend; `domain.rs` holds the serde types; `settings.rs` holds `AppSettings`.

State is held in `Arc<RwLock<…>>` / `Arc<Mutex<…>>`, not actors. `ProfileService` and `SettingsService` cache their data in memory and persist through the DAO on mutation; `SettingsService` has a diff-then-write guard so no-op updates never hit disk.

**Engine invariants** (from the Swift engine — preserve them):

1. `user_requested_stop` — `stop()` sets the flag; the observation task checks it on exit so auto-reconnect never resurrects a user-stopped tunnel.
2. `generations[id]` counter — bumped at `start()`; the observation task drops events from a previous process.
3. All stop-path state writes go through `Tunnel::mark_stopping()` / `mark_stopped()`.
4. `stopAll()` preserves diagnostics (`lastError`, `stoppedAt`).

### Three process roles (the CLI)

One binary, `janus-ssh`, dispatches on `argv[1]`:

- **GUI** (no arguments) — the Tauri shell plus the engine.
- **Headless daemon** (`serve`) — the engine and an IPC server, no shell.
  The CLI starts one on demand when a command needs a live engine.
- **CLI** (every other subcommand) — a remote control. It drives a running
  engine over the local IPC (Unix socket + token) and never touches the
  engine itself. **With no engine running it writes the data files
  directly**: it takes the engine lock (`cli/owner.rs`, `Owner::Offline`),
  and the configuration commands (`profile`, `settings`) then go through
  the DAOs in this process. So a CLI command does not always need an
  engine — `tunnel start` starts a headless daemon on demand, `tunnel stop`
  reports "not running" when there is none, and `tunnel status` falls back
  to the PID registry.

`engine::bootstrap()` is where the engine is assembled — the GUI role and
the headless daemon role both call it. **The CLI never assembles one**:
it drives a running engine over the local IPC, or, with no engine, it
works on the JSON files through the same DAO layer. **The CLI does not
spawn ssh itself** — that would drop the `generations` /
`user_requested_stop` / auto-reconnect invariants above, because they live
in the engine's observation task.

### Frontend — layered (`src/`)

```
main.tsx        QueryClientProvider + I18nextProvider
 └ App.tsx      <RouterProvider router={router} />   (4 lines)
    └ router.tsx  createBrowserRouter: / → /profiles, /hosts, /settings
       └ AppShell  sidebar + <Outlet/> + <Toaster/> + theme application
          └ features/*  view components
```

Data flows one way: **Tauri command → `lib/api/` wrapper (`invoke` + zod parse) → `lib/query/` hook (TanStack Query + toasts) → feature view.**

Conventions worth knowing:

- **zod schemas in `lib/schemas/` mirror Rust serde exactly.** Rust serializes unit enums as bare strings, so `Theme` is `["System", "Light", "Dark"]` (PascalCase), not lowercase; struct fields stay `snake_case`. Changing a Rust field name means changing the zod schema in the same commit.
- **Query keys are centralized** in `lib/query/keys.ts` (`qk.*`) — never inline a query key array.
- **Only mutation hooks call `toast.*`** (with `t()` for i18n). Views and components never toast directly.
- **Settings updates are PATCH-shaped**: `useUpdateSettings` merges the patch into the cached object and sends the full settings; the backend rejects no-op writes.
- `src/lib/api/*` command names are snake_case and must match `src-tauri/src/commands/*.rs` exactly.
- **The command *argument* names are camelCase; the payload *fields* are snake_case.**
  Tauri v2 renames a Rust parameter `profile_id` to `profileId` on the
  JavaScript side — that is the framework's default, not a choice. So
  `invoke("start_tunnel", { profileId })`, while a `Profile`'s own fields
  (`ssh_host_alias`) stay snake_case, because those are serde's. Getting it
  wrong fails at the boundary with ``invalid args `profileId` for command
  `start_tunnel` `` — and the frontend test suite cannot catch it, because
  the tests mock `invoke` and only assert the shape they were written with.
- Test files live next to their source as `*.test.ts` / `*.test.tsx`. API tests mock the IPC boundary with `vi.hoisted` + `vi.mock("@tauri-apps/api/core", …)`.
- The `SettingsView` language `<select>` has both `value` and `defaultValue` — a known React warning, logged and deferred.

## Known broken state

Verify these before assuming a command works — several are pre-existing, not caused by your change.

- **The Rust backend now compiles and has real tests** (247 of them). CI runs
  `cargo test --locked --no-default-features` — `--no-default-features` turns off the
  `gui` feature so `tauri::generate_context!` (which needs `frontendDist`) is not
  compiled; the macOS `tauri build` job still compiles the GUI with assets.
- **The on-disk format is still not interchangeable with the Swift v0.3.1 app.** The
  Swift app used camelCase keys (`sshHostAlias`, `launchAtLogin`, `profileID`,
  `theme: "system"`); this app uses snake_case (`ssh_host_alias`,
  `launch_at_login`, `profile_id`, `theme: "System"`). Different directory,
  same file names, incompatible content — `make migrate-swift` converts them.
  Tracked in `docs/known-issues.md`.
- **`ManagedPIDService::sweep_orphans` has an inverted condition** — it kills PIDs that
  are *not* alive, so orphaned ssh processes are never cleaned up. Pre-existing; not
  touched by the CLI work.
- **`ConnectionTestResult` does not round-trip in the frontend.** Rust serializes it as
  `{"Reachable":{"latency_ms":42}}` but `lib/schemas/host.ts` expects a discriminated
  union. The CLI is unaffected (both ends are Rust); the GUI path is still broken.
- **`pnpm test:run` currently exits 1 even though 78/78 tests pass** — an unhandled `AbortSignal` error is thrown asynchronously by react-router in `src/router.test.tsx`. Read the test summary, not just the exit code.
- **`pnpm lint` is `tsc --noEmit`, not ESLint.** `eslint.config.js` is a placeholder that ignores every source file; no ESLint rules are actually applied.
- **CI step logs need an authenticated `gh`** — without one the public GitHub API returns 403 for the log endpoints. Run and job conclusions are readable unauthenticated; step logs are not. Verify locally instead.

The full list — with what each one costs and how to work around it — is
`docs/known-issues.md`.

## Repo notes

- `docs/superpowers/` (plans + specs) and `.superpowers/` (SDD task briefs, reports, `progress.md` ledger) are **gitignored** local scratch — useful context on this machine, but never committed.
- The JSON store does **not** share a directory with the Swift v0.3.1 app: that app's bundle identifier was `com.lshgdut.janus-ssh`, this one's is `top.lshgdut.janus-ssh`, so the Swift app's files live in `~/Library/Application Support/com.lshgdut.janus-ssh/` and this app's in `~/Library/Application Support/top.lshgdut.janus-ssh/`. The *file names* are the same (`profiles.json` / `settings.json` / `managed_pids.json`) but **not the content**: the Swift app wrote camelCase keys, this app writes snake_case, so the two cannot read each other's files. `scripts/migrate-from-swift.mjs` converts the old files into the new format (`make migrate-swift`). `profiles.json` is wrapped in `ProfileEnvelope { version, updated_at, profiles }` (`schema_version.rs`); `settings.json` and `managed_pids.json` are stored plain.
- The engine reads the profiles into memory **once, at startup**. An app that is already running when a file changes underneath it holds the old list — and a change made through it writes that list back over the file. Restart it after a migration.
- The current branch is `feat/v0.4.0-tauri-rewrite`; `main` is the pre-rewrite line.
- Build artifacts (`dist/`, `src-tauri/target/`) are gitignored.
