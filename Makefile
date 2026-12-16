.DEFAULT_GOAL := help
.PHONY: help dev demo build build-release run install uninstall test bench ci check fmt lint gif release patch minor major clean

# Prefix for uninstalling binaries installed by older versions of this Makefile.
PREFIX ?= $(HOME)/.local
BINDIR := $(PREFIX)/bin
# The fonts `make gif` draws with: any monospace TTF files.
GIF_FONT ?= DejaVuSansMono.ttf
GIF_FONT_BOLD ?= DejaVuSansMono-Bold.ttf
GIF_TMP := $(or $(CARGO_TARGET_DIR),target)/disk-gif
LEVEL ?= minor

help: ## List the targets
	@awk 'BEGIN {FS = ":.*## "} /^[a-z-]+:.*## / {printf "  \033[1m%-16s\033[0m %s\n", $$1, $$2}' $(MAKEFILE_LIST)

dev: ## Pick a disk and scan it (debug build)
	cargo run

demo: ## Replay the scripted scan (debug build)
	cargo run -- --demo

build: ## Build a debug binary
	cargo build

build-release: ## Build the release binary
	cargo build --release

run: ## Pick a disk and scan it with the release binary
	cargo run --release

install: ## Install and register the binary in Cargo's install root
	CARGO_INCREMENTAL=0 cargo install --path . --locked --force

uninstall: ## Remove a legacy install from PREFIX/bin
	rm -f "$(BINDIR)/disk"

test: ## Run the tests (needs cargo-nextest)
	cargo nextest run --no-tests=pass

bench: ## Benchmark redraws, deep totals and simulated high-latency metadata
	cargo test --release --locked bench_ -- --ignored --nocapture --test-threads=1

ci: lint test ## Mirror the CI workflow: fmt check, clippy, tests

check: ## cargo check and clippy
	cargo check
	cargo clippy --all-targets -- -D warnings

fmt: ## Format the code
	cargo fmt

lint: ## Check formatting and run clippy
	cargo fmt -- --check
	cargo clippy --all-targets -- -D warnings

gif: ## Record public/disk.gif from made-up disks and --demo (needs Pillow and ffmpeg)
	rm -rf "$(GIF_TMP)" && mkdir -p "$(GIF_TMP)"
	cargo run --release -- --record "$(GIF_TMP)/frames.jsonl"
	GIF_FONT="$(GIF_FONT)" GIF_FONT_BOLD="$(GIF_FONT_BOLD)" python3 scripts/gif.py "$(GIF_TMP)/frames.jsonl" "$(GIF_TMP)/png"
	ffmpeg -loglevel error -y -framerate 12 -i "$(GIF_TMP)/png/f%04d.png" -vf "palettegen=max_colors=128:stats_mode=diff" "$(GIF_TMP)/palette.png"
	ffmpeg -loglevel error -y -framerate 12 -i "$(GIF_TMP)/png/f%04d.png" -i "$(GIF_TMP)/palette.png" -lavfi "paletteuse=dither=none:diff_mode=rectangle" -loop 0 public/disk.gif

release: ## Bump, regenerate CHANGELOG.md, publish to crates.io, tag and push (LEVEL=patch|minor|major; needs cargo-release + git-cliff)
	cargo release $(LEVEL) --execute --no-confirm

patch: ## Release the next patch version: 0.2.0 -> 0.2.1
	@$(MAKE) release LEVEL=patch

minor: ## Release the next minor version: 0.2.0 -> 0.3.0
	@$(MAKE) release LEVEL=minor

major: ## Release the next major version: 0.2.0 -> 1.0.0
	@$(MAKE) release LEVEL=major

clean: ## Remove the build output
	cargo clean
