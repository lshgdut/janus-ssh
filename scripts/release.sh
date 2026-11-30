#!/usr/bin/env bash
#
# scripts/release.sh — the release plumbing: the version, the changelog, the tag.
#
#   scripts/release.sh show              print the version in every source
#   scripts/release.sh set <x.y.z>       write the version into every source
#   scripts/release.sh bump [x.y.z]      bump the patch version (or set one)
#   scripts/release.sh tag               tag HEAD as v<version>
#   scripts/release.sh changelog         regenerate CHANGELOG.md (git-cliff)
#
# The version lives in FOUR places, and they have to agree:
#
#   src-tauri/Cargo.toml       THE source of truth. `env!("CARGO_PKG_VERSION")`
#                              reads it, so it is also the version the CLI
#                              reports (`--version`) and the one the IPC
#                              handshake carries.
#   src-tauri/Cargo.lock       the lockfile entry for the local package. CI
#                              runs `cargo test --locked`: a lockfile that
#                              still says 0.4.0 while the manifest says 0.4.1
#                              fails the build before a single test runs.
#   src-tauri/tauri.conf.json  the bundle's version — the .app / .dmg file
#                              names and the About panel come from here.
#   package.json               the npm package's version.
#
# One command writes all four; `show` reports the drift when they disagree.
# The Swift app had the same problem in a different shape — its version was
# written into Info.plist, and `scripts/release.sh` patched the *built* app
# after the fact. Here the sources are the truth, so the version is written
# *before* the build.

set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"

PKG_JSON="$ROOT/package.json"
CARGO_TOML="$ROOT/src-tauri/Cargo.toml"
TAURI_CONF="$ROOT/src-tauri/tauri.conf.json"
CARGO_LOCK="$ROOT/src-tauri/Cargo.lock"

die() {
	printf '❌ %s\n' "$*" >&2
	exit 1
}

note() {
	printf '%s\n' "$*"
}

# macOS ships bash 3.2 — no associative arrays, no `mapfile`.

# --- reading ---------------------------------------------------------------

pkg_json_version() {
	sed -n 's/^[[:space:]]*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$PKG_JSON" | head -1
}

tauri_conf_version() {
	sed -n 's/^[[:space:]]*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$TAURI_CONF" | head -1
}

