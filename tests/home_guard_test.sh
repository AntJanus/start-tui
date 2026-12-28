#!/usr/bin/env bash
# Checks tests/home_guard.sh itself: a command that stays out of the made-up home passes, and a
# command that opens, rewrites or adds to the menu, the crash report or the history there fails
# loudly. Offline, seconds.
set -u
cd "$(dirname "$0")/.."

GUARD="tests/home_guard.sh"
PASS=0
FAIL=0

passes() {
  local description="$1"
  shift
  if "$GUARD" "$@" >/dev/null 2>&1; then
    echo "  PASS: $description"
    PASS=$((PASS + 1))
  else
    echo "  FAIL: $description"
    FAIL=$((FAIL + 1))
  fi
}

fails() {
  local description="$1"
  shift
  if "$GUARD" "$@" >/dev/null 2>&1; then
    echo "  FAIL: $description"
    FAIL=$((FAIL + 1))
  else
    echo "  PASS: $description"
    PASS=$((PASS + 1))
  fi
}

echo "=== start-tui home guard tests ==="

passes "a command that never looks in HOME passes" true
passes "a command may use a scratch folder of its own" \
  sh -c 'dir=$(mktemp -d) && echo ok >"$dir/f" && rm -rf "$dir"'
passes "the command sees a HOME and none of the XDG folders" \
  sh -c 'test -n "$HOME" && test -z "$XDG_CONFIG_HOME"'
passes "the exit status of the command comes back" sh -c 'exit 0'
fails "a failing command fails the guard" sh -c 'exit 3'
fails "a command that rewrites the saved menu fails" \
  sh -c 'echo changed >>"$HOME/.config/start-tui/marker.txt"'
fails "a command that creates a menu fails" \
  sh -c 'echo "{}" >"$HOME/.config/start-tui/config.json"'
fails "a command that writes a crash report fails" \
  sh -c 'mkdir -p "$HOME/.local/state/start-tui" && echo x >"$HOME/.local/state/start-tui/crash.log"'
fails "a command that appends to the shell history fails" \
  sh -c 'echo "ls" >>"$HOME/.zsh_history"'
if [ "$(uname -s)" = "Darwin" ] && command -v sandbox-exec >/dev/null 2>&1; then
  fails "a command that only reads the saved menu is killed on macOS" \
    sh -c 'cat "$HOME/.config/start-tui/marker.txt"'
  fails "a command that only reads the shell history is killed on macOS" \
    sh -c 'cat "$HOME/.zsh_history"'
  fails "a command that only looks whether a menu exists is killed on macOS" \
    sh -c 'test -e "$HOME/Library/Application Support/start-tui/config.json"'
fi

echo
echo "  PASSED: $PASS"
echo "  FAILED: $FAIL"
[ "$FAIL" -eq 0 ]
