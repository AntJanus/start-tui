#!/usr/bin/env bash
# Checks for the Homebrew formula template and the script that fills it in. Offline: it uses
# small stand-in archives, never installs anything and never runs brew.
set -u
cd "$(dirname "$0")/.."

SCRIPT="scripts/render-formula.sh"
TEMPLATE="packaging/homebrew/start-tui.rb.in"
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
  echo "$output" | grep -qi -- "$fragment"
}

if command -v sha256sum >/dev/null 2>&1; then
  sha256() { sha256sum "$@"; }
else
  sha256() { shasum -a 256 "$@"; }
fi

echo "=== start-tui Homebrew formula tests ==="

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
TARGETS="aarch64-apple-darwin x86_64-apple-darwin x86_64-unknown-linux-gnu"
OUT=$(mktemp -d)
trap 'rm -rf "$OUT"' EXIT
# shellcheck source=tests/scratch_home.sh
. tests/scratch_home.sh
enter_scratch_home "$OUT/home"

for target in $TARGETS; do
  archive="start-tui-v${VERSION}-${target}.tar.gz"
  echo "stand-in for $target" > "$OUT/$archive"
  (cd "$OUT" && sha256 "$archive") >> "$OUT/SHA256SUMS"
done

echo "Template"
check "template has no real checksum in it" bash -c "test -f '$TEMPLATE' && ! grep -Eq '[0-9a-f]{64}' '$TEMPLATE'"
check "template marks the version, URL and checksums as placeholders" \
  bash -c "grep -q '@VERSION@' '$TEMPLATE' && grep -q '@BASE_URL@' '$TEMPLATE' && test \$(grep -c '@SHA256_' '$TEMPLATE') -eq 3"

# Without a URL on ARM Linux, Homebrew reports a broken formula instead of the x86_64 requirement.
check "Linux URL applies to every CPU, with x86_64 as a stated requirement" bash -c \
  "grep -q '^  url .*linux' '$TEMPLATE' && grep -q '^    depends_on arch: :x86_64' '$TEMPLATE'"

check "formula test checks the installed binary prints the formula's version" bash -c \
  "grep -q 'assert_match version.to_s, shell_output(\"#{bin}/start-tui --version\")' '$TEMPLATE'"

echo "Rendering"
FORMULA="$OUT/start-tui.rb"
check "script renders a formula from SHA256SUMS" "$SCRIPT" --checksums "$OUT/SHA256SUMS" --out "$FORMULA"
check "no placeholder is left" bash -c "test -s '$FORMULA' && ! grep -Eq '@[A-Z0-9_]+@' '$FORMULA'"
check "template-only notes are left out" bash -c "test -s '$FORMULA' && ! grep -qi 'template' '$FORMULA'"
for target in $TARGETS; do
  archive="start-tui-v${VERSION}-${target}.tar.gz"
  expected=$(cd "$OUT" && sha256 "$archive" | cut -d' ' -f1)
  check "$target URL is followed by that archive's checksum" bash -c \
    "grep -A1 -F 'url \"https://github.com/AntJanus/start-tui/releases/download/v${VERSION}/${archive}\"' '$FORMULA' | grep -qF 'sha256 \"${expected}\"'"
  check "the release workflow builds $target" grep -q "target: ${target}\$" "$WORKFLOW"
done
check "every workflow target is in the formula" \
  test "$(grep -c '^ *target: [a-z0-9_]*-' "$WORKFLOW")" -eq 3
if command -v ruby >/dev/null 2>&1; then
  check "rendered formula is valid Ruby" ruby -c "$FORMULA"
fi
check "--base-url replaces the release URL" bash -c \
  "'$SCRIPT' --checksums '$OUT/SHA256SUMS' --base-url 'file:///archives' --out '$OUT/local.rb' && grep -q 'url \"file:///archives/start-tui-v' '$OUT/local.rb' && ! grep -q 'releases/download' '$OUT/local.rb'"

echo "Refusals"
check "unknown option is rejected" fails_with "unknown option" "$SCRIPT" --bogus
check "--checksums is required" fails_with "--checksums is required" "$SCRIPT" --out "$OUT/refused.rb"
check "missing checksum file is rejected" \
  fails_with "no such checksum file" "$SCRIPT" --checksums "$OUT/absent" --out "$OUT/refused.rb"
grep -v linux "$OUT/SHA256SUMS" > "$OUT/incomplete"
check "a missing platform is rejected by name" \
  fails_with "x86_64-unknown-linux-gnu" "$SCRIPT" --checksums "$OUT/incomplete" --out "$OUT/refused.rb"
sed 's/^[0-9a-f]*/abc123/' "$OUT/SHA256SUMS" > "$OUT/malformed"
check "a malformed checksum is rejected" \
  fails_with "SHA-256" "$SCRIPT" --checksums "$OUT/malformed" --out "$OUT/refused.rb"
sed "s/v${VERSION}-/v${VERSION}9-/" "$OUT/SHA256SUMS" > "$OUT/other-version"
check "checksums of another version are rejected" \
  fails_with "v${VERSION}-" "$SCRIPT" --checksums "$OUT/other-version" --out "$OUT/refused.rb"
check "nothing is written on refusal" test ! -e "$OUT/refused.rb"

echo
echo "=== Results ==="
echo "  PASSED: $PASS"
echo "  FAILED: $FAIL"
echo

if [ "$FAIL" -eq 0 ]; then
  echo "All formula tests passed!"
  exit 0
else
  echo "Some formula tests failed."
  exit 1
fi
