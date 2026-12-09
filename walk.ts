// The walk over the real filesystem, the way `du -x` counts it: it stays on the root's filesystem,
// skips symbolic links, counts hard-linked files once, and uses the blocks a file takes on disk, so
// sparse files such as Docker.raw count for what they hold. It runs on a worker thread
// (scan-worker.ts), so slow disks never hold up the screen.

import { lstatSync, readdirSync } from "node:fs"
import { type Entry, join, type Lister } from "./scan.ts"

/** Folder listings, in the order they were made: every folder comes after its parent. */
type Batch = [path: string, entries: Entry[]][]

// How often a batch goes out while walking, in milliseconds, and the most listings it holds.
const EVERY = 16
const MOST = 1000

function createLister(root: string): Lister {
  const device = lstatSync(root).dev
  const seen = new Set<string>()
  return {
    list: (path) => {
      let names: string[]
      try {
        names = readdirSync(path)
      } catch {
        return null
      }
      const entries: Entry[] = []
      for (const name of names) {
        try {
          const stat = lstatSync(join(path, name))
          if (stat.isSymbolicLink()) {
            continue
          }
          if (stat.isDirectory()) {
            if (stat.dev === device) {
              entries.push({ name, dir: true, bytes: 0, mtime: stat.mtimeMs })
            }
            continue
          }
          if (stat.nlink > 1) {
            const key = `${stat.dev}:${stat.ino}`
            if (seen.has(key)) {
              continue
            }
            seen.add(key)
          }
          const bytes = typeof stat.blocks === "number" && stat.blocks >= 0 ? stat.blocks * 512 : stat.size
          entries.push({ name, dir: false, bytes, mtime: stat.mtimeMs })
        } catch {
          // Gone or unreadable since it was listed.
        }
      }
      return entries
    },
  }
}

/** Walks `root` depth first, handing over listings in batches. A folder it can't read lists empty. */
function walk(root: string, send: (batch: Batch) => void, clock: () => number = Date.now) {
  const lister = createLister(root)
  const stack = [root]
  let batch: Batch = []
  let last = clock()
  while (stack.length > 0) {
    const path = stack.pop() ?? root
    const entries = lister.list(path) ?? []
    batch.push([path, entries])
    for (let index = entries.length - 1; index >= 0; index--) {
      const entry = entries[index]
      if (entry?.dir) {
        stack.push(join(path, entry.name))
      }
    }
    if (batch.length >= MOST || clock() - last >= EVERY) {
      send(batch)
      batch = []
      last = clock()
    }
  }
  send(batch)
}

export { type Batch, createLister, walk }
