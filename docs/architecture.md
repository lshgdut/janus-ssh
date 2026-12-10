# Janus SSH — Architecture

> **Status:** v0.4.0 — Tauri 2 rewrite (Rust + React), plus a CLI and a
> headless engine daemon. Swift implementation preserved on the
> `archive/swift-legacy` branch.

## One binary, three roles

`janus-ssh` dispatches on `argv[1]` (`src-tauri/src/main.rs:8`,
`cli/mod.rs:221`):

| Role | How it is started | What it is |
|---|---|---|
| **GUI** | `janus-ssh` with no arguments | the Tauri shell (`gui.rs`) around the engine |
| **Headless daemon** | `janus-ssh serve` | the engine plus an IPC server, no window (`cli/daemon.rs`) |
| **CLI** | `janus-ssh profile\|tunnel\|settings\|host\|daemon …` | a remote control for the engine (`cli/`) |

```
     janus-ssh serve (daemon)      janus-ssh (no arguments)
               │                            │
               └────────────┬───────────────┘
                            ▼
              ┌────────────────────────┐
              │  the engine            │
              │  engine::bootstrap()   │
              └────────────────────────┘
                            ▲
                            │  unix socket + token (ipc/)
              ┌────────────────────────┐
              │  the CLI               │
              │  a remote control      │
              └────────────────────────┘
```

The **engine** — the DAOs, the services and the shared
`SshProcessManager` — is assembled in exactly one place:
`engine::bootstrap()` (`engine.rs`). The GUI role and the headless daemon
role both call it, which is what lets the engine run without a Tauri event
loop.

**The CLI never assembles an engine.** It drives a running one over the
local IPC, and when there is none it works on the JSON files through the
same DAO layer (`cli/profile.rs`, `cli/settings.rs`). It never spawns ssh
itself: the tunnel invariants below (the `generations` counter,
`user_requested_stop`, auto-reconnect) live in the engine's observation
task, so a CLI that spawned ssh on its own would drop them. The *tunnel*
commands therefore start an engine when they need one — `tunnel start`
starts a headless daemon on demand — while the *configuration* commands
(`profile`, `settings`) do not need one at all.

## Engine ownership: one writer at a time

Two processes can want to write the same files. Exactly one of them may —
two writers mean a silent fork. The protocol is three files in
`<data_dir>/run/`:

| File | What it is |
|---|---|
| `engine.lock` | the ownership lock (`ipc/lock.rs`). `flock` (Unix) / `LockFileEx` (Windows) via `fs2`; the kernel releases it when the process dies, so there is no stale lock to clean up. The run directory is made `0700` before the lock file is opened. |
| `engine.json` | the registration (`ipc/endpoint.rs`): the engine's pid, its role (`gui` / `daemon`), the socket address and the **auth token**. Written atomically (tmp file + rename), mode `0600`. |
| `engine.sock` | the Unix domain socket the IPC server listens on (`ipc/server.rs`), mode `0600`. |

The rules:

- An **engine role** — the GUI, the daemon — takes the lock and holds it
  for its whole lifetime, then binds the socket and writes the
  registration. A second engine cannot start: the lock says "busy", and
  the message names the process in the way (`ipc/lock.rs:107`).
- The **CLI** probes the registration first (`cli/engine_link.rs:95`). If an
  engine answers, the CLI drives it over the socket. If not, the CLI takes
  the lock itself (`cli/owner.rs:53`) and works on the files directly —
  the `Owner::Offline` branch.
- The endpoint file is deleted **only** when nothing is listening on the
  socket. A broken handshake, a wrong token and a version mismatch all mean
  "an engine is there": the registration stays, and the CLI refuses to
  write.

