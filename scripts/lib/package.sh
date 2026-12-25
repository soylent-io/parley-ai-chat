# shellcheck shell=bash
# Shared by the packaging scripts. Source after setting ROOT (repository root).
# Changes to ROOT (so rustup picks the pinned toolchain) and sets APP_ID, APP_NAME,
# APP_SHORT_NAME, APP_VERSION and APP_MAINTAINER from crates/parley-app/Cargo.toml, plus
# APP_NUMERIC_VERSION (0.2.0 for 0.2.0-rc1; macOS and MSI accept only numbers) and
# APP_PKG_VERSION (0.2.0~rc1; sorts before 0.2.0 in dpkg and rpm, which reject or misorder "-").

# shellcheck source-path=SCRIPTDIR source=dotenv.sh
. "$(dirname "${BASH_SOURCE[0]}")/dotenv.sh"
# OUT (output dir) stays relative to the caller's directory.
if [[ -n "${OUT:-}" ]]; then OUT="$(mkdir -p "$OUT" && cd -- "$OUT" >/dev/null && pwd)"; fi
cd "$ROOT" || exit 1

# Windows has `python`, not always `python3`, or a python3 stub that only opens the Store.
for PYTHON in python3 python ""; do
  if [[ -n "$PYTHON" ]] && "$PYTHON" -c "" 2>/dev/null; then break; fi
done
[[ -n "$PYTHON" ]] || { echo "python3 not found" >&2; exit 1; }

# shellcheck disable=SC2034 # used by the sourcing scripts
{
  read -r APP_ID
  read -r APP_NAME
  read -r APP_SHORT_NAME
  read -r APP_VERSION
  read -r APP_MAINTAINER
} < <(cargo metadata --no-deps --format-version 1 | "$PYTHON" -c '
import json, sys
p = next(p for p in json.load(sys.stdin)["packages"] if p["name"] == "parley-app")
app = p["metadata"]["app"]
# Binary write: no CRLF line ends on Windows.
values = [app["id"], app["name"], app["short-name"], p["version"], p["metadata"]["deb"]["maintainer"]]
sys.stdout.buffer.write("".join(v + "\n" for v in values).encode())') ||
  { echo "cannot read app metadata from Cargo.toml (cargo metadata failed?)" >&2; exit 1; }

# Releases are X.Y.Z or X.Y.Z-rcN: the mappings below cover no other SemVer forms.
[[ "$APP_VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-rc[0-9]+)?$ ]] ||
  { echo "app version $APP_VERSION is not X.Y.Z or X.Y.Z-rcN" >&2; exit 1; }
# shellcheck disable=SC2034 # used by the sourcing scripts
{
  APP_NUMERIC_VERSION="${APP_VERSION%%-*}"
  APP_PKG_VERSION="$APP_NUMERIC_VERSION"
  if [[ "$APP_VERSION" == *-* ]]; then APP_PKG_VERSION+="~${APP_VERSION#*-}"; fi
}

# artifact_name OS ARCH SUFFIX EXT -> parley_<version>_<os>_<arch><suffix>.<ext>
artifact_name() {
  printf '%s_%s_%s_%s%s.%s' "$APP_SHORT_NAME" "$APP_VERSION" "$1" "$2" "$3" "$4"
}

# min_macos: prints the bundle's minimum macOS. Builds need it as MACOSX_DEPLOYMENT_TARGET.
min_macos() {
  "$PYTHON" -c 'import plistlib, sys; print(plistlib.load(open(sys.argv[1], "rb"))["LSMinimumSystemVersion"])' \
    "$ROOT/packaging/macos/Info.plist"
}

# signing_load NAME...: exports each NAME that is empty in the environment and set
# in the main clone's .env (which may be missing).
signing_load() {
  local file name val
  file="$(dotenv_main_file "$ROOT")"
  [[ -f "$file" ]] || return 0
  for name in "$@"; do
    [[ -n "${!name:-}" ]] && continue
    val="$(dotenv_value "$file" "$name")"
    [[ -n "$val" ]] && export "$name=$val"
  done
  return 0
}

# signing_complete NAME...: true when every variable is non-empty. Warns (names only)
# when some are set and others missing, so a typo does not silently mean unsigned.
signing_complete() {
  local name missing=()
  for name in "$@"; do
    [[ -n "${!name:-}" ]] || missing+=("$name")
  done
  [[ ${#missing[@]} -eq 0 ]] && return 0
  [[ ${#missing[@]} -eq $# ]] || echo "warning: signing variables missing: ${missing[*]}" >&2
  return 1
}

# without_env NAME... -- COMMAND...: runs COMMAND without the named variables.
# Builds run this way, so dependencies' build scripts don't see signing credentials.
without_env() {
  local args=()
  while [[ "$1" != -- ]]; do args+=(-u "$1"); shift; done
  shift
  env "${args[@]}" "$@"
}
