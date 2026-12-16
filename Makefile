ROOT := $(shell pwd)
# `VERSION` at the repo root is the single source of truth; scripts/version.sh
# validates it and check-version verifies the manifests agree.
VERSION ?= $(shell $(ROOT)/scripts/version.sh)

INSTALLED_APP := /Applications/MINA.app
APP_BUNDLE := src-tauri/target/release/bundle/macos/MINA.app

# `cargo` is installed through rustup but is not on PATH in non-login shells.
RUST_BIN ?= $(shell ls -d $(HOME)/.rustup/toolchains/stable-* 2>/dev/null | head -1)/bin
CARGO_ENV := PATH="$(RUST_BIN):$$PATH"

.PHONY: all app install dev web test version-check package dmg run uninstall clean

all: app

## Build the release .app bundle.
app: version-check
	$(CARGO_ENV) npm run tauri build -- --bundles app

## Build the release .app and install it into /Applications.
install: app
	VERSION=$(VERSION) ./scripts/install-app.sh "$(APP_BUNDLE)"

## Tauri dev server + window.
dev:
	$(CARGO_ENV) npm run tauri dev

## Frontend typecheck and production assets only.
web:
	npm run build

## Frontend typecheck + Rust unit tests.
test: version-check
	npm run build
	cd src-tauri && $(CARGO_ENV) cargo test

## Verify VERSION, package.json, Cargo.toml and tauri.conf.json agree.
version-check:
	./scripts/check-version.sh

## Release .dmg (and .app) under src-tauri/target/release/bundle.
package dmg:
	$(CARGO_ENV) npm run tauri build -- --bundles app,dmg

run:
	open "$(INSTALLED_APP)"

## Remove the installed app.
uninstall:
	@for pid in $$(pgrep -f "$(INSTALLED_APP)/Contents/MacOS/" || true); do kill "$$pid"; done
	@if [ -e "$(INSTALLED_APP)" ]; then rm -rf "$(INSTALLED_APP)"; echo "removed $(INSTALLED_APP)"; else echo "nothing installed"; fi
	@rm -rf /Applications/.mina-previous-*.app

## Remove build output and local caches (installed app is kept).
clean:
	rm -rf dist src-tauri/target src-tauri/gen src-tauri/binaries node_modules
	@find . -name .DS_Store -not -path './.git/*' -delete
	@echo "Removed build output and local caches."
