# janus-ssh — the developer commands, in one place.
#
# Every target is a thin wrapper over the command it wraps. Nothing is
# hidden: `make -n <target>` prints the exact command, and the package.json
# scripts and the cargo invocations stay the source of truth. What the
# Makefile adds is the knowledge that is easy to get wrong:
#
#   - the Rust tests run with `--no-default-features`, because the `gui`
#     feature pulls in the whole Tauri tree (and `tauri::generate_context!`
#     needs `dist/` to exist);
#   - anything that builds the Tauri shell needs the frontend to be built
#     first, because the shell embeds `dist/`;
#   - the CI jobs, exactly as CI runs them.
#
# `make help` lists everything.

SHELL := /bin/sh
.DEFAULT_GOAL := help

PNPM  ?= pnpm
CARGO ?= cargo

TAURI_DIR  := src-tauri
DIST       := dist
COVERAGE   := coverage

# The Tauri shell embeds `dist/` — the binary cannot be built without it.
# The dependency is on the *file*, not on the target: the frontend is
# rebuilt only when a source is newer than the last build, so `make cli`
# does not pay for a frontend build every time.
FRONTEND_SOURCES := $(shell find src -type f \( -name '*.ts' -o -name '*.tsx' -o -name '*.css' \) 2>/dev/null) \
	index.html vite.config.ts tsconfig.json package.json \
	postcss.config.cjs tailwind.config.cjs

# Every cargo command runs inside the crate's directory. `--manifest-path`
# would need to follow the subcommand — it is not a global cargo option —
# and `cd` reads better in the output anyway.
CARGO_IN := cd $(TAURI_DIR) && $(CARGO)

$(DIST)/index.html: $(FRONTEND_SOURCES)
	$(PNPM) build

.PHONY: help doctor install dev dev-web run build build-web build-rust dmg \
        test test-rust test-web test-watch coverage \
        install-app \
        lint lint-web lint-rust check fmt fmt-check \
        ci ci-rust ci-web ci-app \
        version bump release tag changelog migrate-swift \
        cli clean clean-dist clean-targets clean-coverage clean-deps

##@ Setup

install: ## Install the frontend dependencies (frozen lockfile, like CI)
	$(PNPM) install --frozen-lockfile

doctor: ## Check that the toolchain is there
	@echo "node    $$(node --version 2>/dev/null || echo 'MISSING — needs Node 22+')"
	@echo "pnpm    $$(pnpm --version 2>/dev/null || echo 'MISSING — needs pnpm 10+')"
	@echo "rustc   $$(rustc --version 2>/dev/null || echo 'MISSING — needs Rust 1.85+')"
	@echo "cargo   $$(cargo --version 2>/dev/null || echo 'MISSING')"
	@echo "make    $$(make --version 2>/dev/null | head -1)"
	@if uname -s | grep -q Darwin; then \
		if xcode-select -p >/dev/null 2>&1; then \
			echo "xcode   $$(xcode-select -p)"; \
		else \
			echo "xcode   MISSING — run 'xcode-select --install'"; \
		fi; \
	fi

##@ Development

dev: ## Run the app with hot reload (Vite + Rust)
	$(PNPM) tauri:dev

dev-web: ## Run only the frontend (Vite on :1420)
	$(PNPM) dev

run: $(DIST)/index.html ## Run the app from a debug build (no hot reload)
	$(CARGO_IN) run --bin janus-ssh --

##@ Build

build: build-web ## Build the release app bundle (.app)
	$(PNPM) tauri:build

build-web: ## Build the frontend (tsc --noEmit && vite build)
	$(PNPM) build

build-rust: $(DIST)/index.html ## Build the Rust binary in release mode
	$(CARGO_IN) build --release

dmg: ## Build the distributable disk image (APFS — the .dmg people download)
	@bash scripts/make-dmg.sh

install-app: build ## Install the built app into /Applications (macOS)
	@if [ "$$(uname -s)" != "Darwin" ]; then \
		echo "this target is macOS only"; exit 1; \
	fi
	@echo "==> Installing into /Applications..."
	rm -rf "/Applications/Janus SSH.app"
	ditto "$(TAURI_DIR)/target/release/bundle/macos/Janus SSH.app" "/Applications/Janus SSH.app"
	@echo "✓ /Applications/Janus SSH.app"
	@echo ""
	@echo "The CLI is optional — /usr/local/bin is root-owned, so this needs sudo:"
	@echo "  sudo ln -sf \"/Applications/Janus SSH.app/Contents/MacOS/janus-ssh\" /usr/local/bin/janus-ssh"

##@ Test

test: test-rust test-web ## Run every test (Rust + frontend)

test-rust: ## Run the Rust tests (headless — no Tauri, no webkit needed)
	$(CARGO_IN) test --locked --no-default-features

