// The real filesystem: lists folders with lstat, the way `du -x` counts them. It stays on the
// root's filesystem, skips symbolic links, counts hard-linked files once, and uses the blocks a
// file takes on disk, so sparse files such as Docker.raw count for what they hold.

import { lstatSync, readdirSync, statfsSync } from "node:fs"
import { homedir } from "node:os"
import { resolve } from "node:path"
import { createScan, type Entry, join, type Lister } from "./scan.ts"
import type { Source } from "./source.ts"

// Milliseconds of scanning between yields, so frames keep drawing.
const SLICE = 24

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

/** "~" for the home folder, "~/x" inside it, the absolute path otherwise. */
function labelOf(path: string, home = homedir()) {
  if (path === home) {
    return "~"
  }
  if (path.startsWith(`${home}/`)) {
    return `~${path.slice(home.length)}`
  }
  return path
}

function createLive(path = homedir()): Source {
  const root = resolve(path)
  let generation = 0

  const start = () => {
    const scan = createScan(createLister(root), root)
    const mine = ++generation
    const run = () => {
      // A restart leaves the old scan behind.
      if (mine !== generation) {
        return
      }
      scan.step({ ms: SLICE })
      if (!scan.done) {
        setTimeout(run, 1)
      }
    }
    setTimeout(run, 1)
    return scan
  }

  const source: Source = {
    live: true,
    label: labelOf(root),
    scan: start(),
    disk: () => {
      try {
        const stats = statfsSync(root)
        return { total: stats.blocks * stats.bsize, free: stats.bavail * stats.bsize }
      } catch {
        return { total: 0, free: 0 }
      }
    },
    now: Date.now,
    tick: () => {},
    restart: () => {
      source.scan = start()
    },
  }
  return source
}

export { createLister, createLive, labelOf }