# The `[package]` section's `version` — the first `version =` under it, and
# only under it. The dependency sections below have their own `version =`
# keys, and those must not be touched.
cargo_toml_version() {
	awk '
		/^\[package\][[:space:]]*$/ { inpkg = 1; next }
		/^\[/ { inpkg = 0 }
		inpkg && /^version[[:space:]]*=/ {
			line = $0
			sub(/^[^=]*=[[:space:]]*"/, "", line)
			sub(/".*$/, "", line)
			print line
			exit
		}
	' "$CARGO_TOML"
}

# The `janus-ssh` package's entry — the only one with that name.
cargo_lock_version() {
	awk '
		/^name = "janus-ssh"[[:space:]]*$/ { target = 1; next }
		target && /^version = / {
			line = $0
			sub(/^[^=]*=[[:space:]]*"/, "", line)
			sub(/".*$/, "", line)
			print line
			exit
		}
	' "$CARGO_LOCK"
}

# --- writing ---------------------------------------------------------------

# Write the new content over the old one **in place** — `cat tmp > file`
# keeps the file's mode and inode, where `mv tmp file` would replace it with
# whatever `mktemp` made (0600) and quietly change the permissions of a
# tracked file.
replace_in_place() {
	local target="$1" tmp
	tmp="${target}.tmp.$$"
	cat >"$tmp"
	cat "$tmp" >"$target"
	rm -f "$tmp"
}

# The two JSON files: the **first** `"version": "…"` only. awk, not sed —
# BSD sed (the one macOS ships) has no `0,/re/` range form, and it fails
# *silently*: the substitution simply does not happen. A JSON file is not
# the place to discover that.
write_json_version() { # $1 = file, $2 = version
	awk -v v="$2" '
		!done && /"version"[[:space:]]*:[[:space:]]*"[^"]*"/ {
			sub(/"version"[[:space:]]*:[[:space:]]*"[^"]*"/, "\"version\": \"" v "\"")
			done = 1
		}
		{ print }
	' "$1" | replace_in_place "$1"
}

write_cargo_toml() {
	awk -v v="$1" '
		/^\[package\][[:space:]]*$/ { inpkg = 1 }
		/^\[/ && !/^\[package\][[:space:]]*$/ { inpkg = 0 }
		inpkg && /^version[[:space:]]*=/ && !written {
			print "version = \"" v "\""
			written = 1
			next
		}
		{ print }
	' "$CARGO_TOML" | replace_in_place "$CARGO_TOML"
}

write_cargo_lock() {
	awk -v v="$1" '
		/^name = "janus-ssh"[[:space:]]*$/ { target = 1; print; next }
		target && /^version = / {
			print "version = \"" v "\""
			target = 0
			next
		}
		{ print }
	' "$CARGO_LOCK" | replace_in_place "$CARGO_LOCK"
}

# --- the commands ----------------------------------------------------------

valid_version() {
	printf '%s' "$1" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$'
}

cmd_show() {
	local pkg cargo conf lock
	pkg="$(pkg_json_version)"
	cargo="$(cargo_toml_version)"
	conf="$(tauri_conf_version)"
	lock="$(cargo_lock_version)"

	printf 'package.json               %s\n' "$pkg"
	printf 'src-tauri/Cargo.toml       %s   <- the source of truth\n' "$cargo"
	printf 'src-tauri/tauri.conf.json  %s\n' "$conf"
	if [ -f "$CARGO_LOCK" ]; then
		printf 'src-tauri/Cargo.lock       %s\n' "$lock"
	else
		# A fresh clone without a lockfile — CI generates one before the
		# tests. There is nothing to be out of sync with.
		printf 'src-tauri/Cargo.lock       — (no lockfile yet)\n'
		lock=""
	fi

	if [ "$pkg" = "$cargo" ] && [ "$conf" = "$cargo" ] && { [ -z "$lock" ] || [ "$lock" = "$cargo" ]; }; then
		note ""
		note "✓ they all agree"
		return 0
	fi

	note ""
	die "the versions disagree — 'make bump' writes one version everywhere"
}

cmd_set() {
	local version="${1:-}"
	[ -n "$version" ] || die "a version is required: scripts/release.sh set 0.4.1"
	valid_version "$version" ||
		die "'$version' is not a version (expected x.y.z, optionally with -prerelease or +build)"

	local old
	old="$(cargo_toml_version)"
	[ -n "$old" ] || die "could not read the version out of $CARGO_TOML"

	write_json_version "$PKG_JSON" "$version"
	write_cargo_toml "$version"
	write_json_version "$TAURI_CONF" "$version"
	if [ -f "$CARGO_LOCK" ]; then
		write_cargo_lock "$version"
	else
		note "⚠️  no Cargo.lock — nothing to update there (cargo writes one)"
	fi

	# Read it back. A write that silently did nothing is worse than a
	# failure: the version would look right in one file and wrong in the
	# other three, and only the lockfile check would catch it.
	local v
	for v in "$(pkg_json_version)" "$(cargo_toml_version)" "$(tauri_conf_version)"; do
		[ "$v" = "$version" ] || die "the version did not land everywhere (one of them says '$v')"
	done
	if [ -f "$CARGO_LOCK" ]; then
		v="$(cargo_lock_version)"
		[ "$v" = "$version" ] || die "the version did not land everywhere (Cargo.lock says '$v')"
	fi

	note "✓ $old → $version"
	note ""
	git -C "$ROOT" diff --stat -- package.json src-tauri/Cargo.toml \
		src-tauri/tauri.conf.json src-tauri/Cargo.lock
	note ""
	note "Commit it as:"
	note "  git commit -am '🔖 chore(release): bump $old → $version'"
}

cmd_bump() {
	local version="${1:-}"

	if [ -z "$version" ]; then
		local current base
		current="$(cargo_toml_version)"
		[ -n "$current" ] || die "could not read the version out of $CARGO_TOML"
		# A pre-release suffix is dropped: 0.4.0-rc.1 → 0.4.1.
		base="$(printf '%s' "$current" | sed 's/[-+].*$//')"
		version="$(printf '%s' "$base" | awk -F. '{ printf "%s.%s.%d", $1, $2, $3 + 1 }')"
	fi

	cmd_set "$version"
}

cmd_tag() {
	local version tag
	version="$(cargo_toml_version)"
	[ -n "$version" ] || die "could not read the version out of $CARGO_TOML"
	tag="v$version"

	if git -C "$ROOT" rev-parse -q --verify "refs/tags/$tag" >/dev/null; then
		die "the tag $tag already exists"
	fi

	# A tag on a dirty tree points at a commit that does not contain the
	# version it claims — the release would be unreproducible. Only the
	# *tracked* files matter: an untracked file is not in the tag either
	# way, and a stray one should not block a release.
	if [ -n "$(git -C "$ROOT" status --porcelain --untracked-files=no)" ]; then
		die "the tracked files are dirty — commit the release first"
	fi

	git -C "$ROOT" tag -a "$tag" -m "$tag"
	note "✓ tagged $tag at $(git -C "$ROOT" rev-parse --short HEAD)"
	note ""
	note "Push it to start the release build:"
	note "  git push origin $tag"
}

cmd_changelog() {
	if ! command -v git-cliff >/dev/null 2>&1; then
		die "git-cliff is not installed — brew install git-cliff"
	fi

	local version
	version="$(cargo_toml_version)"

	# The whole history, not just the last release: git-cliff without a
	# `--tag` range walks every tag in the repository, so the sections for
	# 0.1.0 … 0.3.1 survive — the Swift app's CHANGELOG.md had them all.
	#
	# A section is named after the **tag** it contains — so the new section
	# reads "unreleased" until `scripts/release.sh tag` has run. The order
	# is: bump → commit → tag → changelog.
	note "==> Regenerating CHANGELOG.md"
	git -C "$ROOT" cliff --topo-order >"$ROOT/CHANGELOG.md"

	if [ "${NO_COMMIT:-0}" = "1" ]; then
		note "✓ CHANGELOG.md regenerated (not committed — NO_COMMIT=1)"
		return 0
	fi

	git -C "$ROOT" add CHANGELOG.md
	if git -C "$ROOT" diff --cached --quiet -- CHANGELOG.md; then
		note "✓ CHANGELOG.md did not change"
	else
		git -C "$ROOT" commit -q -m "🔖 chore(release): update CHANGELOG for $version"
		note "✓ CHANGELOG.md committed"
	fi
}

case "${1:-}" in
show)
	cmd_show
	;;
set)
	shift
	cmd_set "$@"
	;;
bump)
	shift
	cmd_bump "$@"
	;;
tag)
	cmd_tag
	;;
changelog)
	cmd_changelog
	;;
*)
	die "usage: scripts/release.sh {show|set <version>|bump [version]|tag|changelog}"
	;;
esac
