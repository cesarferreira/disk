// The scan: a depth-first walk that lists one folder at a time, so the dashboard can draw between
// steps and every number grows while it runs. Folders hold running totals; files are only counted,
// except the largest ones, which are kept by name.

/** One thing in a folder. `count` > 1 stands for that many files together (the demo uses it). */
interface Entry {
  name: string
  dir: boolean
  bytes: number
  // Milliseconds since the epoch.
  mtime: number
  count?: number
}

/** Where entries come from: the real filesystem or the demo's made-up one. */
interface Lister {
  /** The entries in `path`, or null when it can't be read. */
  list(path: string): Entry[] | null
}

const KINDS = ["code + deps", "vm images", "video", "photos", "caches", "other"] as const
const CODE_KIND = 0
const VM_KIND = 1
const VIDEO_KIND = 2
const PHOTO_KIND = 3
const CACHE_KIND = 4
const OTHER_KIND = 5

/** What a folder's contents are, inherited by everything inside it unless a folder says otherwise. */
type Tag = "code" | "cache" | "photos" | null

interface Folder {
  name: string
  path: string
  parent: Folder | null
  bytes: number
  files: number
  // Bytes per kind, in KINDS order.
  kinds: number[]
  children: Folder[]
  listed: boolean
  done: boolean
  // Child folders not done yet, plus one until this folder is listed.
  pending: number
  tag: Tag
  // What it is, when deleting it is safe because it rebuilds on its own.
  reclaim: string | null
}

interface FileInfo {
  name: string
  path: string
  bytes: number
  mtime: number
  // The scan root's child it lives in, for its color.
  top: string
}

interface Scan {
  root: Folder
  files: number
  lists: number
  // The folder being listed.
  at: string
  done: boolean
  startedAt: number
  finishedAt: number
  // Largest first.
  largest: FileInfo[]
  // Every reclaimable folder found, outermost only.
  reclaimable: Folder[]
  /** Lists folders until `lists` more are done or `ms` milliseconds pass, whichever is first. */
  step(limit: { lists?: number; ms?: number }): void
  /** How far the walk is, 0 to 1. */
  progress(): number
}

const KEEP_LARGEST = 200

const VM = new Set(["raw", "vmdk", "qcow2", "img", "iso", "vdi", "vhd", "vhdx", "dmg", "xip", "ova", "utm"])
const VIDEO = new Set(["mov", "mp4", "m4v", "mkv", "avi", "webm", "wmv", "flv", "mpg", "mpeg", "prores"])
const PHOTO = new Set(["jpg", "jpeg", "heic", "heif", "png", "gif", "tif", "tiff", "webp", "dng", "cr2", "cr3", "nef", "arw", "raf", "psd"])
const CODE = new Set([
  "ts", "tsx", "js", "jsx", "mjs", "cjs", "json", "map", "py", "pyc", "rs", "go", "c", "h", "cc", "cpp", "hpp",
  "m", "mm", "swift", "kt", "kts", "java", "class", "jar", "rb", "php", "cs", "o", "a", "so", "dylib", "rlib",
  "rmeta", "d", "wasm", "lock", "toml", "yaml", "yml", "gradle", "pack", "idx", "node", "whl", "gem",
])

function extOf(name: string) {
  const dot = name.lastIndexOf(".")
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : ""
}

function kindOf(name: string, tag: Tag) {
  const ext = extOf(name)
  if (VM.has(ext)) {
    return VM_KIND
  }
  if (VIDEO.has(ext)) {
    return VIDEO_KIND
  }
  if (tag === "cache") {
    return CACHE_KIND
  }
  if (tag === "photos" || PHOTO.has(ext)) {
    return PHOTO_KIND
  }
  if (tag === "code" || CODE.has(ext)) {
    return CODE_KIND
  }
  return OTHER_KIND
}

/** Folders that rebuild on their own, by their path from the scan root. */
function reclaimOf(rel: string, name: string, siblings: ReadonlySet<string>) {
  const ends = (suffix: string) => rel === suffix || rel.endsWith(`/${suffix}`)
  if (name === "node_modules") {
    return "node_modules"
  }
  if (name === "target" && siblings.has("Cargo.toml")) {
    return "Rust target"
  }
  if (ends("Library/Caches")) {
    return "Library/Caches"
  }
  if (ends("Library/Developer/Xcode/DerivedData")) {
    return "Xcode DerivedData"
  }
  if (ends(".npm/_cacache") || rel === ".npm") {
    return "npm cache"
  }
  if (rel === ".cache") {
    return "~/.cache"
  }
  if (ends(".gradle/caches")) {
    return "Gradle caches"
  }
  if (ends(".cargo/registry")) {
    return "Cargo registry"
  }
  return null
}

const CODE_RECLAIM = new Set(["node_modules", "Rust target", "Cargo registry"])

function tagOf(name: string, reclaim: string | null, inherited: Tag): Tag {
  if (reclaim) {
    return CODE_RECLAIM.has(reclaim) ? "code" : "cache"
  }
  if (inherited) {
    return inherited
  }
  if (name === ".git" || name === ".venv" || name === "venv" || name === "Pods") {
    return "code"
  }
  if (name.endsWith(".photoslibrary")) {
    return "photos"
  }
  return null
}

