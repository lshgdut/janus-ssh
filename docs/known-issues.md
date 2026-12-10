# Known Issues

The limits that are still true today. Most of them are older than the CLI
work — they were carried over from the v0.4.0 Tauri rewrite — and none of
them is a CLI *regression*: #13 is a behaviour the CLI introduced (the
offline `tunnel status` reads the PID registry as a record), and the note in
#5 is a CLI addition — neither is a bug the CLI inherited. They are written
down here so that nobody has to rediscover them.

Each entry says what it is, what it costs, and what to do about it.

## 1. The on-disk format is not interchangeable with the Swift v0.3.1 app

**What it is.** The Swift app used camelCase keys throughout
(`sshHostAlias`, `launchAtLogin`, `profileID`, `theme: "system"`). This app
uses snake_case (`ssh_host_alias`, `launch_at_login`, `profile_id`,
`theme: "System"`).

**The directories are not shared either** — that is the half that is easy to
miss. The Swift app's bundle identifier was `com.lshgdut.janus-ssh`, this
one's is `top.lshgdut.janus-ssh`, so on macOS:

| | directory |
|---|---|
| Swift app | `~/Library/Application Support/com.lshgdut.janus-ssh/` |
| this app | `~/Library/Application Support/top.lshgdut.janus-ssh/` |

The **file names** are the same (`profiles.json`, `settings.json`,
`managed_pids.json`) but the **content** is not. A `profiles.json` written by
one app is *rejected* by the other: `Profile` requires `ssh_host_alias`, and
a camelCase file has `sshHostAlias` instead, so the load fails with a decode
error. `settings.json` fails the same way (`launch_at_login` is missing, and
`"system"` is not a `Theme` — the variants are `"System"`, `"Light"`,
`"Dark"`).

The envelope is the one thing that nearly matches in shape: the Swift app
writes `{ "version": 1, <timestamp>, "profiles": [ … ] }`, this app writes
the same fields with `"version": 2` — the Swift app spells the timestamp
`updatedAt` (camelCase, like the rest of its keys), this app spells it
`updated_at`. The envelope's **own** fields still decode on both sides:
Rust's `updated_at` is `#[serde(default)]`, and serde ignores the unknown
`updatedAt` — so the timestamp is lost, not the file. The version number is
a separate matter: the Swift app refuses a version 2 envelope outright
(`Schema version 2 is newer than supported`) — the mirror image of #22.
What actually fails is the nested `Profile` — it requires `ssh_host_alias`,
and the Swift file has `sshHostAlias` instead.

**Impact.** A user cannot switch between the two apps without converting
their profiles. The README used to claim the opposite — that the location
was shared — corrected in the CLI work and again when the migration script
landed. The practical symptom is "my profiles are gone": they are not, they
are in the *other* directory, and the app has never looked there.

**Workaround.** `make migrate-swift` (dry run) and
`make migrate-swift MIGRATE_ARGS=--apply` (write it) —
`scripts/migrate-from-swift.mjs` converts the old `profiles.json` and
`settings.json` into the new format and writes them into this app's
directory, backing up what was there. The old directory is never touched.
**Restart the app afterwards**: the engine reads the profiles into memory
once, at startup, so an app that was already running holds the old list —
and a change made through it writes that list back over the migrated file.

To keep both apps side by side, give one of them a different
`JANUS_DATA_DIR`.

**Possible fix.** Add `#[serde(rename_all = "camelCase")]` to the domain
types — the nested `Behavior` included — **and to `ProfileEnvelope` in
`src-tauri/src/schema_version.rs`**: the envelope carries a timestamp of
its own, and the Swift app spells that key `updatedAt`, so the Rust
spelling is silently dropped on every round trip — the Swift app reads the
file, but never sees the timestamp. The key names are not the whole fix
either: serde writes RFC 3339 with sub-second digits
(`2026-11-29T10:00:00.123456789Z`), and the Swift app decodes dates with
`.iso8601`, which accepts whole seconds only (`2026-11-29T10:00:00Z`) — so
the dates need a second-precision format as well. Then mirror the change
in `src/lib/schemas/*.ts`. That is a breaking change for the frontend,
and it would change the CLI's contract with the GUI as well — it needs its
own decision, not a drive-by fix.

## 2. An orphan is only killed when it can be proven to be ours