Every mutating call is authenticated: the client presents the token in its
`Hello` frame, and the server checks it before it says anything else (the
token check in `ipc/server.rs`'s `handle_connection`). The frames are
newline-delimited JSON (the frame codec in `ipc/mod.rs`); the method
vocabulary lives in `ipc/mod.rs`'s `method` module.

## The three layers

```
┌─────────────────────────────────────────────┐
│  commands/ (Tauri)      ipc/ (local socket) │  ← transport
│  thin handlers          dispatch            │
└───────────────┬─────────────────────────────┘
                │
                ▼
┌─────────────────────────────────────────────┐
│               Services                       │  ← business logic
│                                               │
│   ProfileService, TunnelService,             │
│   ReconnectService, ManagedPIDService,       │
│   SSHConfigService, SettingsService          │
└───────────────┬─────────────────────────────┘
                │
                ▼
┌─────────────────────────────────────────────┐
│               DAOs                           │  ← persistence
│                                               │
│   ProfileDAO    → profiles.json    (envelope)│
│   ProjectDAO    → projects.json    (envelope)│
│   SettingsDAO   → settings.json    (plain)   │
│   ManagedPIDDAO → managed_pids.json (plain)  │
│                                               │
│   All four go through AtomicJsonStore:        │
│   - atomic write (tmp + fsync + rename)      │
│   - backup rotation (rolling 10)             │
│   - a per-path mutex                          │
└─────────────────────────────────────────────┘
```

`commands/api.rs` holds the command bodies **without** the Tauri types, so
the IPC server calls exactly the same code the Tauri commands do (see
`ipc/server.rs`'s `dispatch`). The GUI and the CLI therefore cannot drift
apart.

`ServicesContainer` (`services/services_container.rs:29`) is the aggregator:
it owns the DAO traits, the service instances and the shared
`SshProcessManager`. The GUI reaches it as Tauri managed state; the IPC
server holds the same container behind an `Arc`, so both sides drive one
engine.

## The rest of the crate

| Module | What it is |
|---|---|
| `engine.rs` | `bootstrap()` — the one place the engine is assembled — plus the orphan sweep the engine runs when it starts. |
| `app_paths.rs` | the **only** entry point to the data directory: `app_data_dir()` and `run_dir()`. `JANUS_DATA_DIR` overrides it. All three roles go through it, so all three agree where the data lives. |
| `posix.rs` | the handful of POSIX calls the backend needs — `kill`, `setsid`, `process_is_alive`, `process_exe_path`, `is_process_group_leader` — **declared by hand**, because the crate has no `libc` dependency. One copy, so there is one place to get the signatures right. |
| `logging.rs` | a file-backed `tracing` subscriber, also written by hand (there is no `tracing-subscriber` outside the GUI build): `daemon.log` and `gui.log`, rotated at 1 MiB. |
| `gui.rs` | the GUI role: the Tauri shell, the `generate_handler!` block, the engine lock, the IPC server, the GUI's log. |
| `cli/` | the clap command tree (`command.rs`) plus one module per subcommand. `owner.rs` decides who owns the data files; `engine_link.rs` finds a running engine or starts one. |
| `ipc/` | the local engine transport: a Unix socket plus a token (`client.rs`, `server.rs`, `endpoint.rs`, `lock.rs`). |
| `ssh/` | `SshCommandBuilder` assembles the argv; `SshProcessManager` spawns it and streams its events. |
| `error.rs` | one `AppError` enum (thiserror) for the whole backend. |
| `domain.rs`, `settings.rs` | the serde types. |

## The files on disk

```
<data_dir>/
├── profiles.json       { "version": 2, "updated_at": "…", "profiles": [ … ] }
├── projects.json       { "version": 1, "updated_at": "…", "projects": [ … ] }
├── settings.json       the settings — plain
├── managed_pids.json   the pid registry — plain
├── backups/            the rolling backups
└── run/                engine.lock, engine.json, engine.sock
```

**`profiles.json` and `projects.json` are wrapped in an envelope.**
`ProfileEnvelope` (`schema_version.rs`) is `{ version, updated_at, profiles }`
and `ProjectEnvelope` is `{ version, updated_at, projects }`: the payload
lives under the named key, and `version` and `updated_at` have defaults, so
a hand-written file without them still loads. `profiles.json` has a
migration chain (`migrate_profiles`) — a V1 file loads and is brought up to
V2, which added `Profile::project_id`. `projects.json` has only ever had
one version, so it has no chain.
`settings.json` and `managed_pids.json` are stored **plain** — no envelope,
no version, no migration chain.

## Frontend

React 18 + TypeScript + Vite + Tailwind + TanStack Query. State flow:

```
[ Tauri Command ] → [ TanStack Query cache ] → [ React component ]
                                                       │
                                                       ▼
                                            [ invoke() mutation ] ──┐
                                                                    │
        ┌───────────────────────────────────────────────────────────┘
        ▼
[ Tauri Command ] → [ Service ] → [ DAO ] → [ Atomic write ] → [ disk ]
```

## Key invariants (preserved from the Swift engine)

1. **`userRequestedStop` defense** — `stop()` sets the flag; the observation task checks it on exit to prevent auto-reconnect from re-launching a user-stopped tunnel
2. **`generations[id]` counter** — bumped at `start()`; the observation task drops stale events from previous processes
3. **`Tunnel.markStopping()/markStopped()` single convention** — all stop-path state writes go through these helpers
4. **`stopAll()` preserves diagnostics** — `.error` and `.stopped` tunnels keep their `lastError` / `stoppedAt`
5. **Atomic JSON persistence** — `tmp + fsync + rename` + rolling backups, never corrupt on crash
6. **Schema envelope** — `ProfileEnvelope { version, updated_at, profiles }` and `ProjectEnvelope { version, updated_at, projects }`; `settings.json` and `managed_pids.json` are plain

## Cross-cutting concerns

- **Errors:** `AppError` (thiserror enum) → a flat string for the Tauri transport, a structured `WireError` for the local IPC
- **Persistence:** `AtomicJsonStore` with a per-path `Mutex` for concurrent writes
- **Process supervision:** `SshProcessManager` tracks the live PIDs in a `tokio::sync::Mutex`; a tunnel is stopped with `SIGTERM` first and `SIGKILL` after a grace period, and the process group goes with it when the ssh child leads one
- **i18n:** `i18next` with `zh-CN` and `en` catalogs

See `docs/adr/` for the reasoning behind each layer.
