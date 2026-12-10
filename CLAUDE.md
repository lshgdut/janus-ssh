# CLAUDE.md

This file is the rulebook for working in this repository: how the code is
laid out, what may be done, and what may not. It deliberately holds **no
counts and no status reports** — those go stale. What is currently broken
lives in `docs/known-issues.md`.

## Project

janus-ssh — a menu bar SSH tunnel manager. One **profile** = one SSH process
= N local→remote port forwards.

The app is a **Tauri 2** project: a Rust backend, a React/TypeScript
frontend. It is a rewrite of the previous Swift/macOS app, which is
preserved on the `archive/swift-legacy` branch. The Rust engine is a
deliberate port: nearly every Rust file carries a "Mirrors `X` from the
Swift engine" comment. **When changing engine behaviour, check the Swift
branch for the original semantics** — the invariants below came from there.

Design docs: `docs/architecture.md` and `docs/adr/`.

## Commands

`make help` lists the developer commands as targets. The Makefile is a thin
wrapper; the commands it wraps are the source of truth.

```bash
pnpm install                  # dependencies
pnpm tauri:dev                # the app, hot reload (Vite + cargo)
pnpm tauri:build              # the release bundle
pnpm dev                      # the frontend only
pnpm build                    # typecheck + bundle the frontend
pnpm lint                     # typecheck — **not** ESLint (see the rules)
pnpm test:run                 # the frontend tests, single shot
pnpm test:run src/lib/query   # one directory
pnpm test:run -t "creates"    # filter by test name
pnpm coverage

cd src-tauri && cargo test --no-default-features
cd src-tauri && cargo check --all-targets
```

Rules for building and testing:

- The Rust tests run with `--no-default-features`. The `gui` feature pulls
  in the whole Tauri dependency tree and needs `dist/` to exist — a `gui`
  build embeds the frontend assets, so build the frontend first.
- **`.github/workflows/` is the reference for what has to pass.** Read the
  workflows instead of trusting a summary here.
- The release commands live in `scripts/release.sh` (`make version`,
  `make bump`, `make release`, `make tag`, `make changelog`). The version
  is written in `src-tauri/Cargo.toml` (the source of truth —
  `env!("CARGO_PKG_VERSION")` reads it), `src-tauri/Cargo.lock`,
  `src-tauri/tauri.conf.json` and `package.json`; that script is the only
  thing that knows where, and `scripts/release.sh show` reports drift.

## Architecture

### Backend (`src-tauri/src/`)

The service side is three layers; the CLI and the IPC layer sit beside them
and reach the same services.

```
commands/  →  services/  →  persistence/ (DAOs)
cli/       →  ipc/       →  the same services
```

- **`commands/`** — thin `#[tauri::command]` handlers: parse, validate,
  call a service, map `AppError → String`. Every command must also be
  listed in the `generate_handler!` block in `gui.rs` — that is the block
  the app routes them through. `commands/api.rs` holds the same bodies
  without the Tauri types, so the local IPC server can call them too —
  that is how the CLI reaches the engine.
- **`cli/`** — the clap command tree (`command.rs`) plus one module per
  subcommand (`profile.rs`, `tunnel.rs`, `settings.rs`, `host.rs`,
  `project.rs`, `daemon.rs`). `owner.rs` decides who owns the data files;
  `engine_link.rs` finds a running engine or starts one.
- **`ipc/`** — the local engine transport: a Unix socket plus a token
  (`client.rs`, `server.rs`, `endpoint.rs`, `lock.rs`).
- **`engine.rs`** — `bootstrap()`: the one place the engine (DAOs + services
  + the shared process manager) is assembled.
- **`gui.rs`** — the GUI role: the Tauri shell around the engine, the
  `generate_handler!` block, the menu bar icon, and the GUI's log
  subscriber.
