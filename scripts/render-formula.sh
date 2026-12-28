#!/usr/bin/env bash
# Fill packaging/homebrew/start-tui.rb.in with the version, URL and checksums of one release and
# write a formula Homebrew can install. It only writes a file: it publishes and installs nothing.
#
# Usage: scripts/render-formula.sh --checksums <SHA256SUMS> [--base-url <url>] [--out <file>]
#   --checksums  The release's SHA256SUMS file (one "<sha256>  <archive>" line per platform).
#   --base-url   Where the archives are served from (default: this version's GitHub release).
#                A file:// URL works, for trying the formula against local archives.
#   --out        Formula to write (default: dist/start-tui.rb).
set -euo pipefail

# Paths given by the caller are relative to where they ran the script, not to the repo root.
ROOT=$(cd "$(dirname "$0")/.." && pwd)
TEMPLATE="$ROOT/packaging/homebrew/start-tui.rb.in"

CHECKSUMS=""
BASE_URL=""
OUT="$ROOT/dist/start-tui.rb"

while [ $# -gt 0 ]; do
  case "$1" in
    --checksums | --base-url | --out)
      if [ $# -lt 2 ]; then
        echo "error: $1 needs a value" >&2
        exit 2
      fi
      case "$1" in
        --checksums) CHECKSUMS="$2" ;;
        --base-url) BASE_URL="$2" ;;
        --out) OUT="$2" ;;
      esac
      shift 2
      ;;
    *)
      echo "error: unknown option: $1" >&2
      echo "usage: $0 --checksums <SHA256SUMS> [--base-url <url>] [--out <file>]" >&2
      exit 2
      ;;
  esac
done

if [ -z "$CHECKSUMS" ]; then
  echo "error: --checksums is required" >&2
  exit 2
fi
if [ ! -f "$CHECKSUMS" ]; then
  echo "error: no such checksum file: $CHECKSUMS" >&2
  exit 1
fi

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)
if [ -z "$VERSION" ]; then
  echo "error: could not read the version from Cargo.toml" >&2
  exit 1
fi
if [ -z "$BASE_URL" ]; then
  BASE_URL="https://github.com/AntJanus/start-tui/releases/download/v${VERSION}"
fi

checksum_for() {
  local archive="start-tui-v${VERSION}-$1.tar.gz"
  local checksum
  checksum=$(awk -v archive="$archive" '$2 == archive || $2 == "*" archive { print $1 }' "$CHECKSUMS")
  if [ -z "$checksum" ]; then
    echo "error: $CHECKSUMS has no checksum for $archive" >&2
    return 1
  fi
  if ! [[ "$checksum" =~ ^[0-9a-f]{64}$ ]]; then
    echo "error: $CHECKSUMS does not hold exactly one SHA-256 checksum for $archive" >&2
    return 1
  fi
  echo "$checksum"
}

MACOS_ARM=$(checksum_for aarch64-apple-darwin)
MACOS_INTEL=$(checksum_for x86_64-apple-darwin)
LINUX_INTEL=$(checksum_for x86_64-unknown-linux-gnu)

FORMULA=$(sed \
  -e '/^#%/d' \
  -e "s|@VERSION@|${VERSION}|g" \
  -e "s|@BASE_URL@|${BASE_URL}|g" \
  -e "s|@SHA256_AARCH64_APPLE_DARWIN@|${MACOS_ARM}|" \
  -e "s|@SHA256_X86_64_APPLE_DARWIN@|${MACOS_INTEL}|" \
  -e "s|@SHA256_X86_64_UNKNOWN_LINUX_GNU@|${LINUX_INTEL}|" \
  "$TEMPLATE")

mkdir -p "$(dirname "$OUT")"
printf '%s\n' "$FORMULA" > "$OUT"
echo "Wrote $OUT"
