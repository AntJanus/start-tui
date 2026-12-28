#!/usr/bin/env bash
# Runs a command (a test run, a script) with HOME pointing at a made-up home and proves that
# nothing opens the saved menu, the crash report, the debug log or the shell history there, nor
# the same files in the real home:
#   tests/home_guard.sh cargo test
#   tests/home_guard.sh bash tests/smoke_test.sh
#
# The made-up home holds a marker in each of those files. On macOS the command also runs under
# sandbox-exec, which kills the process the moment it opens (or looks at) any of those paths, in
# the made-up home or the real one, so a test that reaches one fails loudly instead. On any
# system the marker files must come out of the run byte for byte as they went in, and no file may
# have appeared beside them. The real home's files are never opened by this script: the sandbox
# only denies them.
set -u

if [ "$#" -eq 0 ]; then
  echo "usage: tests/home_guard.sh <command> [args...]" >&2
  exit 2
fi

SCRATCH_PARENT="${TMPDIR:-/tmp}"
FAKE_HOME=$(mktemp -d "${SCRATCH_PARENT%/}/start-tui-home-guard.XXXXXX") || exit 2
# The sandbox matches real paths, and a temporary folder on macOS is reached through a link.
FAKE_HOME=$(cd "$FAKE_HOME" && pwd -P) || exit 2
PROFILE="$FAKE_HOME.sb"
trap 'rm -rf "$FAKE_HOME" "$PROFILE"' EXIT

REAL_HOME="$HOME"
PASSWD_HOME=$(perl -e 'print((getpwuid($<))[7])' 2>/dev/null || true)

# Every file the program could open for the user, under a home: the menu (both places it is
# saved), the debug log beside it, the crash report (state and cache folders) and the histories.
guarded_paths() {
  local home="$1"
  printf '%s\n' \
    "$home/.config/start-tui" \
    "$home/Library/Application Support/start-tui" \
    "$home/Library/Caches/start-tui" \
    "$home/.local/state/start-tui" \
    "$home/.cache/start-tui" \
    "$home/.zsh_history" \
    "$home/.bash_history"
}

mkdir -p "$FAKE_HOME/.config/start-tui" "$FAKE_HOME/Library/Application Support/start-tui" \
  "$FAKE_HOME/Library/Caches/start-tui" "$FAKE_HOME/.local/state/start-tui" "$FAKE_HOME/.cache/start-tui"
for folder in ".config/start-tui" "Library/Application Support/start-tui" "Library/Caches/start-tui" \
  ".local/state/start-tui" ".cache/start-tui"; do
  echo "home-guard marker" >"$FAKE_HOME/$folder/marker.txt"
done
echo "home-guard marker" >"$FAKE_HOME/.zsh_history"
echo "home-guard marker" >"$FAKE_HOME/.bash_history"

snapshot() {
  (cd "$FAKE_HOME" && find . -print | LC_ALL=C sort | while IFS= read -r entry; do
    if [ -f "$entry" ]; then
      printf '%s %s\n' "$entry" "$(shasum -a 256 <"$entry")"
    else
      printf '%s\n' "$entry"
    fi
  done)
}
BEFORE=$(snapshot)

SANDBOXED="no"
if [ "$(uname -s)" = "Darwin" ] && command -v sandbox-exec >/dev/null 2>&1; then
  {
    echo "(version 1)"
    echo "(allow default)"
    # ps is setuid, which a sandbox refuses to start; the tests that look for leftover processes use it.
    echo '(allow process-exec* (with no-sandbox) (literal "/bin/ps"))'
    for home in "$FAKE_HOME" "$REAL_HOME" "$PASSWD_HOME"; do
      [ -n "$home" ] || continue
      guarded_paths "$home" | while IFS= read -r path; do
        escaped=${path//\\/\\\\}
        escaped=${escaped//\"/\\\"}
        echo "(deny file* (subpath \"$escaped\") (with send-signal SIGKILL))"
      done
    done
  } >"$PROFILE"
  SANDBOXED="yes"
fi

# The toolchain keeps living in the real home; only start-tui's view of HOME is the made-up one.
export CARGO_HOME="${CARGO_HOME:-$REAL_HOME/.cargo}"
export RUSTUP_HOME="${RUSTUP_HOME:-$REAL_HOME/.rustup}"
export HOME="$FAKE_HOME"
unset XDG_CONFIG_HOME XDG_STATE_HOME XDG_CACHE_HOME XDG_DATA_HOME HISTFILE

echo "home guard: HOME=$FAKE_HOME, sandbox kills any open of the menu, crash report, debug log or history: $SANDBOXED"
if [ "$SANDBOXED" = "yes" ]; then
  sandbox-exec -f "$PROFILE" "$@"
else
  "$@"
fi
STATUS=$?

AFTER=$(snapshot)
if [ "$BEFORE" != "$AFTER" ]; then
  echo "home guard: FAIL: the command changed the made-up home:" >&2
  diff <(echo "$BEFORE") <(echo "$AFTER") >&2
  exit 1
fi
if [ "$STATUS" -eq 137 ] && [ "$SANDBOXED" = "yes" ]; then
  echo "home guard: the command was killed (exit 137): a process opened a guarded path" >&2
fi
echo "home guard: the made-up home is unchanged; the command exited $STATUS"
exit "$STATUS"
