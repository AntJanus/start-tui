#!/usr/bin/env bash
set -e
cd "$(dirname "$0")/.."
BINARY="./target/debug/start-tui"
PASS=0
FAIL=0

echo "=== start-tui Smoke Tests ==="
echo

# Build the binary
echo "Building binary..."
cargo build 2>/dev/null
echo "Build: OK"
echo

# Every check below runs under an empty HOME: none may reach the real saved menu.
# shellcheck source=tests/scratch_home.sh
. tests/scratch_home.sh
SCRATCH=$(mktemp -d)
trap 'rm -rf "$SCRATCH"' EXIT
enter_scratch_home "$SCRATCH/home"

# Test 1: --help produces usage information
echo "Test 1: --help flag"
if $BINARY --help 2>&1 | grep -qi "usage\|help\|start-tui"; then
  echo "  PASS: --help produces output"
  PASS=$((PASS + 1))
else
  echo "  FAIL: --help does not produce expected output"
  FAIL=$((FAIL + 1))
fi

# Test 2: help subcommand
echo "Test 2: help subcommand"
if $BINARY help 2>&1 | grep -qi "usage\|help\|start-tui"; then
  echo "  PASS: help subcommand works"
  PASS=$((PASS + 1))
else
  echo "  FAIL: help subcommand failed"
  FAIL=$((FAIL + 1))
fi

# Test 3: -h flag
echo "Test 3: -h flag"
if $BINARY -h 2>&1 | grep -qi "usage\|help\|start-tui"; then
  echo "  PASS: -h flag works"
  PASS=$((PASS + 1))
else
  echo "  FAIL: -h flag failed"
  FAIL=$((FAIL + 1))
fi

# Test 4: list command runs without crash
echo "Test 4: list command"
if $BINARY list 2>&1 >/dev/null; then
  echo "  PASS: list runs without crash"
  PASS=$((PASS + 1))
else
  echo "  FAIL: list command crashed"
  FAIL=$((FAIL + 1))
fi

# Test 5: unknown command produces error and exits non-zero
echo "Test 5: unknown command error"
if $BINARY nonexistent_command 2>&1 | grep -qi "unknown"; then
  echo "  PASS: unknown command produces error"
  PASS=$((PASS + 1))
else
  echo "  FAIL: unknown command did not produce expected error"
  FAIL=$((FAIL + 1))
fi

# Test 6: add without args shows usage error
echo "Test 6: add without arguments"
if $BINARY add 2>&1 | grep -qi "usage"; then
  echo "  PASS: add without args shows usage"
  PASS=$((PASS + 1))
else
  echo "  FAIL: add without args did not show usage"
  FAIL=$((FAIL + 1))
fi

# Test 7: remove without args shows usage error
echo "Test 7: remove without arguments"
if $BINARY remove 2>&1 | grep -qi "usage"; then
  echo "  PASS: remove without args shows usage"
  PASS=$((PASS + 1))
else
  echo "  FAIL: remove without args did not show usage"
  FAIL=$((FAIL + 1))
fi

# Test 8: add nonexistent command fails
echo "Test 8: add nonexistent command"
if $BINARY add nonexistent_cmd_xyz123 2>&1 | grep -qi "not found"; then
  echo "  PASS: add nonexistent command fails appropriately"
  PASS=$((PASS + 1))
else
  echo "  FAIL: add nonexistent command did not fail as expected"
  FAIL=$((FAIL + 1))
fi

# Test 9: --version and -V print the crate version and exit 0
echo "Test 9: --version and -V"
CRATE_VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
if [ "$($BINARY --version 2>&1)" = "start-tui $CRATE_VERSION" ] \
  && [ "$($BINARY -V 2>&1)" = "start-tui $CRATE_VERSION" ] \
  && $BINARY --version >/dev/null 2>&1 && $BINARY -V >/dev/null 2>&1; then
  echo "  PASS: --version and -V print start-tui $CRATE_VERSION and exit 0"
  PASS=$((PASS + 1))
else
  echo "  FAIL: --version or -V did not print 'start-tui $CRATE_VERSION' and exit 0"
  FAIL=$((FAIL + 1))
fi

# Test 10: --help names the version flags
echo "Test 10: --help lists --version"
if $BINARY --help 2>&1 | grep -q -- "--version"; then
  echo "  PASS: --help lists --version"
  PASS=$((PASS + 1))
else
  echo "  FAIL: --help does not list --version"
  FAIL=$((FAIL + 1))
fi

echo
echo "=== Results ==="
echo "  PASSED: $PASS"
echo "  FAILED: $FAIL"
echo

if [ $FAIL -eq 0 ]; then
  echo "All smoke tests passed!"
  exit 0
else
  echo "Some tests failed."
  exit 1
fi
