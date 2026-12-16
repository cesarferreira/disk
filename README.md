<div align="center">
  <h1>disk</h1>
  <p>
    See what is filling your disk, while it scans
  </p>

  <p>
    <a href="https://github.com/cesarferreira/disk/actions/workflows/rust-tests.yml"><img alt="Tests" src="https://img.shields.io/github/actions/workflow/status/cesarferreira/disk/rust-tests.yml?branch=main&amp;logo=github&amp;label=tests"></a>
    <a href="https://crates.io/crates/disk-tui"><img alt="crates.io" src="https://img.shields.io/crates/v/disk-tui"></a>
    <a href="https://ratatui.rs"><img alt="Built with Rust" src="https://img.shields.io/badge/built%20with-Rust-black"></a>
    <img alt="Platforms: macOS and Linux" src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux-lightgrey">
    <img alt="License" src="https://img.shields.io/badge/license-MIT-green">
  </p>

  <img src="public/disk.gif" width="900" alt="disk picking a disk, scanning a 372 GB home folder as Library, Developer and Movies fill in, then opening Library">
</div>

`disk` opens on your disks. Pick one, and it walks it and fills in the dashboard as it goes: folders by size, the largest files, what kind of data it is, and how much could be deleted safely because it rebuilds on its own. Open any folder to see the same view for it.

## Install

```bash
curl -fsSL https://raw.githubusercontent.com/cesarferreira/disk/main/install.sh | sh
```

This downloads the prebuilt binary for your machine (macOS on Apple silicon, Linux x64 or arm64) from the latest release into `~/.local/bin`. Set `DISK_INSTALL_DIR` to put it elsewhere, or `DISK_VERSION=v0.1.0` to pin a release.