**What it is.** The PID registry (`managed_pids.json`) can carry the
entries of an engine that died — a crash, a reboot. Its ssh children are
still alive and still hold the local ports the tunnels were given, so a
fresh engine has to take them down (the Swift engine's "扫描当前
entries,杀掉还活着的进程").

That is **two functions**, and the split is the point:

| Function | Who calls it | What it does |
|---|---|---|
| `prune_dead_entries()` | the engine's bootstrap (`engine.rs`) and the CLI's offline path (`cli/tunnel.rs`) | removes the entries whose process is gone. **It never signals anything.** |
| `reap_live_orphans()` | the engine roles only — the GUI (`gui.rs`) and the daemon (`cli/daemon.rs`), which hold `engine.lock` | kills the processes that are still alive and removes their entries |

**The two callers want opposite semantics, and that is why the sweep was
split instead of flipped.** An engine role owns the engine, so every live
entry belongs to a session that is over — by definition an orphan, and
killing it is right. The CLI's offline path owns nothing: there, a live
entry may belong to a tunnel that is still forwarding, and killing it
would break a running tunnel. One condition cannot serve both; two
functions can.

There was one function before, and its condition was **inverted**: it
signalled the processes that were *already dead* (`kill(-pid, …)` on a pid
with no process behind it) and left the live ones running. The CLI was
where that bit — after an app crash the port stayed taken, `tunnel start`
failed with `ssh exited: code=Some(255) signal=None`, and nothing but
`pkill` could clear it.

**The kill reaches the process, not only its group.** `kill(-pid, …)`
addresses the *process group* whose id is `pid` — and there is no such
group unless the process leads it, so for a pid that is not a group
leader the signal goes nowhere. The sweep signals the process **and** its
group, and it only signals the group when the pid really leads one.
(`ssh/ssh_process_manager.rs` does the same: `kill(-pid, …)` *and*
`kill(pid, …)`.)

**Impact.** A live orphan is only killed when it can be **proven** to be
ours: the executable path recorded when the process was spawned has to be
the path the process is running now. `managed_pids.json` is a plain JSON
file the user can edit, and the system recycles pids — so killing a pid
that has become somebody else's process would kill an innocent one. When
the proof fails (the ssh binary was moved or replaced, the pid was
recycled, the kernel will not say), the entry is removed and **the process
is left alone**: the port stays taken, and the next `tunnel start` fails
with `ssh exited: code=Some(255) signal=None` until the leftover is
killed by hand. A missed kill is a stale port; a wrong kill is somebody
else's work.

**Workaround.** Kill the leftovers by hand (`pkill -f 'ssh -N -T'`) after a
crash.

## 3. `ConnectionTestResult` does not round-trip in the frontend

**What it is.** Rust's externally-tagged enum serializes as
`{"Reachable":{"latency_ms":42}}`, but `src/lib/schemas/host.ts` expects a
discriminated union (`{"kind":"Reachable",…}`), so `testSshConnection`
throws on parse.

**Impact.** The GUI's host test is broken. `HostsView` is still a
placeholder, so it does not surface. **The CLI is unaffected** — both ends
are Rust, using the same serde implementation.

**Workaround.** Use `janus-ssh host test <alias>` from the terminal; it
prints the result the way the engine sees it.

## 4. `behavior.auto_start` is not implemented

**What it is.** The field exists on the domain type and in the frontend
schema, and the CLI can set it (`--set behavior.auto_start=true`) — but
nothing reads it. Neither the GUI nor the CLI starts a profile by itself.

**Impact.** The flag is decorative.

**Workaround.** Start the tunnels from the GUI, from the CLI, or from
`launchd`/`systemd`.

## 5. `ssh.config_path` and `ssh.resolve_includes` are stored but never read

**What it is.** `SshConfigService` always reads `~/.ssh/config`, and
`Include` directives are always followed. The two settings are written to
`settings.json` and never consulted.

**Impact.** A user who keeps their SSH config somewhere else has no way to
point the app at it.

**Workaround.** Set `JANUS_SSH_BIN` at a wrapper that passes
`-F <your config>` to ssh, or keep the config at `~/.ssh/config` and use
`Include` for the rest. The CLI says so when the two settings are set —
`janus-ssh settings set ssh.config_path=…` answers with a `note:` line.

## 6. The app icons are placeholders

**What it is.** `src-tauri/icons/` holds seven files — an indigo rounded
square with a white ring. They are not the real artwork, and the source
image is **not committed**: `git ls-files src-tauri/icons` lists only the
seven products, so `pnpm tauri icon` cannot be re-run from a fresh clone
without bringing your own source image.

**Impact.** The app builds, bundles and runs; the icon is just not the
one that should be there.

**Workaround.** None needed while developing. Replace the files before a
release.

## 7. There is no IPC transport on Windows

**What it is.** `ipc/client.rs` and `ipc/server.rs` are `#[cfg(unix)]`.
The design spec's 127.0.0.1 TCP fallback for Windows was never
implemented.

**Impact.** On Windows the CLI is always offline. The GUI takes the engine
lock but registers nothing, so every CLI write command waits three seconds
for the lock and then fails with "engine busy" — while the GUI is open.

That is the safer of the two failure modes: the alternative — letting the
CLI write the files behind the GUI's back — is the two-writer fork the
whole IPC design exists to prevent. But the failure is not transparent:
the message says "engine busy" and nothing else.

**Workaround.** Close the GUI before using the CLI on Windows.

## 8. "engine busy" is a log line, not a dialog

**What it is.** The GUI takes the engine lock **before** `build()`, and
when the lock is taken it writes the message to `gui.log` (and to stderr)
and exits. There is no window to show it in — the window does not exist
yet.

**Impact.** An app started from Finder shows nothing at all: no window, no
dialog, no Dock badge. The user has to find the log.

**Workaround.** Look in `<data_dir>/gui.log` — on macOS
`~/Library/Application Support/top.lshgdut.janus-ssh/gui.log`.

**Possible fix.** Move the lock check after `build()` and show a native
dialog. The check has to stay before the engine is assembled, but it does
not have to stay before the window exists.

## 9. `gui.log` is not rotated while the app runs

**What it is.** The log file is rotated when it is *opened* — that is, at
startup. The daemon's own log (`daemon.log`) is rotated while it runs (the
hand-written subscriber checks the size after every event), but the GUI's
log goes through a `tracing_subscriber` layer with a plain file writer, and
nothing checks its size.

