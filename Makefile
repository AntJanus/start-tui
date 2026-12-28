BINARY  := start-tui
PREFIX  ?= /usr/local

.PHONY: build test lint fmt install uninstall clean dist

build:
	cargo build --release

test:
	cargo test

lint:
	cargo clippy -- -D warnings

# Checks only: reports unformatted code and exits non-zero.
fmt:
	cargo fmt --check

# Installs the binary cargo reports having built, wherever its target folder is (CARGO_TARGET_DIR
# or build.target-dir move it away from ./target). The report is kept in a shell variable, and
# the shell stops if cargo fails, so a failed build installs nothing and creates nothing in
# $(PREFIX).
install:
	@set -e; \
	report=$$(cargo build --release --message-format=json-render-diagnostics); \
	built=$$(printf '%s\n' "$$report" | sed -n 's/.*"executable":"\([^"]*\)".*/\1/p' | grep "/$(BINARY)$$" | tail -n 1); \
	if [ -z "$$built" ]; then echo "make install: cargo reported no $(BINARY) executable" >&2; exit 1; fi; \
	echo "installing $$built to $(PREFIX)/bin/$(BINARY)"; \
	install -d "$(PREFIX)/bin"; \
	install -m 755 "$$built" "$(PREFIX)/bin/$(BINARY)"

# Same archive and checksum the release workflow builds, for the host platform, in ./dist.
dist:
	scripts/package-release.sh

uninstall:
	rm -f $(PREFIX)/bin/$(BINARY)

clean:
	cargo clean
