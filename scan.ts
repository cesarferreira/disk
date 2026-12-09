// The scan: the tree of folders and their running totals, built one folder listing at a time so
// every number grows while it runs. Listings come from a walk on a worker thread (`apply`), or, for
// the demo, from a lister it calls itself (`step`). Each folder retains a compact snapshot of its
// files so deletions can update the totals and largest files without walking the filesystem again.

/** One thing in a folder. `count` > 1 stands for that many files together (the demo uses it). */
interface Entry {
  name: string
  dir: boolean
  bytes: number
  // Milliseconds since the epoch.
  mtime: number
  count?: number
  // Set on a file with more than one hard link: the same key means the same file, counted once.
  link?: string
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
  folder: Folder
  link: string | null
  // Position in the folder snapshot for regular files; hard links use their own index.
  index: number
}

interface FileSnapshot {
  folder: Folder
  // Concatenated names, sliced using the offsets of adjacent entries.
  names: string
  offsets: Uint32Array
  count: number
  // Alternating allocated bytes and modification time, with -1 bytes for a deleted file.
  stats: Float64Array
  maxBytes: number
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
  /** Lists folders with its own lister until `lists` more are done or `ms` milliseconds pass. */
  step(limit: { lists?: number; ms?: number }): void
  /** Adds a pending folder's listing, returning false if it was already listed or removed. */
  apply(path: string, entries: readonly Entry[]): boolean
  removeFile(file: FileInfo): void
  removeFolder(folder: Folder): void
  /** How far the walk is, 0 to 1. */
  progress(): number
}

const KEEP_LARGEST = 200
const KEEP_CANDIDATES = KEEP_LARGEST * 2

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