**Impact.** A GUI that runs for a long time grows `gui.log` past the
1 MiB bound. The next start rotates it.

**Workaround.** Delete `gui.log` by hand.

## 10. The declared MSRV (1.85) is never exercised

**What it is.** `Cargo.toml` declares `rust-version = "1.85"`, but CI
installs `dtolnay/rust-toolchain@stable`, and local development uses
1.100.1. The resolver is v2 (the edition-2021 default), so dependency
resolution does **not** respect `rust-version` — a transitive dependency
that needs a newer rustc can be selected and break the declared MSRV with
no signal.

**Impact.** "Rust 1.85+" in the README is a claim nobody has checked.

**Mitigation.** `Cargo.lock` is committed, which pins the versions. Really
verifying 1.85 would need a CI job pinned to that toolchain — not set up.

## 11. `useTunnels` has no callers

**What it is.** `useTunnels` in `src/lib/query/tunnels.ts` is the query hook
for the tunnel list; it polls every two seconds (`refetchInterval: 2000`).
Nothing uses it. (`useStartTunnel` and `useStopTunnel` are used by
`ProfileListView` — it is the list hook and `useStopAllTunnels` that have no
caller.)

**Impact.** The GUI has no tunnel view: nothing polls the tunnel state, and
"stop everything" has no button. The profile list starts and stops tunnels
one at a time.

**Workaround.** `janus-ssh tunnel status` prints the same information.

## 12. The `~/.ssh/config` parser is a subset of ssh

**What it is.** `services/ssh_config_service.rs` implements:

- `Include` directives — `~` expansion, paths relative to `~/.ssh/`,
  `*`/`?` wildcards, a recursion limit of 16, and de-duplication;
- `Host` lines with several aliases (`Host prod web` → two hosts);
- the `keyword=value` form (`HostName=example.com`), which `ssh` accepts;
- comments: a `#` that starts a token begins a comment, a `#` inside a
  token is an ordinary character (`p.example#bar.com` is a hostname).

It does **not** implement:

- `Match` blocks — they are parsed and their options are dropped, rather
  than being attributed to the `Host` block above;
- pattern expansion — `Host *` sets options for every host, but the
  patterns are never expanded into host names.

**Impact.** A config that leans on `Match` loses the options those blocks
set — the hosts are still listed, but with the wrong options. A config that
names its hosts only by pattern (`Host *.internal`) lists no hosts in
`janus-ssh host list`; the pattern still makes the alias acceptable to a
profile, but there is nothing to pick from.

**Workaround.** Point `JANUS_SSH_BIN` at a wrapper if the host list has to
be complete.