function join(parent: string, name: string) {
  return parent.endsWith("/") ? parent + name : `${parent}/${name}`
}

function createFolder(name: string, path: string, parent: Folder | null, tag: Tag, reclaim: string | null): Folder {
  return {
    name,
    path,
    parent,
    bytes: 0,
    files: 0,
    kinds: KINDS.map(() => 0),
    children: [],
    listed: false,
    done: false,
    pending: 1,
    tag,
    reclaim,
  }
}

/** The folder's path from the scan root: "" for the root itself. */
function relOf(root: Folder, folder: Folder) {
  return folder === root ? "" : folder.path.slice(join(root.path, "").length)
}

function createScan(lister: Lister, rootPath: string, clock: () => number = Date.now): Scan {
  const root = createFolder(rootPath, rootPath, null, null, null)
  const stack: Folder[] = [root]

  const finish = (folder: Folder) => {
    let current: Folder | null = folder
    while (current) {
      current.pending -= 1
      if (current.pending > 0) {
        return
      }
      current.done = true
      current = current.parent
    }
  }

  const topOf = (folder: Folder) => {
    let current = folder
    while (current.parent && current.parent !== root) {
      current = current.parent
    }
    return current === root ? "" : current.name
  }

  const keepLargest = (file: FileInfo) => {
    const list = scan.largest
    if (list.length >= KEEP_LARGEST && file.bytes <= (list[list.length - 1]?.bytes ?? 0)) {
      return
    }
    let at = list.length
    while (at > 0 && (list[at - 1]?.bytes ?? 0) < file.bytes) {
      at--
    }
    list.splice(at, 0, file)
    if (list.length > KEEP_LARGEST) {
      list.pop()
    }
  }

  const listOne = (folder: Folder) => {
    scan.at = folder.path
    scan.lists += 1
    const entries = lister.list(folder.path) ?? []
    const names = new Set(entries.map((entry) => entry.name))
    const parentRel = relOf(root, folder)
    const subfolders: Folder[] = []
    for (const entry of entries) {
      if (entry.dir) {
        const rel = parentRel ? `${parentRel}/${entry.name}` : entry.name
        const inside = folder.reclaim !== null || hasReclaimAbove(folder)
        const reclaim = inside ? null : reclaimOf(rel, entry.name, names)
        const child = createFolder(entry.name, join(folder.path, entry.name), folder, tagOf(entry.name, reclaim, folder.tag), reclaim)
        subfolders.push(child)
        if (reclaim) {
          scan.reclaimable.push(child)
        }
        continue
      }
      const count = entry.count ?? 1
      const kind = kindOf(entry.name, folder.tag)
      scan.files += count
      for (let current: Folder | null = folder; current; current = current.parent) {
        current.bytes += entry.bytes
        current.files += count
        current.kinds[kind] = (current.kinds[kind] ?? 0) + entry.bytes
      }
      if (count === 1) {
        keepLargest({ name: entry.name, path: join(folder.path, entry.name), bytes: entry.bytes, mtime: entry.mtime, top: topOf(folder) })
      }
    }
    subfolders.sort((left, right) => (left.name < right.name ? -1 : left.name > right.name ? 1 : 0))
    folder.children = subfolders
    folder.listed = true
    folder.pending += subfolders.length
    for (let index = subfolders.length - 1; index >= 0; index--) {
      const child = subfolders[index]
      if (child) {
        stack.push(child)
      }
    }
    finish(folder)
  }

  const hasReclaimAbove = (folder: Folder) => {
    for (let current = folder.parent; current; current = current.parent) {
      if (current.reclaim !== null) {
        return true
      }
    }
    return false
  }

  /** 0 to 1, from how many folders are done, a few levels down. */
  const progressOf = (folder: Folder, depth: number): number => {
    if (folder.done) {
      return 1
    }
    if (!folder.listed) {
      return 0
    }
    const count = folder.children.length
    if (count === 0) {
      return 1
    }
    let sum = 0
    for (const child of folder.children) {
      sum += depth > 0 && count <= 400 ? progressOf(child, depth - 1) : child.done ? 1 : 0
    }
    return sum / count
  }

  const scan: Scan = {
    root,
    files: 0,
    lists: 0,
    at: rootPath,
    done: false,
    startedAt: clock(),
    finishedAt: 0,
    largest: [],
    reclaimable: [],
    step: ({ lists = Number.POSITIVE_INFINITY, ms = Number.POSITIVE_INFINITY }) => {
      const until = clock() + ms
      let left = lists
      while (left > 0 && stack.length > 0) {
        const next = stack.pop()
        if (next) {
          listOne(next)
        }
        left--
        if (ms !== Number.POSITIVE_INFINITY && clock() >= until) {
          break
        }
      }
      if (stack.length === 0 && !scan.done) {
        scan.done = true
        scan.finishedAt = clock()
        scan.at = rootPath
      }
    },
    progress: () => (scan.done ? 1 : progressOf(root, 3)),
  }
  return scan
}

export {
  CACHE_KIND,
  createScan,
  type Entry,
  extOf,
  type FileInfo,
  type Folder,
  join,
  KINDS,
  kindOf,
  type Lister,
  reclaimOf,
  relOf,
  type Scan,
}
