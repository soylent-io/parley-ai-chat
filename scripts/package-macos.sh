#!/usr/bin/env bash
# Build the .app bundle and the .dmg for one macOS architecture.
#
#   scripts/package-macos.sh [--target aarch64-apple-darwin|x86_64-apple-darwin] [--no-build] [--out DIR]
#
# Writes <out>/parley_<version>_macos_<arch>[-unsigned].dmg (default out: dist/) and prints its path.
# Signs with Developer ID and notarizes when all APPLE_* variables from dot.env are set
# (environment first, then the main clone's .env); otherwise signs ad hoc and adds -unsigned.
# Secret values are never printed.
set -Eeuo pipefail
# Many of the tools fail silently.
trap 'echo "${BASH_SOURCE[0]}:$LINENO failed ($?)" >&2' ERR

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TARGET=""
BUILD=1
OUT="$ROOT/dist"
while [[ $# -gt 0 ]]; do
  case "$1" in
    --target) TARGET="$2"; shift 2 ;;
    --no-build) BUILD=0; shift ;;
    --out) OUT="$2"; shift 2 ;;
    -h|--help) sed -n '2,/^set /{/^#/p;}' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

# shellcheck source-path=SCRIPTDIR source=lib/package.sh
. "$(dirname "$0")/lib/package.sh"
[[ -n "$TARGET" ]] || TARGET="$(rustc -vV | sed -n 's/^host: //p')"
case "$TARGET" in
  aarch64-apple-darwin) ARCH=arm64 ;;
  x86_64-apple-darwin) ARCH=x86_64 ;;
  *) echo "unsupported target: $TARGET" >&2; exit 2 ;;
esac
SIGNING_VARS=(APPLE_CERTIFICATE_P12 APPLE_TEAM_ID APPLE_API_KEY_ID APPLE_API_ISSUER APPLE_API_KEY_P8)
# The .p12 may have no password, so APPLE_CERTIFICATE_PASSWORD may be empty.
signing_load "${SIGNING_VARS[@]}" APPLE_CERTIFICATE_PASSWORD

MACOSX_DEPLOYMENT_TARGET="$(min_macos)"
export MACOSX_DEPLOYMENT_TARGET
if [[ $BUILD -eq 1 ]]; then
  # Cargo does not relink when only the minimum macOS changes.
  cargo clean --quiet --release -p parley-app --target "$TARGET"
  without_env "${SIGNING_VARS[@]}" APPLE_CERTIFICATE_PASSWORD -- \
    cargo build --release -p parley-app --locked --target "$TARGET"
fi
BIN="${CARGO_TARGET_DIR:-$ROOT/target}/$TARGET/release/$APP_SHORT_NAME"
[[ -x "$BIN" ]] || { echo "binary not found: $BIN" >&2; exit 1; }
# Fail unless the binary has exactly the installer's architecture.
archs="$(lipo -archs "$BIN")"
[[ "$archs" == "$ARCH" ]] || { echo "$BIN has architecture '$archs', expected '$ARCH'" >&2; exit 1; }
minos="$(vtool -show-build "$BIN" | awk '$1 == "minos" || $1 == "version" { print $2; exit }')"
[[ "$minos" == "$MACOSX_DEPLOYMENT_TARGET" ]] ||
  { echo "$BIN needs macOS '$minos', expected '$MACOSX_DEPLOYMENT_TARGET'" >&2; exit 1; }

