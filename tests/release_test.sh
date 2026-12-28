#!/usr/bin/env bash
# Checks for the release packaging script and the release workflow. Nothing here touches the
# network or publishes anything: the script is run against a throwaway output directory.
set -u
cd "$(dirname "$0")/.."

SCRIPT="scripts/package-release.sh"
WORKFLOW=".github/workflows/release.yml"
PASS=0
FAIL=0

check() {
  local description="$1"
  shift
  if "$@" >/dev/null 2>&1; then
    echo "  PASS: $description"
    PASS=$((PASS + 1))
  else
    echo "  FAIL: $description"
    FAIL=$((FAIL + 1))
  fi
}

fails_with() {
  # fails_with <expected stderr fragment> <command...>: command must exit non-zero and say so.
  local fragment="$1"
  shift
  local output
  if output=$("$@" 2>&1); then
    return 1
  fi
  echo "$output" | grep -qi "$fragment"
}

echo "=== start-tui release packaging tests ==="

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
HOST=$(rustc -vV | sed -n 's/^host: //p')
OUT=$(mktemp -d)
trap 'rm -rf "$OUT"' EXIT
# Everything below, the built binary included, runs under an empty HOME.
# shellcheck source=tests/scratch_home.sh
. tests/scratch_home.sh
enter_scratch_home "$OUT/home"

ARCHIVE_NAME="start-tui-v${VERSION}-${HOST}.tar.gz"
ARCHIVE="$OUT/$ARCHIVE_NAME"

echo "Script exists and is executable"
check "scripts/package-release.sh is executable" test -x "$SCRIPT"

echo "Argument handling"
check "unknown option is rejected" fails_with "unknown" "$SCRIPT" --bogus
check "--tag that disagrees with Cargo.toml is rejected" \
  fails_with "does not match" "$SCRIPT" --tag "v${VERSION}9" --out "$OUT/unused"
check "--tag without the v prefix is rejected" \
  fails_with "does not match" "$SCRIPT" --tag "${VERSION}" --out "$OUT/unused"
check "no archive is written when the tag check fails" test ! -e "$OUT/unused"

echo "Packaging for the host target (this runs a release build)"
check "script exits 0 for the matching tag" "$SCRIPT" --tag "v${VERSION}" --out "$OUT"
check "archive is named start-tui-v<version>-<target>.tar.gz" test -f "$ARCHIVE"
check "checksum file sits next to the archive" test -f "$ARCHIVE.sha256"
check "checksum file verifies the archive" bash -c "cd '$OUT' && shasum -a 256 -c '$ARCHIVE_NAME.sha256'"
check "checksum file names the archive without a directory" \
  grep -q "  ${ARCHIVE_NAME}\$" "$ARCHIVE.sha256"

LISTING=$(tar -tzf "$ARCHIVE" 2>/dev/null)
TOP="start-tui-v${VERSION}-${HOST}"
check "archive holds the binary under one top-level directory" \
  grep -qx "${TOP}/start-tui" <<<"$LISTING"
check "archive holds LICENSE" grep -qx "${TOP}/LICENSE" <<<"$LISTING"
check "archive holds README.md" grep -qx "${TOP}/README.md" <<<"$LISTING"
check "archive has nothing outside that directory" \
  bash -c "! grep -v '^${TOP}/' <<<\"\$1\"" _ "$LISTING"

EXTRACT=$(mktemp -d)
tar -xzf "$ARCHIVE" -C "$EXTRACT" 2>/dev/null
check "extracted binary is executable" test -x "$EXTRACT/$TOP/start-tui"
check "extracted binary runs and prints usage" \
  bash -c "'$EXTRACT/$TOP/start-tui' --help 2>&1 | grep -qi usage"
check "extracted binary prints its own version" \
  bash -c "[ \"\$('$EXTRACT/$TOP/start-tui' --version)\" = 'start-tui ${VERSION}' ]"
rm -rf "$EXTRACT"

echo "Explicit --target"
TARGET_OUT=$(mktemp -d)
check "script accepts --target" "$SCRIPT" --target "$HOST" --out "$TARGET_OUT"
check "--target archive carries the target in its name" test -f "$TARGET_OUT/$ARCHIVE_NAME"
rm -rf "$TARGET_OUT"

echo "Release workflow"
check "$WORKFLOW exists" test -f "$WORKFLOW"
workflow_check() {
  python3 -I - "$WORKFLOW" <<'PYTHON'
import sys
import yaml

workflow = yaml.safe_load(open(sys.argv[1]))
# PyYAML reads the bare key `on` as the boolean True.
triggers = workflow.get("on", workflow.get(True))
tags = triggers["push"]["tags"]
assert not triggers["push"].get("branches"), "release must trigger on tags only"
assert tags and all(pattern.startswith("v") for pattern in tags), tags

jobs = workflow["jobs"]
build = jobs["build"]
targets = {entry["target"] for entry in build["strategy"]["matrix"]["include"]}
assert any("apple-darwin" in target for target in targets), targets
assert any("linux" in target for target in targets), targets
assert build["strategy"]["fail-fast"] is False

build_steps = "\n".join(str(step) for step in build["steps"])
assert "scripts/package-release.sh" in build_steps, "build must use the shared script"

release = jobs["release"]
assert "build" in (release["needs"] if isinstance(release["needs"], list) else [release["needs"]])
assert release["permissions"]["contents"] == "write"
assert "permissions" not in build or build["permissions"].get("contents") != "write"
PYTHON
}
check "workflow triggers on version tags only and builds macOS and Linux through the script" workflow_check

echo
echo "=== Results ==="
echo "  PASSED: $PASS"
echo "  FAILED: $FAIL"
echo

if [ "$FAIL" -eq 0 ]; then
  echo "All release tests passed!"
  exit 0
else
  echo "Some release tests failed."
  exit 1
fi