# NOTE: the frontend suite exits 1 even when every test passes — an unhandled
# AbortSignal from react-router in `src/router.test.tsx` (see
# `docs/known-issues.md`). This target is a thin wrapper, so it inherits that
# exit code; read the test summary, not the exit code.
test-web: ## Run the frontend tests (vitest)
	$(PNPM) test:run

test-watch: ## Run the frontend tests in watch mode
	$(PNPM) test

coverage: ## Run the frontend tests with coverage
	$(PNPM) coverage

##@ Lint and format

lint: lint-web lint-rust ## Typecheck the frontend and lint the Rust

lint-web: ## Typecheck the frontend (`pnpm lint` is tsc --noEmit)
	$(PNPM) lint

lint-rust: ## Lint the Rust (clippy — skipped with a message if it is not installed)
	@if $(CARGO) clippy --version >/dev/null 2>&1; then \
		$(CARGO_IN) clippy --all-targets --no-default-features -- -D warnings; \
	else \
		echo "clippy is not installed — run 'rustup component add clippy' to lint the Rust"; \
	fi

check: ## Typecheck the Rust without building it (fast)
	$(CARGO_IN) check --all-targets --no-default-features

fmt: ## Format the Rust and the frontend
	$(CARGO_IN) fmt --all
	$(PNPM) format

fmt-check: ## Check the formatting without writing anything
	$(CARGO_IN) fmt --all -- --check
	$(PNPM) exec prettier --check "src/**/*.{ts,tsx,css}"

##@ CI

ci: ci-rust ci-web ci-app ## Run what CI runs (the bundle job is macOS only)

ci-rust: ## CI job 1 — the Rust tests
	$(CARGO_IN) test --locked --no-default-features

ci-web: ## CI job 2 — the frontend typecheck and build
	$(PNPM) exec tsc --noEmit
	$(PNPM) build

ci-app: ## CI job 3 — the Tauri bundle (macOS only)
	@if [ "$$(uname -s)" != "Darwin" ]; then \
		echo "the bundle job only runs on macOS — skipping"; \
	else \
		$(PNPM) tauri build --bundles app; \
		$(MAKE) dmg; \
	fi

##@ The CLI

cli: $(DIST)/index.html ## Run the CLI — make cli ARGS="profile list"
	$(CARGO_IN) run --bin janus-ssh -- $(ARGS)

##@ Release

version: ## Print the version and check that every source agrees
	@bash scripts/release.sh show

bump: ## Bump the version — make bump [VERSION=0.4.1] (patch bump when omitted)
	@bash scripts/release.sh bump $(VERSION)

release: ## Bump the version and build the bundles — make release [VERSION=0.4.1]
	@bash scripts/release.sh bump $(VERSION)
	$(PNPM) tauri:build
	@bash scripts/make-dmg.sh
	@echo ""
	@echo "Artifacts:"
	@find $(TAURI_DIR)/target/release/bundle -maxdepth 2 \( -name '*.app' -o -name '*.dmg' \) 2>/dev/null

tag: ## Tag the current commit as v<version> (does not push)
	@bash scripts/release.sh tag

changelog: ## Regenerate CHANGELOG.md from the commit history (git-cliff)
	@bash scripts/release.sh changelog

migrate-swift: ## Copy the Swift app's profiles over — make migrate-swift [MIGRATE_ARGS=--apply]
	node scripts/migrate-from-swift.mjs $(MIGRATE_ARGS)

##@ Clean

clean: clean-dist clean-targets clean-coverage ## Remove the build artifacts

clean-dist: ## Remove the frontend build output
	rm -rf $(DIST)

clean-targets: ## Remove the Rust build output (slow to rebuild)
	rm -rf $(TAURI_DIR)/target

clean-coverage: ## Remove the coverage report
	rm -rf $(COVERAGE)

clean-deps: ## Remove node_modules (pnpm install brings them back)
	rm -rf node_modules

##@ Help

help: ## Show this help
	@printf "janus-ssh — the developer commands\n\n"
	@awk '/^##@ /{printf "\n\033[1m%s\033[0m\n", substr($$0, 5); next} \
		/^[a-zA-Z0-9_.-]+:.*## /{name=$$0; sub(/:.*/, "", name); \
		desc=$$0; i=index($$0, "## "); desc=substr($$0, i+3); \
		printf "  \033[36m%-14s\033[0m %s\n", name, desc}' $(MAKEFILE_LIST)
	@printf "\nExamples:\n"
	@printf "  make dev                          run the app with hot reload\n"
	@printf "  make test                         the Rust tests and the frontend tests\n"
	@printf "  make cli ARGS=\"profile list\"     drive the CLI of the running engine\n"
	@printf "  make ci                           exactly what CI runs\n"
	@printf "  make release VERSION=0.4.1        bump the version and build the bundles\n"
