// The real filesystem: a pool of worker threads lists folders and the main thread only adds what
// they find to the scan, so the screen keeps drawing however slow the disk is.
//
// On a network filesystem such as NFS every stat is a round trip of about a millisecond, so one
// thread at a time crawls. Each worker lists its folders one stat at a time, and the pool keeps
// WORKERS of them going at once.

import { execFile } from "node:child_process"
import { lstatSync, realpathSync, statfsSync } from "node:fs"
import { homedir, platform } from "node:os"
import { resolve } from "node:path"
import { Worker } from "node:worker_threads"
import { readMounts } from "./disks.ts"
import { createScan, join, type Scan } from "./scan.ts"
import type { Source } from "./source.ts"
import type { Batch } from "./walk.ts"

// Waiting on the network costs no CPU, so this doesn't follow the cores. On NFS, 16 workers took
// 97 s for a cache of 128k files, 32 took 44 s, and 64 no less: the server is the limit by then.
const WORKERS = 32
// The most folders a worker gets at once: more means fewer messages, fewer means a fairer share.
const CHUNK = 8

/** Walks `root` with a pool of workers into `scan`; returns a function that stops it. */
function crawl(root: string, scan: Scan, workers = WORKERS) {
  const queue = [root]
  const idle: Worker[] = []
  const pool: Worker[] = []
  let busy = 0
  let stopped = false

  const stop = () => {
    stopped = true
    for (const worker of pool) {
      void worker.terminate()
    }
  }

  const feed = () => {
    while (idle.length > 0 && queue.length > 0) {
      const worker = idle.pop()
      if (!worker) {
        break
      }
      // Share the queue across the idle workers, from the deepest folders found last.
      const take = Math.max(1, Math.min(CHUNK, Math.ceil(queue.length / (idle.length + 1))))
      worker.postMessage(queue.splice(Math.max(0, queue.length - take), take))
      busy++
    }
    if (busy === 0 && queue.length === 0) {
      stop()
    }
  }

  for (let index = 0; index < workers; index++) {
    const worker = new Worker(new URL("./scan-worker.ts", import.meta.url), { workerData: { root } })
    worker.on("message", (batch: Batch) => {
      if (stopped) {
        return
      }
      busy--
      for (const [path, entries] of batch) {
        if (!scan.apply(path, entries)) {
          continue
        }
        for (const entry of entries) {
          if (entry.dir) {
            queue.push(join(path, entry.name))
          }
        }
      }
      idle.push(worker)
      feed()
    })
    pool.push(worker)
    idle.push(worker)
  }
  feed()
  return stop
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

/** Captures the entry shown in the prompt so confirmation can reject a replacement. */
function prepareDelete(root: string, path: string, directory: boolean, onPartialFailure: () => void) {
  const prefix = join(root, "")
  if (!path.startsWith(prefix) || path === prefix) {
    throw new Error("The item must be inside the scan root.")
  }
  const base = realpathSync(root)
  const target = join(base, path.slice(prefix.length))
  const device = lstatSync(base).dev
  const check = () => {
    const stat = lstatSync(target)
    if (stat.isSymbolicLink() || stat.isDirectory() !== directory || stat.dev !== device || realpathSync(target) !== target) {
      throw new Error("The item changed or is outside the scanned filesystem.")
    }
    return stat
  }
  const original = check()

  return async () => {
    if (directory) {
      const mounts = readMounts([])
      if (mounts.length === 0 || mounts.some((mount) =>
        mount.path === target || mount.path.startsWith(join(target, "")) ||
        mount.path === path || mount.path.startsWith(join(path, "")),
      )) {
        throw new Error("The folder contains a mount point or its mounts could not be checked.")
      }
    }
    if (realpathSync(root) !== base || check().ino !== original.ino) {
      throw new Error("The item changed after the confirmation prompt opened.")
    }
    const args = directory ? ["-r", platform() === "darwin" ? "-x" : "--one-file-system"] : []
    try {
      await new Promise<void>((done, fail) => {
        execFile("/bin/rm", [...args, "--", target], { encoding: "utf8" }, (error, _stdout, stderr) => {
          if (error) {
            fail(new Error(stderr.split("\n", 1)[0] || error.message))
          } else {
            done()
          }
        })
      })
    } catch (error) {
      if (directory) {
        onPartialFailure()
      }
      throw error
    }
  }
}

function createLive(path = homedir()): Source {
  const root = resolve(path)
  // Fails here, before the screen opens, when the root can't be read.
  statfsSync(root)
  let stop = () => {}

  const start = () => {
    stop()
    const scan = createScan(null, root)
    stop = crawl(root, scan)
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
    stop: () => stop(),
  }
  return source
}

export { crawl, createLive, labelOf, prepareDelete }
