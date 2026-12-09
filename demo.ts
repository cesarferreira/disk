// The demo: a made-up home folder on a 995 GB disk, scanned at a steady pace so the dashboard can be
// watched filling in. Each folder's size and file count is fixed; what isn't placed by name is
// spread over a few made-up subfolders, as bulk entries that stand for many files at once.

import { createScan, type Entry, join } from "./scan.ts"
import type { Source } from "./source.ts"

const GB = 1e9
const DAY = 86_400_000
const ROOT = "~"
const TOTAL = 995 * GB
const FREE = 485 * GB
// Seconds the demo scan takes, after it starts DELAY seconds in.
const DURATION = 9
const DELAY = 0.3

/** A file placed by name, `at` a path inside its top folder. */
interface Big {
  at: string
  name: string
  gb: number
  days: number
}

/** Many files together, `at` a path inside its top folder. */
interface Bulk {
  at: string
  gb: number
  files: number
  ext: string
}

interface Top {
  name: string
  gb: number
  files: number
  // The extension the rest of its files have.
  ext: string
  // Where the rest of it goes.
  spread: string[]
  big?: Big[]
  bulk?: Bulk[]
}

const REPOS = [
  "api", "web", "mobile", "dashboard", "infra", "docs-site", "design-system", "cli", "sdk-js", "playground",
  "extension", "worker", "admin", "landing",
]
// node_modules in each repo, in GB: 18.6 together.
const MODULES = [3.1, 2.6, 2.2, 1.9, 1.6, 1.4, 1.2, 1.1, 0.9, 0.8, 0.6, 0.5, 0.4, 0.3]

const TOPS: readonly Top[] = [
  {
    name: "Library",
    gb: 129,
    files: 412_380,
    ext: "plist",
    big: [{ at: "Containers/com.docker.docker/Data/vms/0/data", name: "Docker.raw", gb: 64, days: 0 }],
    bulk: [
      { at: "Caches/com.apple.Safari", gb: 4.1, files: 21_000, ext: "db" },
      { at: "Caches/Google/Chrome", gb: 9.8, files: 44_000, ext: "data" },
      { at: "Caches/com.spotify.client", gb: 5.2, files: 18_000, ext: "file" },
      { at: "Caches/Homebrew", gb: 2.6, files: 15_000, ext: "tar" },
      { at: "Developer/Xcode/DerivedData/App-abc", gb: 5.6, files: 38_000, ext: "o" },
      { at: "Developer/Xcode/DerivedData/Widgets-def", gb: 3.3, files: 23_000, ext: "o" },
    ],
    spread: [
      "Application Support/Google/Chrome",
      "Application Support/Slack",
      "Application Support/Code/User",
      "Group Containers/group.com.apple.notes",
      "Mail/V10",
      "Messages/Attachments",
      "Developer/CoreSimulator/Devices",
      "Developer/Xcode/iOS DeviceSupport",
      "Containers/com.apple.mail/Data",
      "Mobile Documents/com~apple~CloudDocs",
    ],
  },
  {
    name: "Developer",
    gb: 83.9,
    files: 1_284_912,
    ext: "ts",
    big: [
      { at: "models", name: "llama-3.1-8b-instruct-q4.gguf", gb: 4.9, days: 12 },
      { at: "ml/data", name: "dataset-train.parquet", gb: 2.4, days: 1 },
    ],
    bulk: REPOS.map((repo, index) => ({
      at: `${repo}/node_modules`,
      gb: MODULES[index] ?? 0,
      files: Math.round((MODULES[index] ?? 0) * 34_000),
      ext: "js",
    })),
    spread: [
      ...REPOS.map((repo) => `${repo}/.git/objects/pack`),
      ...REPOS.slice(0, 6).map((repo) => `${repo}/src`),
      "android/sdk/platforms",
      "go/pkg/mod",
      "ml/checkpoints",
    ],
  },
  {
    name: "Movies",
    gb: 61.7,
    files: 214,
    ext: "mov",
    big: [
      { at: "", name: "Screen Recording 2026-12-02 at 18.42.17.mov", gb: 7.8, days: 7 },
      { at: "", name: "Screen Recording 2026-12-06 at 11.07.54.mov", gb: 4.6, days: 3 },
    ],
    spread: ["Final Cut Projects/Trip.fcpbundle", "iMovie Library.imovielibrary", "Screen Studio", "Captures"],
  },
  {
    name: "Pictures",
    gb: 48.9,
    files: 31_477,
    ext: "heic",
    big: [{ at: "Photos Library.photoslibrary/database", name: "Photos.sqlite", gb: 1.9, days: 0 }],
    spread: [
      "Photos Library.photoslibrary/originals/0",
      "Photos Library.photoslibrary/originals/4",
      "Photos Library.photoslibrary/originals/A",
      "Photos Library.photoslibrary/resources/derivatives",
      "Lightroom",
    ],
  },
  {
    name: "Downloads",
    gb: 23.8,
    files: 386,
    ext: "zip",
    big: [
      { at: "", name: "Xcode_16.2.xip", gb: 3.1, days: 19 },
      { at: "", name: "Docker.dmg", gb: 0.594, days: 34 },
    ],
    spread: ["", "installers", "papers"],
  },
  { name: "Documents", gb: 9.3, files: 4_812, ext: "pdf", spread: ["Work", "Taxes", "Notes", "Scans"] },
  { name: ".npm", gb: 6.8, files: 98_640, ext: "tgz", spread: ["_cacache/content-v2/sha512", "_cacache/index-v5"] },
  { name: "Music", gb: 4.2, files: 1_903, ext: "m4a", spread: ["Music/Media.localized", "Logic"] },
  { name: ".cache", gb: 3.1, files: 12_544, ext: "bin", spread: ["huggingface/hub", "pip", "uv"] },
  { name: "Desktop", gb: 1.4, files: 97, ext: "png", spread: ["", "Screenshots"] },
]

