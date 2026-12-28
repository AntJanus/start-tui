# Sourced by the shell tests. `enter_scratch_home <folder>` makes <folder> the HOME of everything
# the test runs from then on, so the program, `make` and `cargo` can never reach the saved menu,
# the crash report, the debug log or the shell history of the person running the tests.
# The toolchain keeps finding its own folders: CARGO_HOME and RUSTUP_HOME are pinned first.
# `tests/home_guard.sh` proves, for a whole test run, that nothing opened those files anyway.

enter_scratch_home() {
  local folder="$1" real_home="$HOME"
  export CARGO_HOME="${CARGO_HOME:-$real_home/.cargo}"
  export RUSTUP_HOME="${RUSTUP_HOME:-$real_home/.rustup}"
  mkdir -p "$folder" || return 1
  export HOME="$folder"
  unset XDG_CONFIG_HOME XDG_STATE_HOME XDG_CACHE_HOME XDG_DATA_HOME HISTFILE START_TUI_DEBUG
  if [ "$HOME" = "$real_home" ]; then
    echo "scratch home: refusing to use the real home $real_home" >&2
    return 1
  fi
}
