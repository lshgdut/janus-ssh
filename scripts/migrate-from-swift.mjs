#!/usr/bin/env node
//
// scripts/migrate-from-swift.mjs — bring the Swift app's configuration over.
//
// The Swift app (v0.3.1) and the Tauri app do **not** share a data
// directory, and they do not share a file format:
//
//   the Swift app   ~/Library/Application Support/com.lshgdut.janus-ssh/
//                   camelCase keys, no envelope version on the profile list
//
//   the Tauri app   ~/Library/Application Support/top.lshgdut.janus-ssh/
//                   snake_case keys, a `ProfileEnvelope` around the profiles
//
// The directories differ because the bundle identifier changed: the Swift
// app's was `com.lshgdut.janus-ssh`, this one's is
// `top.lshgdut.janus-ssh` (Tauri's reverse-domain convention). **Nothing
// is lost** — the old file is still there, in the old directory.
//
// This script converts the old file into the new format and writes it into
// the new directory. It never touches the old one.
//
//   node scripts/migrate-from-swift.mjs           # dry run — print the plan
//   node scripts/migrate-from-swift.mjs --apply   # write it
//
// Options: --from <dir>  --to <dir>
//
// The target defaults to the same directory the app itself uses —
// `JANUS_DATA_DIR` if it is set, otherwise the platform's data directory
// plus the identifier. That mirrors `src-tauri/src/app_paths.rs`; keep the
// two in step.

import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const IDENTIFIER = "top.lshgdut.janus-ssh"; // app_paths.rs
const SWIFT_IDENTIFIER = "com.lshgdut.janus-ssh"; // the Swift app's bundle id

const args = process.argv.slice(2);
const apply = args.includes("--apply");
const opt = (name) => {
  const i = args.indexOf(name);
  return i >= 0 ? args[i + 1] : undefined;
};

const baseDataDir = () => {
  if (process.platform === "darwin") {
    return path.join(os.homedir(), "Library", "Application Support");
  }
  if (process.platform === "win32") {
    return process.env.APPDATA ?? path.join(os.homedir(), "AppData", "Roaming");
  }
  return process.env.XDG_DATA_HOME ?? path.join(os.homedir(), ".local", "share");
};

const targetDir =
  opt("--to") ?? process.env.JANUS_DATA_DIR ?? path.join(baseDataDir(), IDENTIFIER);
const sourceDir = opt("--from") ?? path.join(baseDataDir(), SWIFT_IDENTIFIER);

// --- the conversion --------------------------------------------------------

const migrateProfile = (p) => ({
  id: p.id,
  name: p.name,
  ssh_host_alias: p.sshHostAlias ?? "",
  forwards: (p.forwards ?? []).map((f) => ({
    id: f.id,
    local_host: f.localHost ?? "127.0.0.1",
    local_port: f.localPort,
    remote_host: f.remoteHost ?? "127.0.0.1",
    remote_port: f.remotePort,
    label: f.label ?? null,
  })),
  behavior: {
    enabled: p.behavior?.enabled ?? true,
    auto_reconnect: p.behavior?.autoReconnect ?? true,
    auto_start: p.behavior?.autoStart ?? false,
  },
  created_at: p.createdAt ?? new Date().toISOString(),
  updated_at: p.updatedAt ?? new Date().toISOString(),
});

