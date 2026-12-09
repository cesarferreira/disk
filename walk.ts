// Listing one folder of the real filesystem, the way `du -x` counts it: it stays on the root's
// filesystem, skips symbolic links, and uses the blocks a file takes on disk, so sparse files such as
// Docker.raw count for what they hold. Files with more than one hard link carry a `link` key, so the
// scan counts them once.

import { lstatSync, readdirSync } from "node:fs"
import { type Entry, join, type Lister } from "./scan.ts"

/** Folder listings: the path and what's in it. */
type Batch = [path: string, entries: Entry[]][]

function createLister(root: string): Lister {
  const device = lstatSync(root).dev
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
          const bytes = typeof stat.blocks === "number" && stat.blocks >= 0 ? stat.blocks * 512 : stat.size
          const entry: Entry = { name, dir: false, bytes, mtime: stat.mtimeMs }
          if (stat.nlink > 1) {
            entry.link = `${stat.dev}:${stat.ino}`
          }
          entries.push(entry)
        } catch {
          // Gone or unreadable since it was listed.
        }
      }
      return entries
    },
  }
}

export { type Batch, createLister }