Or install it from [crates.io](https://crates.io/crates/disk-tui) with Cargo. The crate is called `disk-tui` because `disk` was taken; the command is still `disk`:

```bash
cargo install disk-tui
```

### From source

You need a [Rust toolchain](https://rustup.rs):

```bash
git clone https://github.com/cesarferreira/disk.git
cd disk
make install
```

`make install` installs and registers the release binary with Cargo. Cargo defaults to `~/.cargo/bin`. Remove it with `cargo uninstall disk-tui`. `make uninstall` is available for binaries installed by the older Makefile into `~/.local/bin` or a custom `PREFIX`.

### Updating

When a newer release is out, the header says so: `new version 0.3.0 · run disk update`. `disk update` upgrades disk the way it was installed: with `cargo install disk-tui` if it came from crates.io, by replacing the binary if it came from the installer or a release download, and by printing the steps if it was built from a checkout with `make install` or `cargo install --path`.

The check runs in the background with `curl` and caches the answer in `~/.cache/disk`. Once it knows about a newer release, it doesn't ask GitHub again until you update; while you're up to date, it asks at most once a day. Set `DISK_NO_UPDATE_CHECK=1` to turn it off.

## Quick start

```bash
disk                 # pick a disk to scan
disk ~/Developer     # scan a folder straight away
disk --demo          # replay a scripted scan of a made-up home folder
disk update          # update to the latest release
```

## Options

| Flag | What it does |
|---|---|
| `[path]` | Folder to scan. Without one, `disk` opens on the disk picker |
| `--demo` | Replay a scripted scan instead of reading the disk |
| `update` | Update to the latest release, the same way it was installed. To scan a folder called `update`, run `disk ./update` |
| `-V`, `--version` | Show the version |
| `-h`, `--help` | Show help |

## Keys

| Key | Action |
|---|---|
| `↑` / `↓` (`k` / `j`) | Select a disk, folder, or file |
| `enter` (`→`, `l`) | Scan the selected disk, or open the selected folder |
| `tab` | Switch between folders and the largest files |
| `d` | Permanently delete the selected file or folder, including any contents. Press `y` to confirm or `n` / `esc` to cancel |
| `esc` (`←`, `h`, `backspace`) | Go back up, and from the top of a scan back to the disks |
| `r` | Force a full scan without reusing cached listings |
| `q` | Quit |

You can delete during a scan or refresh. For cached results, `disk` checks the selected item against its scanned identity before showing the prompt and again when you confirm. If the item has changed, wait for fresh results and select it again. Successful deletions update the displayed totals immediately and keep the current folder open. Deleting from a cached view restarts the background walk so older results cannot restore the item. A filesystem error during folder removal triggers a rescan because some contents may already have been removed. Deletion is available in live scans only.

## How it counts

- **Size** is the space a file takes on disk (`blocks × 512`), like `du`, so sparse files such as `Docker.raw` count for what they hold. Sizes use base 1000, like Finder.
- It stays on the scanned folder's filesystem, skips symbolic links, and counts hard-linked files once.
- Folders it can't read count as empty.
- A pool of 32 workers shares folders. If the first few file metadata reads are slow, workers also share batches within the same folder. Fast local reads stay sequential within each folder.
- **Free** is the space available on the volume the folder lives on.

## Reclaimable

Folders that rebuild on their own when deleted. Only the outermost one counts, so nested `node_modules` aren't counted twice.

| Shown as | Matches |
|---|---|
| `node_modules` | any `node_modules` folder |
| `Rust target` | `target` next to a `Cargo.toml` |
| `Library/Caches` | `~/Library/Caches` |
| `Xcode DerivedData` | `~/Library/Developer/Xcode/DerivedData` |
| `npm cache` | `~/.npm` |
| `~/.cache` | `~/.cache` |
| `Gradle caches` | `~/.gradle/caches` |
| `Cargo registry` | `~/.cargo/registry` |

## By kind

Files are sorted by extension first, then by the folder they're in:

| Kind | What lands there |
|---|---|
| code + deps | source and build files, plus everything in `node_modules`, `target`, `.git`, `.venv` |
| vm images | `.raw`, `.vmdk`, `.qcow2`, `.img`, `.iso`, `.dmg`, `.xip`, … |
| video | `.mov`, `.mp4`, `.mkv`, … |
| photos | `.heic`, `.jpg`, `.png`, camera raws, and everything in a `.photoslibrary` |
| caches | everything in the cache folders above |
| other | the rest |

## Development

```bash
make dev        # pick a disk and scan it (debug build)
make demo       # replay the demo (debug build)
make test       # run the tests (needs cargo-nextest)
make bench      # release benchmarks: redraw, aggregation, refresh and simulated 1 ms metadata reads
make ci         # what CI runs: fmt check, clippy, tests
make build-release   # build the release binary
make gif        # record public/disk.gif from made-up disks and --demo (needs Pillow and ffmpeg)
make minor      # bump, regenerate CHANGELOG.md, publish to crates.io, tag and push; CI attaches the binaries
```

Run `make` to list every target. `make patch`, `make minor` and `make major` need [cargo-release](https://github.com/crate-ci/cargo-release), [git-cliff](https://git-cliff.org) and `cargo login`, and only run from `main`.

`make gif` reads nothing from your machine: `disk --record` plays a scripted session on made-up disks and the demo home folder, and `scripts/gif.py` draws it. Point `GIF_FONT` and `GIF_FONT_BOLD` at any monospace TTF files.

The demo lives in `src/demo.rs` and the real filesystem in `src/live.rs`; both implement the `Source` trait in `src/source.rs`. `src/scan.rs` builds the folder tree and its totals, and `src/dashboard.rs` draws it with [ratatui](https://ratatui.rs).

## Requirements

- macOS or Linux
- curl and tar for the installer and for `disk update`, or a Rust toolchain to build from source

## Troubleshooting

**Some folders show as empty on macOS.** Folders such as `~/Library/Mail` are protected by privacy settings. Give your terminal Full Disk Access in System Settings → Privacy & Security, then press `r`.

**Repeat scans.** When you reopen a folder or disk, `disk` shows the last completed scan as `CACHED` while it refreshes in the background. You can browse and delete verified items immediately. Press `r` to start over without the preview. Folder names, totals, largest file paths and sizes, and identity fingerprints are stored in `~/.cache/disk/scan-v2-*` (or under `$XDG_CACHE_HOME/disk`). Remove these files to clear the previews. Older `scan-v1-*` files lack identity fingerprints, so disk ignores them.

**Live changes.** On supported local filesystems, disk checks for changes every two seconds after a scan finishes (inotify on Linux, FSEvents on macOS). It rereads changed and new folders, checks folders containing hard links again, and rebuilds totals from the other folders’ in-memory listings. If events are lost, disk walks the tree again. If watching is unavailable, including on network mounts or when watch limits are reached, use `r` for a full scan. Nothing runs after you quit: reopening always validates the whole tree behind the preview, since editing an existing file may not change its folder’s timestamp.

**The first scan is slow.** A cold filesystem cache makes every `lstat` hit the disk. The screen stays responsive, and scans after that are much faster.

**A network home folder takes minutes.** On NFS every file costs a round trip, so a folder with hundreds of thousands of small files (`~/.cache/bazel`, `~/.npm`) takes a while even with 32 at a time. Filesystems don't store folder sizes, so there is no shortcut: `du` and Finder count every file too.

## License

MIT. See `LICENSE`. [Changelog](CHANGELOG.md)
