#!/usr/bin/env bash
# Build start-tui in release mode and package it as a tar.gz with a SHA-256 checksum file.
# The release workflow and a local run use this same script, so what CI would publish can be
# produced and checked on this machine first. It never uploads anything.
#
# Usage: scripts/package-release.sh [--target <triple>] [--tag <vX.Y.Z>] [--out <dir>]
#   --target  Rust target triple to build for (default: the host triple).
#   --tag     Refuse to run unless this equals "v" + the Cargo.toml version.
#   --out     Directory for the archive and checksum (default: dist).
set -euo pipefail

cd "$(dirname "$0")/.."

TARGET=""
TAG=""
OUT="dist"

while [ $# -gt 0 ]; do
  case "$1" in
    --target | --tag | --out)
      if [ $# -lt 2 ]; then
        echo "error: $1 needs a value" >&2
        exit 2
      fi
      case "$1" in
        --target) TARGET="$2" ;;
        --tag) TAG="$2" ;;
        --out) OUT="$2" ;;
      esac
      shift 2
      ;;
    *)
      echo "error: unknown option: $1" >&2
      echo "usage: $0 [--target <triple>] [--tag <vX.Y.Z>] [--out <dir>]" >&2
      exit 2
      ;;
  esac
done

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
if [ -z "$VERSION" ]; then
  echo "error: could not read the version from Cargo.toml" >&2
  exit 1
fi

# Tags have run ahead of the manifest before (v1.0 against 0.1.0); a mismatched tag would
# publish a binary that reports the wrong version.
if [ -n "$TAG" ] && [ "$TAG" != "v${VERSION}" ]; then
  echo "error: tag '$TAG' does not match Cargo.toml version (expected v${VERSION}); bump Cargo.toml first" >&2
  exit 1
fi

HOST=$(rustc -vV | sed -n 's/^host: //p')
if [ -n "$TARGET" ]; then
  cargo build --release --locked --target "$TARGET"
  BINARY_DIR="target/${TARGET}/release"
else
  TARGET="$HOST"
  cargo build --release --locked
  BINARY_DIR="target/release"
fi

if command -v sha256sum >/dev/null 2>&1; then
  sha256() { sha256sum "$@"; }
else
  sha256() { shasum -a 256 "$@"; }
fi

NAME="start-tui-v${VERSION}-${TARGET}"
ARCHIVE="${NAME}.tar.gz"

mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)
STAGING=$(mktemp -d)
trap 'rm -rf "$STAGING"' EXIT

mkdir "$STAGING/$NAME"
install -m 755 "$BINARY_DIR/start-tui" "$STAGING/$NAME/start-tui"
install -m 644 LICENSE README.md "$STAGING/$NAME/"

tar -czf "$OUT/$ARCHIVE" -C "$STAGING" "$NAME"
# Run from the output directory so the checksum file names the archive without a path and
# `sha256sum -c` / `shasum -a 256 -c` work wherever the files are downloaded to.
(cd "$OUT" && sha256 "$ARCHIVE" > "$ARCHIVE.sha256")

echo "Wrote $OUT/$ARCHIVE"
echo "Wrote $OUT/$ARCHIVE.sha256"