work="$(mktemp -d)"
KEYCHAIN=""
SEARCH_LIST=()
cleanup() {
  if [[ ${#SEARCH_LIST[@]} -gt 0 ]]; then security list-keychains -d user -s "${SEARCH_LIST[@]}" || true; fi
  if [[ -n "$KEYCHAIN" ]]; then security delete-keychain "$KEYCHAIN" 2>/dev/null || true; fi
  rm -rf "$work"
}
trap cleanup EXIT

# .app bundle
APP="$work/dmg/$APP_NAME.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/$APP_SHORT_NAME"
cp "$ROOT/packaging/icons/parley.icns" "$APP/Contents/Resources/$APP_SHORT_NAME.icns"
# The menu bar shows the first word of the name.
sed -e "s|@NAME@|$APP_NAME|g" -e "s|@MENU_NAME@|${APP_NAME%% *}|g" -e "s|@SHORT_NAME@|$APP_SHORT_NAME|g" \
  -e "s|@ID@|$APP_ID|g" -e "s|@VERSION@|$APP_NUMERIC_VERSION|g" \
  "$ROOT/packaging/macos/Info.plist" >"$APP/Contents/Info.plist"
plutil -lint -s "$APP/Contents/Info.plist"

if signing_complete "${SIGNING_VARS[@]}"; then
  SUFFIX=""
  KEYCHAIN="$work/signing.keychain-db"
  kc_password="$(uuidgen)"
  base64 --decode <<<"$APPLE_CERTIFICATE_P12" >"$work/cert.p12"
  security create-keychain -p "$kc_password" "$KEYCHAIN"
  security set-keychain-settings -lut 3600 "$KEYCHAIN"
  security unlock-keychain -p "$kc_password" "$KEYCHAIN"
  security import "$work/cert.p12" -k "$KEYCHAIN" -P "${APPLE_CERTIFICATE_PASSWORD:-}" -T /usr/bin/codesign >/dev/null
  security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$kc_password" "$KEYCHAIN" >/dev/null
  rm -f "$work/cert.p12"
  # codesign finds the identity only while the keychain is in the search list
  # (as in GitHub's signing guide); the old list is restored on exit.
  while IFS= read -r kc; do SEARCH_LIST+=("$kc"); done < <(security list-keychains -d user | sed 's/^ *"//; s/"$//')
  security list-keychains -d user -s "$KEYCHAIN" ${SEARCH_LIST[@]+"${SEARCH_LIST[@]}"}
  identity="$(security find-identity -v -p codesigning "$KEYCHAIN" |
    awk -v team="($APPLE_TEAM_ID)" '/Developer ID Application/ && index($0, team) { print $2; exit }')"
  [[ -n "$identity" ]] || { echo "no Developer ID Application identity for team $APPLE_TEAM_ID" >&2; exit 1; }
  sign() { codesign --force --options runtime --timestamp --keychain "$KEYCHAIN" --sign "$identity" "$@"; }
else
  SUFFIX="-unsigned"
  echo "Apple signing variables incomplete: building an ad-hoc signed, unsigned .dmg" >&2
  sign() { codesign --force --sign - "$@"; }
fi
sign "$APP" # also signs the main executable; the bundle has no nested code
codesign --verify --strict "$APP"

# notarize FILE: submits a .zip or .dmg and waits; fails unless Apple accepts it.
notarize() {
  local auth=(--key "$work/api-key.p8" --key-id "$APPLE_API_KEY_ID" --issuer "$APPLE_API_ISSUER") result status id
  result="$(xcrun notarytool submit "$1" "${auth[@]}" --wait --timeout 30m --output-format plist)" || true
  status="$(plutil -extract status raw -o - - <<<"$result" 2>/dev/null)" ||
    { echo "notarization did not finish: $result" >&2; exit 1; }
  [[ "$status" != "Accepted" ]] || return 0
  id="$(plutil -extract id raw -o - - <<<"$result")"
  echo "notarization $status (submission $id):" >&2
  xcrun notarytool log "$id" "${auth[@]}" >&2 || true
  exit 1
}

if [[ -z "$SUFFIX" ]]; then
  # Stapled before the .dmg is made: the installed app then launches offline too.
  base64 --decode <<<"$APPLE_API_KEY_P8" >"$work/api-key.p8"
  ditto -c -k --keepParent "$APP" "$work/app.zip"
  notarize "$work/app.zip"
  xcrun stapler staple -q "$APP"
fi

# .dmg with an Applications link
ln -s /Applications "$work/dmg/Applications"
DMG="$work/$(artifact_name macos "$ARCH" "$SUFFIX" dmg)"
# hdiutil's own estimate can be too small. The free space is compressed away.
size=$(($(du -sm "$work/dmg" | cut -f1) + 50))m
for attempt in 1 2 3; do # hdiutil sometimes fails with "Resource busy" on CI
  hdiutil create -quiet -volname "$APP_NAME" -srcfolder "$work/dmg" -size "$size" -format UDZO -ov "$DMG" && break
  [[ $attempt -lt 3 ]] || { echo "hdiutil could not create the .dmg" >&2; exit 1; }
  sleep 5
done

if [[ -z "$SUFFIX" ]]; then
  sign "$DMG"
  notarize "$DMG"
  xcrun stapler staple -q "$DMG"
fi
mv -f "$DMG" "$OUT/" # only finished installers reach OUT
echo "$OUT/${DMG##*/}"