- **`services/`** — business logic and state. `ServicesContainer` is the
  aggregator: it owns the DAO traits, the service instances, and the shared
  `SshProcessManager`. Commands reach services via
  `State<'_, ServicesContainer>`.
- **`persistence/`** — DAO traits (`ProfileDAO`, `ProjectDAO`,
  `SettingsDAO`, `ManagedPIDDAO`) over `AtomicJsonStore`, which does
  tmp-file + fsync + rename writes, rolling backups in `backups/`, and a
  per-path mutex.
- **`ssh/`** — `SshCommandBuilder` assembles `/usr/bin/ssh -N -T -L …` argv;
  `SshProcessManager` spawns it via tokio and streams `SshEvent`s over an
  mpsc channel.
- **`app_paths.rs`** — the data directory (`JANUS_DATA_DIR`), computed the
  same way for every role; **`logging.rs`** — the `daemon.log` / `gui.log`
  files; **`posix.rs`** — the hand-declared POSIX calls (`kill`, `setsid`,
  `process_is_alive`, …). The crate has no `libc` dependency, so they are
  written out by hand — one file, one place to get the signatures right.
- **`error.rs`** — one `AppError` enum (thiserror) for the whole backend;
  `domain.rs` holds the serde types; `settings.rs` holds `AppSettings`.

State is held in `Arc<RwLock<…>>` / `Arc<Mutex<…>>`, not actors.
`ProfileService`, `ProjectService` and `SettingsService` cache their data
in memory and persist through the DAO on mutation; `SettingsService` has a
diff-then-write guard so no-op updates never hit disk.

**Engine invariants** (from the Swift engine — preserve them):

1. `user_requested_stop` — `stop()` sets the flag; the observation task
   checks it on exit so auto-reconnect never resurrects a user-stopped
   tunnel.
2. `generations[id]` counter — bumped at `start()`; the observation task
   drops events from a previous process.
3. All stop-path state writes go through `Tunnel::mark_stopping()` /
   `mark_stopped()`.
4. `stopAll()` preserves diagnostics (`lastError`, `stoppedAt`).

### Three process roles (the CLI)

One binary, `janus-ssh`, dispatches on `argv[1]`:

- **GUI** (no arguments) — the Tauri shell plus the engine.
- **Headless daemon** (`serve`) — the engine and an IPC server, no shell.
  The CLI starts one on demand when a command needs a live engine.
- **CLI** (every other subcommand) — a remote control. It drives a running
  engine over the local IPC (Unix socket + token). **With no engine running
  it writes the data files directly**: it takes the engine lock
  (`cli/owner.rs`, `Owner::Offline`), and the configuration commands
  (`profile`, `settings`, `project`) then go through the DAOs in this
  process. So a CLI command does not always need an engine — `tunnel start`
  starts a headless daemon on demand, `tunnel stop` reports "not running"
  when there is none, and `tunnel status` falls back to the PID registry.
  The `project` subcommand manages the projects (`add`, `edit`, `rm`,
  `assign`, `unassign`, `list`, `show`); `profile add` and `profile list`
  take `--project`.

### Frontend — layered (`src/`)

```
main.tsx        QueryClientProvider + I18nextProvider
 └ App.tsx      <RouterProvider router={router} />
    └ router.tsx  createBrowserRouter: / → /profiles, /hosts, /settings
       └ AppShell  sidebar + <Outlet/> + <Toaster/> + theme application
          └ features/*  view components
```

Data flows one way: **Tauri command → `lib/api/` wrapper (`invoke` + zod
parse) → `lib/query/` hook (TanStack Query + toasts) → feature view.**

A `Profile` carries a nullable `project_id` — the project it belongs to.
The projects live in their own file (`projects.json`), the profiles in
`profiles.json`; the two are separate documents, and the profile list is
grouped by project in the frontend.

## Rules

### Backend

- **Commands are thin.** Parse/validate, call the service, map the error.
  Business logic belongs in the service — never in the command, and never
  in the view.
