#!/usr/bin/env bash
# Real-terminal check: Ctrl+C closes the menu from every screen and restores the terminal.
# Needs python3 and a unix pseudo-terminal, so it is skipped on Windows. Uses a throwaway HOME.
set -e
cd "$(dirname "$0")/.."

case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*) echo "pty test: skipped (no pseudo-terminal on Windows)"; exit 0 ;;
esac
if ! command -v python3 >/dev/null 2>&1; then
  echo "pty test: python3 is required" >&2
  exit 1
fi

echo "=== start-tui pty Tests ==="
cargo build 2>/dev/null
python3 -I tests/pty_ctrl_c.py ./target/debug/start-tui
