#!/usr/bin/env bash
#
# scripts/make-dmg.sh — build the distributable disk image.
#
#   scripts/make-dmg.sh
#
# **APFS, not HFS+.** The Tauri bundler builds its image with create-dmg,
# whose default filesystem is HFS+ — and Tauri v2's `DmgConfig` has no
# way to say otherwise (`background`, `windowSize`, `appPosition`,
# `applicationFolderPosition` — that is the whole list). HFS+ disk
# images are on their way out: the macOS 26.4 betas broke `fsck_hfs`
# badly enough that HFS+ images would not mount at all ("no mountable
# file systems"), and the fix only landed in 26.4 beta 2. A disk image
# that cannot be opened is a release that cannot be downloaded.
#
# So the image is built here, with `hdiutil`, as an APFS one. The price:
# an APFS image needs macOS 10.13 or newer — HFS+ worked on 10.12 —
# which is a fair trade for an app that needs macOS 11.
#
# The image is signed, notarized and stapled when the Apple credentials
# are in the environment (the release workflow exports them). Without
# them it is an ordinary local build, exactly like `make release` before.
#
# **The app in the image has to be signed already.** A disk image is
# signed as a whole, and Gatekeeper looks at the app inside it — so this
# script never builds the app: it uses the one in the bundle directory,
# and `make build` is what puts it there. (The release workflow runs
# this *after* the Tauri action, which signs and notarizes the app.)

set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
CONF="$ROOT/src-tauri/tauri.conf.json"
BUNDLE_DIR="$ROOT/src-tauri/target/release/bundle"
ICON="$ROOT/src-tauri/icons/icon.icns"

die() {
	printf '❌ %s\n' "$*" >&2
	exit 1
}

note() {
	printf '%s\n' "$*"
}

# The keychain list the machine had before this script touched it — the
# cleanup puts it back, because this can run on a developer's machine.
ORIGINAL_KEYCHAINS=""

cleanup() {
	if [ -n "$ORIGINAL_KEYCHAINS" ]; then
		# The list is several paths — it has to be split into separate
		# arguments, so it is deliberately unquoted.
		# shellcheck disable=SC2086
		security list-keychains -d user -s $ORIGINAL_KEYCHAINS 2>/dev/null || true
	fi
	if [ -n "${STAGE:-}" ]; then
		rm -rf "$STAGE"
	fi
}
trap cleanup EXIT

# A string out of a JSON file — the same shape `scripts/release.sh`
# uses. Only the top-level `"key": "value"` form is read, which is all
# the bundle's own config has.
json_string() { # $1 = file, $2 = key
	sed -n "s/^[[:space:]]*\"$2\"[[:space:]]*:[[:space:]]*\"\([^\"]*\)\".*/\1/p" "$1" | head -1
}

# --- signing and notarization ---------------------------------------------

