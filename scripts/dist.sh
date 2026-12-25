#!/usr/bin/env bash
# Cross-build release binaries on a Linux build host via acola and bring them back.
#
#   scripts/dist.sh [--host HOST] [windows] [macos-arm64] [macos-x86_64]
#
# No platform given: all three. On the host (default acola-builder-linux): cargo-xwin for
# Windows, cargo-zigbuild for macOS. .acola keeps target/ there; only the binaries come
# back, to dist/target/<triple>/release/. Make a .dmg from one on a Mac:
#   CARGO_TARGET_DIR=dist/target scripts/package-macos.sh --target aarch64-apple-darwin --no-build
# Linux packages: run package-linux.sh on the host (docs/release.md).
# Requires: acola (ACOLA, default ~/bin/acola) and the toolchains on the host.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ACOLA="${ACOLA:-$HOME/bin/acola}"
HOST="acola-builder-linux"
PLATFORMS=()
while [[ $# -gt 0 ]]; do
  case "$1" in
    --host) HOST="$2"; shift 2 ;;
    windows|macos-arm64|macos-x86_64) PLATFORMS+=("$1"); shift ;;
    -h|--help) sed -n '2,/^set /{/^#/p;}' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done
[[ ${#PLATFORMS[@]} -gt 0 ]] || PLATFORMS=(windows macos-arm64 macos-x86_64)
[[ -x "$ACOLA" ]] || { echo "acola not found at $ACOLA (set ACOLA)" >&2; exit 1; }

# shellcheck source-path=SCRIPTDIR source=lib/package.sh
. "$(dirname "$0")/lib/package.sh"
# shellcheck disable=SC2016 # expands on the host
remote='set -eu; . ~/.acola/env/profile; PATH=~/.acola/env/bin:$PATH'
# cargo-zigbuild targets a newer macOS by default.
remote+="; export MACOSX_DEPLOYMENT_TARGET=$(min_macos)"
bins=()
for p in "${PLATFORMS[@]}"; do
  case "$p" in
    windows) build="xwin build"; triple=x86_64-pc-windows-msvc; bin=$APP_SHORT_NAME.exe ;;
    macos-arm64) build=zigbuild; triple=aarch64-apple-darwin; bin=$APP_SHORT_NAME ;;
    macos-x86_64) build=zigbuild; triple=x86_64-apple-darwin; bin=$APP_SHORT_NAME ;;
  esac
  out="target/$triple/release"
  remote+="; cargo $build --release -p parley-app --locked --target $triple"
  remote+="; mkdir -p dist/$out; cp $out/$bin dist/$out/"
  bins+=("dist/$out/$bin")
done

"$ACOLA" "$HOST" -- sh -c "$remote"
ls "${bins[@]}"
