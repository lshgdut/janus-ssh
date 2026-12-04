# Janus SSH

A menu bar SSH tunnel manager built with **Tauri 2** (Rust + React).

> **Note:** As of v0.4.0, janus-ssh is a complete rewrite from the original Swift/macOS app. The legacy Swift implementation is preserved on the `archive/swift-legacy` branch and tagged `swift-v0.3.1-final` for reference.

## What it does

Janus SSH lets you manage **SSH port-forward profiles** — each profile maps to one SSH process that forwards N local ports to remote endpoints. Key features:

- **Profile-centric UI** — one profile = one SSH process = N port forwards
- **CLI** — `janus-ssh profile|tunnel|settings|host|daemon …` for scripting
- **Host inspection from the CLI** — `janus-ssh host list` discovers the hosts in `~/.ssh/config` (with `Include` recursion), `janus-ssh host test <alias>` tests the connection to one. The GUI's hosts view is still a placeholder.
- **Auto-reconnect** — exponential backoff (1s → 30s) on SSH exit
- **Stale-PID cleanup** — the app drops the registry entries of processes that are gone when it starts (it does *not* kill orphaned ssh processes — see `docs/known-issues.md`)
- **Theme** — system / light / dark via Tauri's window theming
- **Cross-platform** — macOS, Windows, Linux (single binary)
- **Atomic JSON persistence** — the same directory and file names as the legacy Swift app, but **not** the same file format (see [Migration from the Swift app](#migration-from-the-swift-app))

## Tech stack

- **Backend:** Rust 1.85+, Tauri 2.1, tokio, serde, thiserror, tracing
- **Frontend:** React 18, TypeScript 5.6, Vite 5, Tailwind CSS, Radix UI, TanStack Query
- **State management:** TanStack Query (server state) + Zustand (UI state)
- **i18n:** i18next (zh-CN, en)
- **Persistence:** JSON files (atomic write + envelope + backup rotation)
- **Process management:** tokio::process + custom SSH subprocess supervision

## Architecture

Three-layer backend (Command/Service/DAO) with a React frontend, plus a CLI
and a headless engine daemon that drive the same engine over a local socket:

```
src-tauri/src/                  Rust backend
├── main.rs                     # the entry point — argv[1] decides GUI or CLI
├── lib.rs                      # the module list
├── gui.rs                      # the GUI role — the Tauri shell + the commands
├── engine.rs                   # where the engine is assembled
├── app_paths.rs                # the only entry point to the data directory
├── posix.rs                    # the hand-written POSIX calls (no libc)
├── logging.rs                  # the hand-written file-backed log subscriber
├── error.rs                    # AppError (thiserror)
├── settings.rs                 # AppSettings struct
├── schema_version.rs           # declarative migration envelope
├── domain.rs                   # Profile / Tunnel / SshHost / ManagedPID
├── persistence/                # DAO layer
│   ├── atomic_json_store.rs    # atomic write + backup + envelope
│   ├── profile_dao.rs
│   ├── settings_dao.rs
│   └── managed_pid_dao.rs
├── services/                   # business logic
│   ├── services_container.rs   # service aggregator
│   ├── profile_service.rs
│   ├── tunnel_service.rs       # lifecycle + state machine
│   ├── reconnect_service.rs    # backoff scheduling
│   ├── managed_pid_service.rs  # stale-PID cleanup
│   ├── ssh_config_service.rs   # ~/.ssh/config parsing + tests
│   └── settings_service.rs
├── commands/                   # Tauri IPC handlers
│   ├── api.rs                  # the command bodies (transport-agnostic)
│   ├── profile.rs
│   ├── tunnel.rs
│   ├── ssh_config.rs
│   └── settings.rs
├── cli/                        # the command-line interface
│   ├── command.rs              # the clap command tree
│   ├── profile.rs  tunnel.rs  settings.rs  host.rs
│   ├── daemon.rs               # the headless engine
│   ├── owner.rs                # who owns the data files
│   └── engine_link.rs          # finding / starting the engine
├── ipc/                        # the local engine IPC (Unix socket + token)
│   ├── client.rs  server.rs  endpoint.rs  lock.rs
└── ssh/                        # SSH subprocess layer
    ├── ssh_command_builder.rs
    └── ssh_process_manager.rs

src/                            React frontend
├── main.tsx                    # bootstrap (TanStack Query + i18n)
├── App.tsx                     # sidebar + views
├── components/                 # shadcn/ui primitives
├── features/                   # profiles / hosts / settings / tunnel-log
├── lib/
│   ├── api/                    # typed Tauri command wrappers
│   ├── query/                  # TanStack Query hooks
│   └── schemas/                # zod schemas
└── i18n/                       # i18next catalogs (en, zh)
```

## CLI

The same binary doubles as a command-line interface. `janus-ssh` with no
arguments starts the menu bar app; with a subcommand it is a remote
control for the engine.

| Command | What it does |
|---|---|
| `janus-ssh profile list` | every profile |
| `janus-ssh profile show <name\|id>` | one profile in detail |
| `janus-ssh profile add --name <name> --host <alias> [--forward <spec>]` | create a profile |
| `janus-ssh profile edit <name\|id> --set <key>=<value>` | change a profile |
| `janus-ssh profile duplicate <name\|id>` | copy a profile |
| `janus-ssh profile rm <name\|id> [--yes]` | delete a profile |
| `janus-ssh tunnel start <name\|id>` | start a tunnel |
| `janus-ssh tunnel stop <name\|id>` | stop a tunnel |
| `janus-ssh tunnel stop-all` | stop every tunnel |
| `janus-ssh tunnel status` | what is running |
| `janus-ssh settings show` | the current settings |
| `janus-ssh settings set <key>=<value>` | change a setting |
| `janus-ssh host list` | the hosts in `~/.ssh/config` |
| `janus-ssh host test <alias>` | test the connection to a host |
| `janus-ssh daemon status` | is an engine running? |
| `janus-ssh daemon stop` | stop the headless daemon |

A `--forward` spec is `local_port:remote_port`,
`local_port:remote_host:remote_port` or
`local_host:local_port:remote_host:remote_port`; it can be given more than
once. `profile edit` and `profile add` take `--set <key>=<value>` for the
scalar fields (`name`, `ssh_host_alias`, `behavior.enabled`,
`behavior.auto_reconnect`, `behavior.auto_start`), and `profile edit` also
takes `--add-forward` / `--remove-forward`.

```bash
janus-ssh profile add --name prod --host bastion \
    --forward 8080:db.internal:5432        # create a profile
janus-ssh profile edit prod --set behavior.auto_reconnect=false
janus-ssh tunnel start prod                # start a tunnel
janus-ssh tunnel status                    # what is running
janus-ssh tunnel stop prod                 # stop a tunnel
janus-ssh settings set general.theme=Dark
janus-ssh daemon status                    # is an engine running?
```

- With the app open, the CLI talks to it over a local socket — one engine
  owns the tunnels, so the GUI and the CLI always agree.
- With the app closed, the tunnel commands start a headless daemon on
  demand and shut it down when it goes idle; the configuration commands
  work on the files directly.
- `--json` on any read command prints machine-readable output.
- Exit codes: `0` success, `1` runtime error, `2` usage error.

On macOS the CLI is the app's own binary — the one inside the bundle. It
keeps the name it has in `Cargo.toml` (`janus-ssh`), **not** the product
name ("Janus SSH"), so the symlink is:

```bash
sudo ln -sf "/Applications/Janus SSH.app/Contents/MacOS/janus-ssh" \
      /usr/local/bin/janus-ssh
```

`/usr/local/bin` is root-owned on macOS, hence the `sudo`. `make install-app`
installs the app and prints this line for you.

The CLI's limits — the ones that are still true today — are listed in
[`docs/known-issues.md`](docs/known-issues.md).

## Development

Every command below is also a `make` target — `make help` lists them all.

| Command | What it does |
|---|---|
| `make install` | install the frontend dependencies (frozen lockfile, like CI) |
| `make dev` | run the app with hot reload (Vite + Rust) |
| `make build` | build the release app bundle (.app) |
| `make dmg` | build the distributable disk image (the .dmg people download) |
| `make test` | the Rust tests and the frontend tests |
| `make test-rust` | the Rust tests only (headless — no Tauri, no webkit) |
| `make lint` | typecheck the frontend and lint the Rust |
| `make fmt` | format the Rust and the frontend |
| `make ci` | exactly what CI runs |
| `make cli ARGS="profile list"` | run the CLI |
| `make doctor` | check that the toolchain is there |
| `make clean` | remove the build artifacts |

The raw commands, if you would rather not go through make:

```bash
# Install dependencies
pnpm install

# Run in dev mode (hot reload)
pnpm tauri:dev

# Build release binary
pnpm tauri:build

# Build the disk image (the .dmg the release ships)
make dmg

# Run Rust tests
cd src-tauri && cargo test --no-default-features

# Run frontend tests
pnpm test:run
```

> **Rust tests:** the crate has a `gui` feature that pulls in the whole Tauri
> dependency tree (which needs `libwebkit2gtk-4.1-dev` on Linux). Run the
> headless test suite with
> `cd src-tauri && cargo test --no-default-features` — that is what CI does.
> A plain `cargo build` also needs `dist/` to exist (run `pnpm build` first),
> because `tauri::generate_context!` embeds the frontend assets.

> **App icons:** the seven files in `src-tauri/icons/` are placeholder
> artwork — an indigo rounded square with a white ring. They build and
> bundle fine — replace them with the real icons before a release. The
> source image is **not committed**, so `pnpm tauri icon` cannot be re-run
> from a fresh clone: bring your own source image to regenerate them.

### Prerequisites

- **Node.js** 22+
- **Rust** 1.85+ (use `rustup`)
- **pnpm** 10+
- **macOS:** Xcode Command Line Tools (`xcode-select --install`)
- **Linux:** `webkit2gtk-4.1`, `libayatana-appindicator3-dev`, `librsvg2-dev`
- **Windows:** WebView2 (preinstalled on Windows 11), Visual Studio Build Tools

## Install

```bash
make install-app    # build the release bundle and copy it into /Applications
```

It replaces `/Applications/Janus SSH.app` with the current build and prints
the one-liner for the optional CLI symlink (see [CLI](#cli)).

## Release

The version lives in **four** files, and `scripts/release.sh` is the only
thing that knows where:

| File | What it is |
|---|---|
| `src-tauri/Cargo.toml` | the source of truth — `env!("CARGO_PKG_VERSION")` reads it, so it is also the version the CLI reports (`--version`) and the one the IPC handshake carries |
| `src-tauri/Cargo.lock` | the lockfile entry for the local package — CI runs `cargo test --locked`, so it has to follow the manifest |
| `src-tauri/tauri.conf.json` | the bundle's version — the `.app` / `.dmg` file names and the About panel |
| `package.json` | the npm package's version |

```bash
make version                 # print the version in every source, and whether they agree
make bump VERSION=0.4.1      # write it everywhere (a patch bump when VERSION is omitted)
make release VERSION=0.4.1   # bump + build the .app and the .dmg
make tag                     # tag the current commit as v<version>
make changelog               # regenerate CHANGELOG.md from the commit history
git push origin v0.4.1       # → the release workflow builds and publishes
```
`make release` does the bump **and** the build in one go, so the release
itself is three commands:

```bash
make release VERSION=0.4.1                        # bump + build
git commit -am "🔖 chore(release): bump 0.4.0 → 0.4.1"
make tag                                          # → v0.4.1
make changelog                                    # the new section is named 0.4.1
git push origin v0.4.1                            # → the workflow publishes it
```

The order matters in one place: git-cliff names a changelog section after
the tag it contains, so the new section reads "unreleased" until the tag
exists — tag before `make changelog`.

`make changelog` needs [git-cliff](https://github.com/orhun/git-cliff)
(`brew install git-cliff`). It regenerates `CHANGELOG.md` and commits it —
`NO_COMMIT=1 make changelog` writes the file without committing.

`.github/workflows/release.yml` runs on a `v*` tag: it checks that the tag
and the sources agree, builds the bundles, signs and notarizes them, and
publishes them as a GitHub release. Signing is optional — without the
Apple secrets the bundle is unsigned, which is what a local `make release`
produces. The secrets it wants are listed at the top of the workflow.

**The disk image is APFS, and it is built by `scripts/make-dmg.sh` rather
than by the Tauri bundler.** The bundler makes its image with create-dmg,
whose default filesystem is HFS+ — and Tauri v2's `DmgConfig` has no way
to say otherwise. HFS+ disk images are on their way out: the macOS 26.4
betas broke `fsck_hfs` badly enough that HFS+ images would not mount at
all ("no mountable file systems"), and the fix only landed in 26.4 beta
2. The price of APFS is macOS 10.13 instead of 10.12 — a fair trade for
an app that needs macOS 11.

The image is built **after** the app is signed and notarized, because a
disk image is signed as a whole and Gatekeeper looks at the app inside
it. `make dmg` therefore never builds the app: it uses the one in
`src-tauri/target/release/bundle/macos/`, and `make build` is what puts
it there.


## Data locations

JSON files live in `app_data_dir`:

| Platform | Path |
|---|---|
| macOS | `~/Library/Application Support/top.lshgdut.janus-ssh/` |
| Linux | `~/.local/share/top.lshgdut.janus-ssh/` |
| Windows | `%APPDATA%\top.lshgdut.janus-ssh\` |

Files: `profiles.json`, `settings.json`, `managed_pids.json`, `backups/`.

The Swift app (v0.3.1) used a **different** directory —
`~/Library/Application Support/com.lshgdut.janus-ssh/` — because its bundle
identifier was `com.lshgdut.janus-ssh`. See
[Migration from the Swift app](#migration-from-the-swift-app).

The engine's runtime state lives in `run/`: `engine.lock` (the ownership
lock — one engine at a time), `engine.json` (the registration: the socket
address and the auth token) and `engine.sock` (the socket itself).

## Environment variables

The CLI and the headless daemon read these; the GUI honours the same ones,
except `JANUS_SSH_DAEMON_BIN` (which only the CLI uses):

| Variable | What it does |
|---|---|
| `JANUS_DATA_DIR` | The data directory — profiles, settings, the PID registry. Default: the platform's app data directory (see above). |
| `JANUS_SSH_BIN` | The ssh executable to run. Default: `/usr/bin/ssh`. Point it at another ssh (`/opt/homebrew/bin/ssh`) or at a wrapper. |
| `JANUS_SSH_DAEMON_BIN` | The daemon executable to start. Must be an **absolute path to an existing file**. Default: this binary. |
| `RUST_LOG` | The log level: `error`, `warn`, `info`, `debug`, `trace`. Default: `info`. The daemon and the GUI both read it. |

The daemon's log is `daemon.log` in the data directory. It is rotated at
1 MiB, and only the last one (`daemon.log.1`) is kept. The GUI's own log
is `gui.log` in the same directory.

## Status

| Stage | Status |
|---|---|
| T1: Tauri scaffold | ✅ |
| T2: Rust layered backend (Command/Service/DAO) | ✅ |
| T3: Profile/Settings/ManagedPID DAOs + Services | ✅ |
| T4: SSH tunnel lifecycle (TunnelService + ReconnectService + ManagedPIDService) | ✅ |
| T5: React UI shell + theme + i18n | ✅ (basic) |
| T6: Profile list + editor | ✅ (list) / ⏳ (editor form) |
| T7: Hosts + settings + tunnel log views | ⏳ |
| CLI: profiles, tunnels, settings, hosts, daemon | ✅ |
| Menu bar popover (tray-icon) | ⏳ |
| Auto-launch (tauri-plugin-autostart) | ⏳ |
| Notifications (tauri-plugin-notification) | ⏳ |
| App icons (real artwork) | ⏳ (placeholders) |
| DMG / Homebrew Cask / Linux packaging | ⏳ |

## Migration from the Swift app

**The Swift app and this app do not share a data directory, and they do not
share a file format.**

The directories differ because the bundle identifier changed: the Swift app
was `com.lshgdut.janus-ssh`, this one is `top.lshgdut.janus-ssh` (Tauri's
reverse-domain convention).

| | Swift app (v0.3.1) | This app (v0.4.0) |
|---|---|---|
| macOS data dir | `~/Library/Application Support/com.lshgdut.janus-ssh/` | `~/Library/Application Support/top.lshgdut.janus-ssh/` |
| key style | camelCase (`sshHostAlias`, `launchAtLogin`, `theme: "system"`) | snake_case (`ssh_host_alias`, `launch_at_login`, `theme: "System"`) |

So the old file is never read by this app — and never overwritten by it
either. **Nothing is lost:** the Swift app's files are still sitting in the
old directory.

To bring them over:

```bash
make migrate-swift                      # dry run — prints what would move
make migrate-swift MIGRATE_ARGS=--apply # write it
```

That converts `profiles.json` and `settings.json` into the new format and
writes them into this app's directory (the old files are backed up first,
and the old directory is never touched). The `theme` value needs a manual
look: `"system"` becomes `"System"` — the Rust enum serializes as a bare
PascalCase string.

**Restart the app afterwards.** The engine reads the profiles into memory
once, at startup — an app that was already running when the migration
landed still holds the old list, and a change made through it would write
that list back over the migrated file.

Making the two formats interoperable — so the apps could share one
directory — is tracked as a follow-up (see `docs/known-issues.md`).

## License

MIT
