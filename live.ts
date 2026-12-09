// The real filesystem: a worker thread walks it (walk.ts) and the main thread only adds what it
// finds to the scan, so the screen keeps drawing however slow the disk is.

import { statfsSync } from "node:fs"
import { homedir } from "node:os"
import { resolve } from "node:path"
import { Worker } from "node:worker_threads"
import { createScan } from "./scan.ts"
import type { Source } from "./source.ts"
import type { Batch } from "./walk.ts"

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
  // Fails here, before the screen opens, when the root can't be read.
  statfsSync(root)
  let worker: Worker | null = null

  const start = () => {
    void worker?.terminate()
    const scan = createScan(null, root)
    const mine = new Worker(new URL("./scan-worker.ts", import.meta.url), { workerData: { root } })
    mine.on("message", (batch: Batch) => {
      // A restart leaves the old walk behind.
      if (mine !== worker) {
        return
      }
      for (const [folder, entries] of batch) {
        scan.apply(folder, entries)
      }
    })
    worker = mine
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

export { createLive, labelOf }