## 13. The offline `tunnel status` does not sweep the PID registry

**What it is.** With no engine running, `tunnel status` reads the PID
registry and prints it. It is defined as a *record* view — "what the last
engine left behind" — so it does not sweep the entries whose process is
gone. (`tunnel start` does sweep, before it consults the registry.)

**Impact.** A stale entry can show up in `tunnel status` after the process
it names is long gone. `tunnel start` is not blocked by it.

**Workaround.** Run `tunnel start` once (it sweeps), or delete
`managed_pids.json`.

## 14. `beforeEach(() => invokeMock.mockReset())` registers the mock as a teardown

**What it is.** `mockReset()` returns the mock, and Vitest treats a
function returned from a `beforeEach` hook as a **cleanup callback** — it
is called after the test. So the mock is invoked one more time, after the
last assertion.

Four API test files do this: `src/lib/api/profiles.test.ts`,
`settings.test.ts`, `ssh-config.test.ts` and `tunnels.test.ts`.

**Impact.** Harmless today — the mock has no implementation, so the extra
call returns `undefined` and nobody looks at it. It stops being harmless
the moment a mock rejects: the teardown call would produce an unhandled
rejection.

**Workaround.** Use braces — `beforeEach(() => { invokeMock.mockReset(); })` —
so the hook returns `undefined`. `src/lib/query/engine-events.test.tsx`
already does it that way.

## 15. `mark_reconnecting` writes `stopped_at` for a tunnel that was not stopped

**What it is.** `Tunnel::mark_reconnecting` sets `stopped_at` to the
moment the tunnel went down. The field therefore means "the tunnel has not
been up since …" — not "somebody stopped it".

**Impact.** A tunnel that is waiting for its retry carries a `stopped_at`
even though nobody asked it to stop. Code that reads `stopped_at` as "the
user stopped this" is wrong.

**Workaround.** Read the tunnel's `state` (`Reconnecting` / `Running` /
`Stopped` / `Error`), not `stopped_at`, to decide what happened.

## 16. CI does not compile the `commands` module

**What it is.** `commands/profile.rs`, `commands/tunnel.rs`,
`commands/ssh_config.rs` and `commands/settings.rs` use
`tauri::State` and `#[tauri::command]`, so they sit behind the `gui`
feature. CI's rust job runs `cargo test --locked --no-default-features`
(the Tauri dependency tree needs `libwebkit2gtk-4.1-dev`, which the
ubuntu runner lacks), so those modules are only compiled by the macOS
job — its `tauri build` step, and the
`cargo test --locked --no-default-features --features gui --lib` step
that runs the shell's own tests.

**Impact.** A change that breaks `commands/*` is caught by the macOS job,
not by the rust job. Both jobs have to be watched.

**Workaround.** `cargo check --all-targets` on a machine that can build the
Tauri dependency tree — macOS, or Linux with `libwebkit2gtk-4.1-dev`
installed.

## 17. The CI log endpoints need authentication

**What it is.** The public API returns 403 for the log endpoints. Run and
job conclusions are readable unauthenticated; step logs are not. `gh` has
to be logged in (`gh auth login`) to read a step log — the machine used
for development is now authenticated, so this bites only on a fresh
machine or an expired token.

**Impact.** When CI goes red you can see *that* it failed, not *why*.

**Workaround.** `gh auth login`, then
`gh api repos/<owner>/<repo>/actions/jobs/<job-id>/logs`. Or verify
locally first: `cargo test --locked --no-default-features` (Rust) and
`pnpm test:run` / `pnpm lint` (the frontend).

## 18. A second `[[bin]]` would confuse the Tauri bundler

**What it is.** The one binary carries `required-features = ["gui"]`.
During `tauri build` the CLI computes the enabled features as
`["tauri/custom-protocol"]` and checks them against the bin's required
features — a check that does not match, so it falls back to a name-based
lookup. That fallback happens to resolve to `janus-ssh` today.

**Impact.** Harmless today: there is exactly one binary, and the CLI is a
subcommand of it rather than a second binary. If a second `[[bin]]` is
ever added, the bundler may package the wrong one.

**Not verified against the current Tauri CLI** — re-check before adding a
second binary.

## 19. `resolve_ssh_host` is a stub, and `host test` ignores `JANUS_SSH_BIN`

**What it is.** `SshConfigService::resolve_host` returns a fixed answer —
the alias as the hostname, port 22, no user, no identity files — with a
`TODO` in the code. It does not resolve the host against `~/.ssh/config`.

