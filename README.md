<div align="center">
  <h1>disk</h1>
  <p>
    See what is filling your disk, while it scans
  </p>

  <p>
    <a href="https://github.com/cesarferreira/disk/actions/workflows/test.yml"><img alt="Tests" src="https://github.com/cesarferreira/disk/actions/workflows/test.yml/badge.svg"></a>
    <img alt="Node.js 24+" src="https://img.shields.io/badge/node-%3E%3D24-339933?logo=node.js&logoColor=white">
    <img alt="TypeScript" src="https://img.shields.io/badge/TypeScript-3178C6?logo=typescript&logoColor=white">
    <img alt="Built with tui" src="https://img.shields.io/badge/built%20with-tui-black">
    <img alt="Platforms: macOS and Linux" src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux-lightgrey">
    <img alt="License" src="https://img.shields.io/badge/license-MIT-green">
  </p>

  <img src="public/screenshot.png" width="900" alt="disk showing a 372 GB home folder: Library, Developer and Movies on top, Docker.raw as the largest file, 59 GB reclaimable">
</div>

`disk` walks a folder (your home folder by default) and fills in the dashboard as it goes: folders by size, the largest files, what kind of data it is, and how much could be deleted safely because it rebuilds on its own. Open any folder to see the same view for it.

## Install

You need Node.js 24 or later, clang and a linker:

```bash
git clone https://github.com/cesarferreira/disk.git
cd disk
make install
```

`make install` builds a native binary with [scriptc](https://www.npmjs.com/package/scriptc) and copies it to `~/.local/bin/disk`. To install it elsewhere, set `PREFIX`:

```bash
sudo make install PREFIX=/usr/local
```

## Quick start

```bash
disk                 # scan your home folder
disk ~/Developer     # scan another folder
disk --demo          # replay a scripted scan of a made-up home folder
```

## Options

| Flag | What it does |
|---|---|
| `[path]` | Folder to scan. Defaults to your home folder |
| `--demo` | Replay a scripted scan instead of reading the disk |
| `-h`, `--help` | Show help |

## Keys

| Key | Action |
|---|---|
| `↑` / `↓` (`k` / `j`) | Select a folder |
| `enter` (`→`, `l`) | Open the selected folder |
| `esc` (`←`, `h`, `backspace`) | Go back up |
| `r` | Restart the scan |
| `q` | Quit |

## How it counts

- **Size** is the space a file takes on disk (`blocks × 512`), like `du`, so sparse files such as `Docker.raw` count for what they hold. Sizes use base 1000, like Finder.
- It stays on the scanned folder's filesystem, skips symbolic links, and counts hard-linked files once.
- Folders it can't read count as empty.
- The walk runs on a worker thread, so a slow disk never freezes the screen.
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

> [!NOTE]
> `disk` only reads. It never deletes anything.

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
make dev        # run from source with Node
make demo       # replay the demo with Node
make test       # run the tests
make build      # build the native binary into build/disk
make gif        # record public/disk.gif from --demo (needs Pillow and ffmpeg)
```

## Requirements

- macOS or Linux
- Node.js 24+ to build or run from source
- clang and a linker for the native binary

## Troubleshooting

**Some folders show as empty on macOS.** Folders such as `~/Library/Mail` are protected by privacy settings. Give your terminal Full Disk Access in System Settings → Privacy & Security, then press `r`.

**The first scan is slow.** A cold filesystem cache makes every `lstat` hit the disk. The screen stays responsive, and scans after that are much faster.

## License

MIT. See `LICENSE`.
