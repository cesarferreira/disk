.DEFAULT_GOAL := help
.PHONY: help deps dev demo test build run run-demo install uninstall gif release clean

BIN := build/disk
# Where `make install` puts the binary: ~/.local/bin unless PREFIX says otherwise.
PREFIX ?= $(HOME)/.local
BINDIR := $(PREFIX)/bin
# The fonts `make gif` draws with: any monospace TTF files.
GIF_FONT ?= DejaVuSansMono.ttf
GIF_FONT_BOLD ?= DejaVuSansMono-Bold.ttf
GIF_TMP := build/gif

help: ## List the targets
	@awk 'BEGIN {FS = ":.*## "} /^[a-z-]+:.*## / {printf "  \033[1m%-10s\033[0m %s\n", $$1, $$2}' $(MAKEFILE_LIST)

node_modules: package.json bun.lock
	bun install
	@touch node_modules

deps: node_modules ## Install dependencies with Bun

dev: node_modules ## Pick a disk and scan it with Bun
	bun disk.ts

demo: node_modules ## Replay the scripted scan with Bun
	bun disk.ts --demo

test: node_modules ## Run the tests
	bun test

$(BIN): node_modules *.ts
	bunx scriptc build disk.ts -o $(BIN)

build: $(BIN) ## Build the native binary into build/disk

run: $(BIN) ## Pick a disk and scan it with the native binary
	./$(BIN)

run-demo: $(BIN) ## Replay the scripted scan with the native binary
	./$(BIN) --demo

install: $(BIN) ## Install the binary to ~/.local/bin (or PREFIX=/usr/local)
	install -d $(BINDIR)
	install -m 755 $(BIN) $(BINDIR)/disk
	@echo "installed $(BINDIR)/disk"

uninstall: ## Remove the installed binary
	rm -f $(BINDIR)/disk

gif: node_modules ## Record public/disk.gif from --demo (needs Pillow and ffmpeg)
	rm -rf $(GIF_TMP) && mkdir -p $(GIF_TMP)
	bun scripts/gif-frames.ts $(GIF_TMP)/frames.jsonl
	GIF_FONT=$(GIF_FONT) GIF_FONT_BOLD=$(GIF_FONT_BOLD) python3 scripts/gif.py $(GIF_TMP)/frames.jsonl $(GIF_TMP)/png
	ffmpeg -loglevel error -y -framerate 12 -i $(GIF_TMP)/png/f%04d.png -vf "palettegen=max_colors=128:stats_mode=diff" $(GIF_TMP)/palette.png
	ffmpeg -loglevel error -y -framerate 12 -i $(GIF_TMP)/png/f%04d.png -i $(GIF_TMP)/palette.png -lavfi "paletteuse=dither=none:diff_mode=rectangle" -loop 0 public/disk.gif

release: ## Tag and publish vVERSION; CI attaches the binaries (DRY_RUN=1 to check)
	./scripts/release.sh $(VERSION)

clean: ## Remove the build output
	rm -rf build