There is **no `janus-ssh host resolve` subcommand** — `HostCommand` has
only `List` and `Test` (`cli/command.rs`), and `cli/host.rs` handles only
those two. The stub is reached over IPC: the `resolve_ssh_host` method
(`ipc/mod.rs`) and the Tauri command of the same name.

`host test` is real (it runs ssh and measures the round trip), but it runs
**`/usr/bin/ssh` hardcoded** — `JANUS_SSH_BIN` is not honoured there. (The
tunnels themselves do honour it; only the host test does not.)

**Impact.** `resolve_ssh_host` answers nothing useful, and the frontend's
resolved-host panel would show the same. `host test` always tests with the
system ssh, even for a user whose ssh lives elsewhere.

**Workaround.** `ssh -G <alias>` in a terminal prints what ssh would really
use — the same source of truth, and it honours the user's own ssh
configuration.

## 20. The tree was never formatted by rustfmt or prettier

**What it is.** `cargo fmt --all -- --check` reports diffs in **48** Rust
files, and `prettier --check "src/**/*.{ts,tsx,css}"` reports **35**
frontend files. The code was written by hand and never run through a
formatter: both tools are configured (`cargo fmt`, the `format` script), but
nobody has run them over the tree.

**Impact.** `make fmt-check` is red on a clean checkout. Nothing is broken
by it — rustfmt and prettier are semantics-preserving — but the first
person to run `make fmt` gets a very large diff that has nothing to do with
their own change.

**Workaround.** Run `make fmt` once, on its own, and land it as a separate
commit. After that `make fmt-check` is a real gate.

## 21. `host test` still has no host-key handling of its own

**What it is.** `SshConfigService::test_connection`
(`services/ssh_config_service.rs`) runs `/usr/bin/ssh -o BatchMode=yes
-o ConnectTimeout=5 <alias> exit` directly — it does **not** go through
`SshCommandBuilder`, so it gets neither `UserKnownHostsFile` nor
`StrictHostKeyChecking`. The tunnels got both in the known-hosts work
(`ssh/known_hosts.rs`); the host test did not.

**Impact.** On a host Janus has never connected to, `janus-ssh host test
<alias>` fails the way the tunnels used to: `ssh` has no known-hosts file
it can write the new key into, so the answer is `Unreachable` even when the
host is up. It reads as a network problem and is not one.

**Workaround.** Connect once from a terminal (`ssh <alias>`) so the key
lands in `~/.ssh/known_hosts`, which the test does read.

**Possible fix.** Build the test's argv through `KnownHosts::ssh_options()`
as well, so both paths agree on where the accepted keys live.

## 22. A V2 `profiles.json` cannot be read by an older janus-ssh

**What it is.** `profiles.json` went from version 1 to version 2 when
`Profile` gained `project_id`. An older build reads a version 2 file,
gets `SchemaVersionTooNew` and refuses to load it — there is no downgrade.

**Impact.** Once a build with the project view has written the file, the
same data directory cannot be used with an older build any more.

**Workaround.** Back up `profiles.json` first. To go back anyway, change
`"version": 2` to `"version": 1` and delete the `project_id` key from
every profile. `projects.json` can stay where it is — the old build never
reads it.

## 23. An empty project has no UI surface

**What it is.** `groupProfilesByProject`
(`src/features/profiles/grouping.ts`) drops a group with no profiles, and
the project header — the only place the edit, reorder and delete buttons
live — is drawn inside a group. There is no separate projects view: the
routes are `/profiles`, `/hosts` and `/settings`. So a project that has
no profiles is not on screen at all.

**Impact.** A project created without profiles cannot be edited, reordered
or deleted from the GUI. It can still be *filled*: profiles move into it
from the profile editor or the multi-select bar, and once it has one it
gets a header.

**Workaround.** Move a profile into it (profile editor or the selection
bar), then edit or delete it from the header. Or use the CLI:
`janus-ssh project edit <name> --set …` and
`janus-ssh project rm <name> --yes` — `project rm` refuses to delete
without `--yes`.

## 24. `pnpm test:run` exits 1 on one unhandled rejection

**What it is.** Every test file passes, but the run ends with one
unhandled rejection from `src/router.test.tsx`:

```
TypeError: RequestInit: Expected signal ("AbortSignal {}") to be an instance of AbortSignal.
```