const migrateSettings = (s) => {
  const theme = String(s?.general?.theme ?? "system").toLowerCase();
  const policy = s?.tunnel?.backoffPolicy ?? {};
  return {
    version: s?.version ?? 1,
    general: {
      launch_at_login: s?.general?.launchAtLogin ?? false,
      show_menu_bar_icon: s?.general?.showMenuBarIcon ?? true,
      quit_on_window_close: s?.general?.quitOnWindowClose ?? false,
      // The Rust enum serializes as a bare PascalCase string — "system"
      // does not decode into `Theme::System`.
      theme: theme === "light" ? "Light" : theme === "dark" ? "Dark" : "System",
    },
    ssh: {
      config_path: s?.ssh?.configPath ?? "~/.ssh/config",
      resolve_includes: s?.ssh?.resolveIncludes ?? true,
    },
    tunnel: {
      default_auto_reconnect: s?.tunnel?.defaultAutoReconnect ?? true,
      default_port_conflict_check: s?.tunnel?.defaultPortConflictCheck ?? true,
      exit_on_forward_failure: s?.tunnel?.exitOnForwardFailure ?? true,
      backoff_policy: {
        initial_delay_ms: policy.initialDelayMs ?? 1000,
        multiplier: policy.multiplier ?? 2,
        max_delay_ms: policy.maxDelayMs ?? 30000,
        max_attempts: policy.maxAttempts ?? null,
      },
    },
  };
};

// --- reading ---------------------------------------------------------------

const readJson = (file) => {
  try {
    return JSON.parse(fs.readFileSync(file, "utf8"));
  } catch (e) {
    console.error(`❌ cannot read ${file}: ${e.message}`);
    process.exit(1);
  }
};

const oldProfilesPath = path.join(sourceDir, "profiles.json");
const oldSettingsPath = path.join(sourceDir, "settings.json");

if (!fs.existsSync(oldProfilesPath)) {
  console.error(`❌ no profiles.json in ${sourceDir}`);
  console.error("   The Swift app's data directory is");
  console.error("   ~/Library/Application Support/com.lshgdut.janus-ssh");
  process.exit(1);
}

const oldProfiles = readJson(oldProfilesPath);
const oldSettings = fs.existsSync(oldSettingsPath) ? readJson(oldSettingsPath) : null;

// The Swift app wrote `{"profiles": [...], "updatedAt": ..., "version": 1}`.
// The Tauri app writes `ProfileEnvelope { version, updated_at, profiles }`.
const newProfiles = {
  version: 1,
  updated_at: oldProfiles.updatedAt ?? new Date().toISOString(),
  profiles: (oldProfiles.profiles ?? []).map(migrateProfile),
};
const newSettings = oldSettings ? migrateSettings(oldSettings) : null;

// --- the plan --------------------------------------------------------------

const forwards = newProfiles.profiles.reduce((n, p) => n + p.forwards.length, 0);
console.log(`source   ${sourceDir}`);
console.log(`target   ${targetDir}`);
console.log("");
console.log(`  ${newProfiles.profiles.length} profiles, ${forwards} port forwards`);
for (const p of newProfiles.profiles) {
  console.log(
    `    ${p.name.padEnd(18)} ${p.ssh_host_alias.padEnd(14)} ${p.forwards.length} forwards`,
  );
}
if (newSettings) {
  console.log("");
  console.log(`  settings: theme=${newSettings.general.theme}`);
}

if (!apply) {
  console.log("");
  console.log("dry run — nothing was written. Re-run with --apply.");
  process.exit(0);
}

// --- writing ---------------------------------------------------------------

fs.mkdirSync(targetDir, { recursive: true });
const backupDir = path.join(targetDir, "backups");
fs.mkdirSync(backupDir, { recursive: true });

const stamp = new Date().toISOString().replace(/[-:]/g, "").replace(/\..+$/, "");
const backup = (name) => {
  const from = path.join(targetDir, name);
  if (!fs.existsSync(from)) return;
  const to = path.join(backupDir, `pre-swift-migration-${stamp}-${name}`);
  fs.copyFileSync(from, to);
  console.log(`  backed up ${name} → ${path.relative(targetDir, to)}`);
};

const write = (name, value) => {
  backup(name);
  fs.writeFileSync(path.join(targetDir, name), `${JSON.stringify(value, null, 2)}\n`);
  console.log(`  wrote ${name}`);
};

console.log("");
write("profiles.json", newProfiles);
if (newSettings) write("settings.json", newSettings);

console.log("");
console.log("✓ done — check it with: janus-ssh profile list");