# The Tauri CLI does this for the bundles it builds; this image is ours,
# so it needs the same treatment — a downloaded, unsigned disk image is
# refused by Gatekeeper.
sign_and_notarize() {
	local dmg="$1"
	local identity="${APPLE_SIGNING_IDENTITY:-}"
	local certificate="${APPLE_CERTIFICATE:-}"
	local certificate_password="${APPLE_CERTIFICATE_PASSWORD:-}"
	local apple_id="${APPLE_ID:-}"
	local apple_password="${APPLE_PASSWORD:-}"
	local team_id="${APPLE_TEAM_ID:-}"

	if [ -z "$identity" ] || [ -z "$certificate" ]; then
		note "· no Apple credentials — the image is left unsigned"
		return 0
	fi
	if [ -z "$apple_id" ] || [ -z "$apple_password" ] || [ -z "$team_id" ]; then
		die "the certificate is there but the notarization credentials are not (APPLE_ID / APPLE_PASSWORD / APPLE_TEAM_ID)"
	fi

	local keychain="$STAGE/build.keychain"
	local keychain_password cert
	keychain_password="$(uuidgen)"
	cert="$STAGE/certificate.p12"

	# The app in the image is what the user launches, and Gatekeeper
	# looks at *it* — not at the image. An app that is not notarized
	# makes the image a worse download than the plain .app, so this is
	# worth saying out loud.
	if ! spctl -a -vv "$APP" >/dev/null 2>&1; then
		note "⚠️  the app does not pass Gatekeeper's assessment — it should be signed and notarized before it goes into the image"
	fi

	note "==> Signing the disk image"
	security create-keychain -p "$keychain_password" "$keychain"
	security set-keychain-settings -lut 21600 "$keychain"
	security unlock-keychain -p "$keychain_password" "$keychain"

	printf '%s' "$certificate" | base64 --decode >"$cert"
	security import "$cert" \
		-k "$keychain" \
		-P "$certificate_password" \
		-T /usr/bin/codesign \
		-T /usr/bin/security
	# The partition list is what says the key may sign without asking.
	security set-key-partition-list \
		-S apple-tool:,apple:,codesign: \
		-s -k "$keychain_password" "$keychain"

	# codesign only looks at the identities in the search list, so the
	# temporary keychain goes in front of it. The original list goes
	# back afterwards (the cleanup does it too, if something fails).
	ORIGINAL_KEYCHAINS="$(security list-keychains | tr -d '"')"
	# shellcheck disable=SC2086
	security list-keychains -d user -s "$keychain" $ORIGINAL_KEYCHAINS

	# `--timestamp` is not optional: the notary wants a secure
	# timestamp, and a signature without one is not notarizable.
	codesign --force --sign "$identity" --timestamp "$dmg"
	# shellcheck disable=SC2086
	security list-keychains -d user -s $ORIGINAL_KEYCHAINS
	ORIGINAL_KEYCHAINS=""
	security delete-keychain "$keychain" 2>/dev/null || true

	note "==> Notarizing the disk image"
	xcrun notarytool submit "$dmg" \
		--apple-id "$apple_id" \
		--password "$apple_password" \
		--team-id "$team_id" \
		--wait

	note "==> Stapling the ticket"
	xcrun stapler staple "$dmg"
	note "✓ signed, notarized and stapled"
}

# --- the image --------------------------------------------------------------

[ -f "$CONF" ] || die "no $CONF — is this a checkout?"
PRODUCT="$(json_string "$CONF" productName)"
VERSION="$(json_string "$CONF" version)"
[ -n "$PRODUCT" ] || die "could not read productName out of $CONF"
[ -n "$VERSION" ] || die "could not read version out of $CONF"

APP="$BUNDLE_DIR/macos/$PRODUCT.app"
[ -d "$APP" ] || die "no built app at $APP — run 'make build' first"

# An app that is older than its sources would put a stale build in the
# image — and the image is what people download.
STALE="$(find "$ROOT/src" "$ROOT/src-tauri/src" -type f -newer "$APP" 2>/dev/null | head -1 || true)"
if [ -n "$STALE" ]; then
	note "⚠️  the built app is older than $STALE — 'make build' first, or the image carries the old build"
fi

# Tauri's own naming: arm64 is "aarch64", x86_64 is "x64".
case "$(uname -m)" in
arm64) ARCH="aarch64" ;;
x86_64) ARCH="x64" ;;
*) ARCH="$(uname -m)" ;;
esac

OUT_DIR="$BUNDLE_DIR/dmg"
OUT="$OUT_DIR/${PRODUCT}_${VERSION}_${ARCH}.dmg"

STAGE="$(mktemp -d)"
ditto "$APP" "$STAGE/$PRODUCT.app"
# The arrow back to /Applications — the way a disk image says "drag me
# over there". A symlink, not a copy: the app is installed, not moved.
ln -s /Applications "$STAGE/Applications"
# The volume gets the app's icon, the way Tauri's own image does.
if [ -f "$ICON" ]; then
	cp "$ICON" "$STAGE/.VolumeIcon.icns"
fi

mkdir -p "$OUT_DIR"
rm -f "$OUT"

note "==> Building the disk image ($PRODUCT $VERSION, $ARCH, APFS)"
hdiutil create \
	-volname "$PRODUCT" \
	-fs APFS \
	-format UDZO \
	-srcfolder "$STAGE" \
	"$OUT" >/dev/null

# Read the filesystem back out of the image — a disk image that is
# quietly HFS+ again would fail on exactly the machines this change is
# about.
if ! hdiutil imageinfo "$OUT" 2>/dev/null | grep -qi "Apple_APFS"; then
	die "the image does not look like an APFS one — $OUT"
fi
note "✓ $OUT"

sign_and_notarize "$OUT"
