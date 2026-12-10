# Changelog

All notable changes to this project will be documented in this file.

## [unreleased]

### 🚀 Features

- Add confirmed deletion for files and folders

### 🐛 Bug Fixes

- Keep the current scan after deletion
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