It is a jsdom/undici cross-realm `AbortSignal` mismatch inside
`@remix-run/router` (`createClientSideRequest`), not a failure of the
test itself. The error predates the project work: the same error appears
on a clean tree.

**Impact.** `pnpm test:run` exits 1, so "the tests pass" has to be read as
"every test file passes, one pre-existing error remains". CI's frontend
job runs only `pnpm exec tsc --noEmit` and `pnpm build` — it never runs
the test suite — so this is not a CI gate.

**Workaround.** Read the summary, not the exit code: `Test Files N
passed (N)`, `Tests N passed (N)`, `Errors 1 error`. Fixing it means
making jsdom's `AbortSignal` the same object undici sees (a vitest
environment shim), which is a separate change.

## 25. The installed Tailwind is not the pinned one

**What it is.** `package.json` and `pnpm-lock.yaml` pin
`tailwindcss@4.3.5`, but the installed `node_modules/tailwindcss` is
3.4.19. The source is written for v3: `src/index.css` uses the
`@tailwind base/components/utilities` directives and
`tailwind.config.cjs` is a v3-shaped config.

v4 moved the PostCSS plugin into its own package (`@tailwindcss/postcss`),
so `postcss.config.cjs` — which names `tailwindcss` as the plugin — is
wrong for the pinned version.

**Impact.** This is not hypothetical: **CI has been red on `main` since the
bump** (commit `e097ee9`, "deps: bump tailwindcss from 3.4.19 to 4.3.5" —
its own CI run failed). Both the "Frontend typecheck + build" and the
"Tauri build (macOS)" jobs fail with the same error, because both run
`pnpm install --frozen-lockfile` and then `pnpm build`:

```
Error: [postcss] It looks like you're trying to use `tailwindcss` directly
as a PostCSS plugin. The PostCSS plugin has moved to a separate package, so
to continue using Tailwind CSS with PostCSS you'll need to install
`@tailwindcss/postcss` and update your PostCSS configuration.
```

A local `pnpm build` still succeeds, because the installed tree is v3 —
which is exactly the drift: local and CI build different code. The CI
redness is a symptom of that drift, but **it does not go away when the
tree matches the lockfile**: the lockfile pins `tailwindcss@4.3.5` and
`postcss.config.cjs` still names `tailwindcss` as the plugin, so
installing the pinned tree reproduces the very same PostCSS error
locally. CI stays red until the lockfile is re-pinned to v3 or the v4
migration is finished (the workaround below). Every Tailwind class in the
app is affected, not just the new ones, and the colour tokens would have
to be re-verified under v4.

**Workaround.** Pick one version and make the tree match the lockfile.

- *Stay on v3*: set `tailwindcss` back to `^3.4.19` in `package.json` and
  re-lock. The source and `tailwind.config.cjs` are already v3-shaped.
- *Move to v4*: install `@tailwindcss/postcss`, drop `tailwind.config.cjs`
  in favour of `@import "tailwindcss"` plus `@theme` in CSS, and re-check
  every colour class. The tree also carries two v3-era companions that v4
  breaks: `tailwindcss-animate@1.0.7` (its peer range is
  `tailwindcss: ">=3.0.0 || insiders"`) and `tailwind-merge@^2.5.3` (the
  v3 line — v4 wants tailwind-merge v3).

Do not mix the two, and do not rely on a local build to prove CI is green.

## 26. A profile whose project is gone cannot be edited while an engine runs

**What it is.** `api::update_profile` checks the `project_id` the client
sends: a profile that names a project that does not exist is refused with
`project not found`. The check is there so that a typo cannot write a
dangling `project_id` — but it cannot tell a typo from a binding that
*was* valid and is not any more: a project deleted by hand from
`projects.json`, or a profile left over from a crash, leaves a profile
whose `project_id` names nothing.

With **no engine running** the same edit works: the offline path writes
through `ProfileService::update`, which does not re-check the project, and
the dangling binding is left exactly as it is.

**Impact.** `janus-ssh profile edit <profile> --set name=…` fails with
"project not found: <uuid>" for such a profile — and it fails for *every*
`--set`, because the profile is sent whole. The profile cannot be edited
through the CLI at all while the app (or the daemon) is running; the same
check refuses `profile duplicate` through the engine.

**Workaround.** Run the command with no engine running — close the app, and
the daemon with it — and the edit goes through. Or clear the binding with
`--set project=` (an empty value means "no project"): that unbinds the
profile and the edit lands, with or without an engine.
