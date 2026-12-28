#!/usr/bin/env bash
# Checks that the Makefile's standard targets run this repo's cargo gates (dry runs, so nothing
# is built, installed or removed) and that `make install` installs the build cargo reports, into
# a scratch prefix only.
set -u
cd "$(dirname "$0")/.."

# shellcheck source=tests/scratch_home.sh
. tests/scratch_home.sh
SCRATCH=$(mktemp -d)
trap 'rm -rf "$SCRATCH"' EXIT
enter_scratch_home "$SCRATCH/home"

PASS=0
FAIL=0

runs() {
  # runs <target> <command>: the target must run exactly that command and nothing else.
  local target="$1" expected="$2" actual
  actual=$(make --no-print-directory -n "$target" 2>&1)
  if [ "$actual" = "$expected" ]; then
    echo "  PASS: make $target runs $expected"
    PASS=$((PASS + 1))
  else
    echo "  FAIL: make $target should run $expected, got: $actual"
    FAIL=$((FAIL + 1))
  fi
}

echo "=== start-tui Makefile tests ==="

runs build "cargo build --release"
runs test "cargo test"
runs lint "cargo clippy -- -D warnings"
# --check: fmt reports unformatted files and never rewrites them.
runs fmt "cargo fmt --check"
runs clean "cargo clean"

# `make install` puts the binary cargo says it built in $PREFIX/bin. Always a scratch prefix: a
# real install into this machine's folders is never run here.
passes() {
  # passes <description> <command...>: the command must succeed.
  local description="$1"
  shift
  if "$@" >"$SCRATCH/last.out" 2>&1; then
    echo "  PASS: $description"
    PASS=$((PASS + 1))
  else
    echo "  FAIL: $description"
    sed 's/^/        /' "$SCRATCH/last.out"
    FAIL=$((FAIL + 1))
  fi
}

fails() {
  # fails <description> <command...>: the command must fail.
  local description="$1"
  shift
  if "$@" >"$SCRATCH/last.out" 2>&1; then
    echo "  FAIL: $description"
    sed 's/^/        /' "$SCRATCH/last.out"
    FAIL=$((FAIL + 1))
  else
    echo "  PASS: $description"
    PASS=$((PASS + 1))
  fi
}

# A stand-in `cargo`: reports a build whose output is where $FAKE_CARGO_OUTPUT says, the way
# `cargo build --message-format=json` does, and builds nothing.
mkdir -p "$SCRATCH/fake-bin"
cat >"$SCRATCH/fake-bin/cargo" <<'FAKE'
#!/bin/sh
echo "$*" >>"$FAKE_CARGO_LOG"
case "$*" in
  *--message-format=json*) ;;
  *) echo "fake cargo: --message-format=json was not asked for" >&2; exit 2 ;;
esac
mkdir -p "$(dirname "$FAKE_CARGO_OUTPUT")"
echo "fresh build" >"$FAKE_CARGO_OUTPUT"
echo '{"reason":"compiler-artifact","package_id":"path+file:///dep#dep@1.0.0","target":{"name":"dep"},"executable":null}'
echo "{\"reason\":\"compiler-artifact\",\"package_id\":\"path+file:///x#start-tui@0.1.0\",\"target\":{\"name\":\"start-tui\"},\"executable\":\"$FAKE_CARGO_OUTPUT\"}"
echo '{"reason":"build-finished","success":true}'
[ "${FAKE_CARGO_FAILS:-}" != "yes" ] || { echo "error: could not compile" >&2; exit 101; }
FAKE
chmod +x "$SCRATCH/fake-bin/cargo"
export FAKE_CARGO_LOG="$SCRATCH/cargo.log"

fake_install() {
  # fake_install <prefix> <where the fake build leaves its output> [extra make arguments...]
  local prefix="$1" output="$2"
  shift 2
  PATH="$SCRATCH/fake-bin:$PATH" FAKE_CARGO_OUTPUT="$output" make --no-print-directory install PREFIX="$prefix" "$@"
}

echo "make install, with a stand-in cargo"
# The stale build in the default place must not be the one installed.
STALE="$SCRATCH/stale-target/release/start-tui"
mkdir -p "$(dirname "$STALE")"
echo "stale build" >"$STALE"
FRESH="$SCRATCH/elsewhere/target dir/release/start-tui"
passes "install succeeds when cargo builds somewhere other than ./target" \
  fake_install "$SCRATCH/prefix-one" "$FRESH"
passes "it installs the build cargo reported, not another" \
  test "$(cat "$SCRATCH/prefix-one/bin/start-tui")" = "fresh build"
passes "the installed binary is executable" test -x "$SCRATCH/prefix-one/bin/start-tui"
passes "the installed binary has mode 755" \
  bash -c "ls -l '$SCRATCH/prefix-one/bin/start-tui' | grep -q '^-rwxr-xr-x'"
passes "it asks cargo for a release build" grep -q -- "build --release" "$FAKE_CARGO_LOG"

: >"$FAKE_CARGO_LOG"
fails "a failed build is a failed install" \
  env FAKE_CARGO_FAILS=yes bash -c "$(declare -f fake_install); SCRATCH='$SCRATCH' fake_install '$SCRATCH/prefix-two' '$FRESH'"
passes "a failed build installs nothing, not even the folder" test ! -e "$SCRATCH/prefix-two"

mkdir -p "$SCRATCH/prefix-three/bin"
echo "installed earlier" >"$SCRATCH/prefix-three/bin/start-tui"
fails "a failed build over an earlier install fails too" \
  env FAKE_CARGO_FAILS=yes bash -c "$(declare -f fake_install); SCRATCH='$SCRATCH' fake_install '$SCRATCH/prefix-three' '$FRESH'"
passes "and leaves the earlier install as it was" \
  test "$(cat "$SCRATCH/prefix-three/bin/start-tui")" = "installed earlier"

passes "uninstall removes what install put there" \
  make --no-print-directory uninstall PREFIX="$SCRATCH/prefix-one"
passes "and nothing is left in the prefix's bin" test ! -e "$SCRATCH/prefix-one/bin/start-tui"

# Real cargo, a real release build, once: the build lands in a target folder named by the
# environment (CARGO_TARGET_DIR), and again by the name cargo gives a configured `build.target-dir`
# (CARGO_BUILD_TARGET_DIR), which is the same folder and so builds nothing new.
echo "make install, with the real cargo (a release build)"
REAL_TARGET="$SCRATCH/real target"
passes "install works with CARGO_TARGET_DIR set" \
  env CARGO_TARGET_DIR="$REAL_TARGET" make --no-print-directory install PREFIX="$SCRATCH/prefix-real"
passes "the installed binary is the one built in CARGO_TARGET_DIR" \
  cmp "$REAL_TARGET/release/start-tui" "$SCRATCH/prefix-real/bin/start-tui"
passes "the installed binary runs and reports its version" \
  bash -c "[ \"\$('$SCRATCH/prefix-real/bin/start-tui' --version)\" = 'start-tui $(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)' ]"
passes "install works with a configured target-dir" \
  env -u CARGO_TARGET_DIR CARGO_BUILD_TARGET_DIR="$REAL_TARGET" make --no-print-directory install PREFIX="$SCRATCH/prefix-configured"
passes "and installs that same build" \
  cmp "$REAL_TARGET/release/start-tui" "$SCRATCH/prefix-configured/bin/start-tui"

echo
echo "  PASSED: $PASS"
echo "  FAILED: $FAIL"
[ "$FAIL" -eq 0 ]
