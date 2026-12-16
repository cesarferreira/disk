# Changelog

All notable changes to this project will be documented in this file.

## [Unreleased]

### 🚀 Features

- Browse and delete verified files and folders from the last completed scan while disk refreshes it in the background.
- Refresh changed folders automatically on supported local disks while disk is open.

### ⚡ Performance

- Reuse unchanged folder rankings, batch size totals and share slow file metadata reads across workers.

## [0.2.1] - 2026-12-11

### 🚀 Features

- Make install use the release recipe

### 🐛 Bug Fixes

- Let Cargo locate and install the disk binary
## [0.2.0] - 2026-12-10

### 🚀 Features

- Add confirmed deletion for files and folders
- [**breaking**] Rewrite disk in Rust

### 🐛 Bug Fixes

- Keep the current scan after deletion

### 📦 Build

- Publish to crates.io as disk-tui
## [0.1.0] - 2026-12-09

### 🚀 Features

- Animated terminal disk usage dashboard
- Open on a disk picker when no path is given
- Add a curl installer and a README GIF recorded from made-up data

### 🐛 Bug Fixes

- Keep the scan line apart from the stats in short terminals

### ⚡ Performance

- Walk the disk on a worker thread
- Walk the disk with a pool of 32 worker threads

### 📦 Build

- Move from npm to bun