- **The engine is assembled in exactly one place**, `engine::bootstrap()`.
  The GUI role and the daemon role call it. **The CLI never assembles one.**
- **The CLI never spawns ssh itself.** The observation task in the engine
  owns the `generations` / `user_requested_stop` / auto-reconnect
  invariants; spawning ssh outside that task drops them.
- **One `AppError` enum** for the whole backend. Do not invent a
  per-module error type.
- **No `libc` dependency.** The POSIX calls live in `posix.rs`, written by
  hand — keep them there rather than pulling in a crate.
- **The data directory is computed once**, in `app_paths.rs`, and every
  role uses it. `JANUS_DATA_DIR` overrides it for tests and for a second
  instance.
- The Swift app and this app do **not** share a data directory (the bundle
  identifiers differ) and cannot read each other's files (the key styles
  differ). `make migrate-swift` converts them — do not hand-edit the JSON.
- `profiles.json` is wrapped in `ProfileEnvelope { version, updated_at,
  profiles }` (`schema_version.rs`); `projects.json` is wrapped in
  `ProjectEnvelope { version, updated_at, projects }` with its **own**
  version constant — the two files version independently. `settings.json`
  and `managed_pids.json` are stored plain. Do not change an envelope's
  shape without a migration.

### Frontend

- **zod schemas in `lib/schemas/` mirror Rust serde exactly.** Rust
  serializes unit enums as bare strings, so `Theme` is
  `["System", "Light", "Dark"]` (PascalCase), not lowercase; struct fields
  stay `snake_case`. Changing a Rust field name means changing the zod
  schema in the same commit.
- **The command *argument* names are camelCase; the payload *fields* are
  snake_case.** Tauri v2 renames a Rust parameter `profile_id` to
  `profileId` on the JavaScript side — that is the framework's default, not
  a choice. So `invoke("start_tunnel", { profileId })`, while a `Profile`'s
  own fields (`ssh_host_alias`) stay snake_case, because those are serde's.
  Getting it wrong fails at the boundary with ``invalid args `profileId`
  for command `start_tunnel` ``.
- **Command names are snake_case** and must match
  `src-tauri/src/commands/*.rs` exactly.
- **Query keys are centralized** in `lib/query/keys.ts` (`qk.*`) — never
  inline a query key array.
- **Only mutation hooks call `toast.*`** (with `t()` for i18n). Views and
  components never toast directly.
- **Settings updates are PATCH-shaped**: `useUpdateSettings` merges the
  patch into the cached object and sends the full settings; the backend
  rejects no-op writes.
- **The frontend tests mock the IPC boundary** (`vi.hoisted` +
  `vi.mock("@tauri-apps/api/core", …)`), so they can only assert the
  shape they were written with — they cannot catch a wrong argument name.
  Assert the names the Rust side actually expects.
- Test files live next to their source as `*.test.ts` / `*.test.tsx`.
- `pnpm lint` is a typecheck, not ESLint: `eslint.config.js` is a
  placeholder that ignores every source file, so **no lint rule is actually
  applied** — do not rely on it to catch anything.
- The UI language is an i18next concern, not an engine one: it lives in
  the webview's local storage (`src/lib/language.ts`), not in
  `settings.json`.

### Boundaries

- **The engine reads the profiles into memory once, at startup.** An app
  that is already running holds the old list, and a change made through it
  writes that list back over the file. Restart the app after changing a
  file underneath it.
- The GUI's host-test path does not round-trip
  (`ConnectionTestResult`); the CLI path is the working one.
- `docs/superpowers/` and `.superpowers/` are **gitignored** local scratch
  — useful on this machine, never committed.
- Build artifacts (`dist/`, `src-tauri/target/`) are gitignored.

## Known rough edges

`docs/known-issues.md` lists what is currently broken or limited, with what
each one costs and how to work around it. **Check it before assuming a
command works**, and add an entry when you leave something broken.