function createScan(lister: Lister | null, rootPath: string, clock: () => number = Date.now): Scan {
  const root = createFolder(rootPath, rootPath, null, null, null)
  // Folders found but not listed yet: in walk order for `step`, by path for `apply`.
  const stack: Folder[] = [root]
  const waiting = new Map<string, Folder>([[rootPath, root]])
  const links = new Map<string, FileInfo[]>()
  const folderLinks = new Map<string, FileInfo[]>()
  const snapshots = new Map<string, FileSnapshot>()
  const candidates: FileInfo[] = []
  let omitted = false
  let largestChanged = false

  const finishScan = () => {
    if (root.done && !scan.done) {
      scan.done = true
      scan.finishedAt = clock()
      scan.at = rootPath
    }
  }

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

  const nameAt = (snapshot: FileSnapshot, index: number) =>
    snapshot.names.slice(snapshot.offsets[index], snapshot.offsets[index + 1])

  const fileOf = (folder: Folder, name: string, bytes: number, mtime: number, link: string | null, index: number): FileInfo =>
    ({ name, path: join(folder.path, name), bytes, mtime, top: topOf(folder), folder, link, index })

  const fits = (bytes: number) =>
    candidates.length < KEEP_CANDIDATES || bytes > (candidates[candidates.length - 1]?.bytes ?? 0)

  const keepLargest = (file: FileInfo) => {
    if (!fits(file.bytes)) {
      omitted = true
      return
    }
    let at = candidates.length
    while (at > 0 && (candidates[at - 1]?.bytes ?? 0) < file.bytes) {
      at--
    }
    candidates.splice(at, 0, file)
    largestChanged ||= at < KEEP_LARGEST
    if (candidates.length > KEEP_CANDIDATES) {
      candidates.pop()
      omitted = true
    }
  }

  const publishLargest = () => {
    if (largestChanged) {
      scan.largest = candidates.slice(0, KEEP_LARGEST)
      largestChanged = false
    }
  }

  const refillLargest = () => {
    // Keep a reserve so repeated deletes can promote the next files without revisiting the index.
    if (omitted && candidates.length < KEEP_LARGEST) {
      const kept = new Set(candidates.map((file) => file.path))
      omitted = false
      for (const snapshot of snapshots.values()) {
        if (!fits(snapshot.maxBytes)) {
          omitted = true
          continue
        }
        for (let index = 0; index < snapshot.count; index++) {
          const bytes = snapshot.stats[index * 2] ?? 0
          if (bytes < 0) {
            continue
          }
          if (!fits(bytes)) {
            omitted = true
            continue
          }
          const name = nameAt(snapshot, index)
          if (!kept.has(join(snapshot.folder.path, name))) {
            keepLargest(fileOf(snapshot.folder, name, bytes, snapshot.stats[index * 2 + 1] ?? 0, null, index))
          }
        }
      }
      for (const group of links.values()) {
        const owner = group[0]
        if (owner && !kept.has(owner.path)) {
          keepLargest(owner)
        }
      }
    }
    publishLargest()
  }

  const addTotals = (folder: Folder, bytes: number, count: number, kind: number) => {
    scan.files += count
    for (let current: Folder | null = folder; current; current = current.parent) {
      current.bytes += bytes
      current.files += count
      current.kinds[kind] = (current.kinds[kind] ?? 0) + bytes
    }
  }

  const addFileTotals = (file: FileInfo, sign: number) =>
    addTotals(file.folder, sign * file.bytes, sign, kindOf(file.name, file.folder.tag))

  const removeLinks = (link: string, removed: (file: FileInfo) => boolean) => {
    const group = links.get(link)
    const owner = group?.[0]
    if (!group || !owner) {
      return
    }
    const survivors = group.filter((file) => !removed(file))
    const next = survivors[0]
    if (next) {
      links.set(link, survivors)
      if (next.path !== owner.path) {
        addFileTotals(next, 1)
        keepLargest(next)
      }
    } else {
      links.delete(link)
    }
  }

  const removeCandidates = (removed: (file: FileInfo) => boolean) => {
    for (let index = candidates.length - 1; index >= 0; index--) {
      const file = candidates[index]
      if (file && removed(file)) {
        candidates.splice(index, 1)
        largestChanged ||= index < KEEP_LARGEST
      }
    }
  }

  const listOne = (folder: Folder, entries: readonly Entry[]) => {
    waiting.delete(folder.path)
    scan.at = folder.path
    scan.lists += 1
    const names = new Set(entries.map((entry) => entry.name))
    const parentRel = relOf(root, folder)
    const subfolders: Folder[] = []
    const namesOfFiles: string[] = []
    let stats: Float64Array | null = null
    let offsets: Uint32Array | null = null
    let maxBytes = 0
    const linked: FileInfo[] = []
    for (const entry of entries) {
      if (entry.dir) {
        const rel = parentRel ? `${parentRel}/${entry.name}` : entry.name
        const inside = folder.reclaim !== null || hasReclaimAbove(folder)
        const reclaim = inside ? null : reclaimOf(rel, entry.name, names)
        const child = createFolder(entry.name, join(folder.path, entry.name), folder, tagOf(entry.name, reclaim, folder.tag), reclaim)
        subfolders.push(child)
        waiting.set(child.path, child)
        if (reclaim) {
          scan.reclaimable.push(child)
        }
        continue
      }
      if (entry.link !== undefined) {
        const file = fileOf(folder, entry.name, entry.bytes, entry.mtime, entry.link, -1)
        linked.push(file)
        const group = links.get(entry.link)
        if (group) {
          group.push(file)
          continue
        }
        links.set(entry.link, [file])
        addFileTotals(file, 1)
        keepLargest(file)
        continue
      }
      const count = entry.count ?? 1
      addTotals(folder, entry.bytes, count, kindOf(entry.name, folder.tag))
      if (count === 1) {
        stats ??= new Float64Array(entries.length * 2)
        offsets ??= new Uint32Array(entries.length + 1)
        const index = namesOfFiles.length
        namesOfFiles.push(entry.name)
        offsets[index + 1] = (offsets[index] ?? 0) + entry.name.length
        stats[index * 2] = entry.bytes
        stats[index * 2 + 1] = entry.mtime
        maxBytes = Math.max(maxBytes, entry.bytes)
        if (fits(entry.bytes)) {
          keepLargest(fileOf(folder, entry.name, entry.bytes, entry.mtime, null, index))
        } else {
          omitted = true
        }
      }
    }
    if (stats && offsets) {
      snapshots.set(folder.path, { folder, names: namesOfFiles.join(""), offsets, count: namesOfFiles.length, stats, maxBytes })
    }
    if (linked.length > 0) {
      folderLinks.set(folder.path, linked)
    }
    publishLargest()
    subfolders.sort((left, right) => (left.name < right.name ? -1 : left.name > right.name ? 1 : 0))
    folder.children = subfolders
    folder.listed = true
    folder.pending += subfolders.length
    // Only `step` walks the stack; `apply` gets its folders by path.
    for (let index = subfolders.length - 1; lister && index >= 0; index--) {
      const child = subfolders[index]
      if (child) {
        stack.push(child)
      }
    }
    finish(folder)
    finishScan()
  }

  const hasReclaimAbove = (folder: Folder) => {
    for (let current = folder.parent; current; current = current.parent) {
      if (current.reclaim !== null) {
        return true
      }
    }
    return false
  }

  const removeCargoManifest = (parent: Folder, name: string) => {
    // Cargo.toml is the only sibling that can affect a folder's reclaim status and file kinds.
    if (name !== "Cargo.toml") {
      return
    }
    const target = parent.children.find((folder) => folder.reclaim === "Rust target")
    if (!target) {
      return
    }
    scan.reclaimable = scan.reclaimable.filter((folder) => folder.path !== target.path)
    const retag = (folder: Folder, reclaim: string | null) => {
      const oldTag = folder.tag
      folder.reclaim = reclaim
      folder.tag = tagOf(folder.name, reclaim, folder.parent?.tag ?? null)
      if (reclaim) {
        scan.reclaimable.push(folder)
      }
      const snapshot = snapshots.get(folder.path)
      const linked = folderLinks.get(folder.path) ?? []
      const names = new Set<string>()
      const reclassify = (file: string, bytes: number) => {
        if (file === "Cargo.toml") {
          names.add(file)
        }
        if (folder.tag !== oldTag) {
          const from = kindOf(file, oldTag)
          const to = kindOf(file, folder.tag)
          if (from !== to) {
            addTotals(folder, -bytes, 0, from)
            addTotals(folder, bytes, 0, to)
          }
        }
      }
      if (snapshot) {
        for (let index = 0; index < snapshot.count; index++) {
          const bytes = snapshot.stats[index * 2] ?? 0
          if (bytes >= 0) {
            reclassify(nameAt(snapshot, index), bytes)
          }
        }
      }
      for (const file of linked) {
        const owner = file.link !== null && links.get(file.link)?.[0]?.path === file.path
        reclassify(file.name, owner ? file.bytes : 0)
      }
      if (folder.children.some((child) => child.name === "Cargo.toml")) {
        names.add("Cargo.toml")
      }
      const inside = reclaim !== null || hasReclaimAbove(folder)
      for (const child of folder.children) {
        retag(child, inside ? null : reclaimOf(relOf(root, child), child.name, names))
      }
    }
    retag(target, null)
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
      while (left > 0 && stack.length > 0 && lister) {
        const next = stack.pop()
        if (next && waiting.has(next.path)) {
          listOne(next, lister.list(next.path) ?? [])
        }
        left--
        if (ms !== Number.POSITIVE_INFINITY && clock() >= until) {
          break
        }
      }
    },
    apply: (path, entries) => {
      const folder = waiting.get(path)
      if (!folder) {
        return false
      }
      listOne(folder, entries)
      return true
    },
    removeFile: (file) => {
      const removed = (item: FileInfo) => item.path === file.path
      if (file.link !== null) {
        const linked = folderLinks.get(file.folder.path)
        if (!linked?.some(removed)) {
          return
        }
        folderLinks.set(file.folder.path, linked.filter((item) => !removed(item)))
      } else {
        const snapshot = snapshots.get(file.folder.path)
        const index = file.index * 2
        if (!snapshot || (snapshot.stats[index] ?? -1) < 0) {
          return
        }
        snapshot.stats[index] = -1
      }
      addFileTotals(file, -1)
      removeCandidates(removed)
      if (file.link !== null) {
        removeLinks(file.link, removed)
      }
      removeCargoManifest(file.folder, file.name)
      refillLargest()
    },
    removeFolder: (folder) => {
      const parent = folder.parent
      if (!parent || !parent.children.includes(folder)) {
        return
      }
      parent.children = parent.children.filter((child) => child !== folder)
      scan.files -= folder.files
      for (let current: Folder | null = parent; current; current = current.parent) {
        current.bytes -= folder.bytes
        current.files -= folder.files
        for (let kind = 0; kind < KINDS.length; kind++) {
          current.kinds[kind] = (current.kinds[kind] ?? 0) - (folder.kinds[kind] ?? 0)
        }
      }
      const removedPaths = new Set<string>()
      const removedLinks = new Set<string>()
      const pending = [folder]
      while (pending.length > 0) {
        const child = pending.pop()
        if (!child) {
          break
        }
        removedPaths.add(child.path)
        waiting.delete(child.path)
        snapshots.delete(child.path)
        for (const file of folderLinks.get(child.path) ?? []) {
          if (file.link !== null) {
            removedLinks.add(file.link)
          }
        }
        folderLinks.delete(child.path)
        for (const subfolder of child.children) {
          pending.push(subfolder)
        }
      }
      const removed = (file: FileInfo) => removedPaths.has(file.folder.path)
      removeCandidates(removed)
      for (const link of removedLinks) {
        removeLinks(link, removed)
      }
      scan.reclaimable = scan.reclaimable.filter((item) => !removedPaths.has(item.path))
      removeCargoManifest(parent, folder.name)
      if (removedPaths.has(scan.at)) {
        scan.at = parent.path
      }
      if (!folder.done) {
        finish(parent)
        finishScan()
      }
      refillLargest()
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