/** Every folder of the made-up tree and what it holds, by path. */
function buildTree(now: number) {
  const folders = new Map<string, Entry[]>([[ROOT, []]])
  const folderAt = (path: string) => {
    let entries = folders.get(path)
    if (entries) {
      return entries
    }
    entries = []
    folders.set(path, entries)
    const slash = path.lastIndexOf("/")
    const parent = path.slice(0, slash)
    folderAt(parent).push({ name: path.slice(slash + 1), dir: true, bytes: 0, mtime: now })
    return entries
  }
  const pathOf = (top: string, at: string) => (at ? join(join(ROOT, top), at) : join(ROOT, top))

  for (const top of TOPS) {
    folderAt(pathOf(top.name, ""))
    let bytes = top.gb * GB
    let files = top.files
    for (const big of top.big ?? []) {
      const size = Math.round(big.gb * GB)
      folderAt(pathOf(top.name, big.at)).push({ name: big.name, dir: false, bytes: size, mtime: now - big.days * DAY - 3_600_000 })
      bytes -= size
      files -= 1
    }
    for (const bulk of top.bulk ?? []) {
      const size = Math.round(bulk.gb * GB)
      folderAt(pathOf(top.name, bulk.at)).push({
        name: `files.${bulk.ext}`,
        dir: false,
        bytes: size,
        mtime: now - 5 * DAY,
        count: bulk.files,
      })
      bytes -= size
      files -= bulk.files
    }
    // The rest, heavier on the first places.
    const weights = top.spread.map((_, index) => 1 / (index + 1.4))
    const sum = weights.reduce((left, right) => left + right, 0)
    let placedBytes = 0
    let placedFiles = 0
    top.spread.forEach((at, index) => {
      const last = index === top.spread.length - 1
      const share = (weights[index] ?? 0) / sum
      const size = last ? bytes - placedBytes : Math.round(bytes * share)
      const count = last ? files - placedFiles : Math.round(files * share)
      placedBytes += size
      placedFiles += count
      if (count > 0) {
        folderAt(pathOf(top.name, at)).push({
          name: `files.${top.ext}`,
          dir: false,
          bytes: size,
          mtime: now - (9 + index) * DAY,
          count,
        })
      }
    })
  }
  return folders
}

function createDemo(): Source {
  const now = Date.now()
  const tree = buildTree(now)
  const lister = { list: (path: string) => tree.get(path) ?? null }
  const rate = tree.size / DURATION
  const source: Source = {
    live: false,
    label: ROOT,
    scan: createScan(lister, ROOT, () => now),
    disk: () => ({ total: TOTAL, free: FREE }),
    now: () => now,
    tick: (time) => {
      const due = Math.floor(Math.max(0, time - DELAY) * rate)
      if (due > source.scan.lists) {
        source.scan.step({ lists: due - source.scan.lists })
      }
    },
    restart: () => {
      source.scan = createScan(lister, ROOT, () => now)
    },
    stop: () => {},
  }
  return source
}

export { buildTree, createDemo, DURATION, FREE, TOTAL }
