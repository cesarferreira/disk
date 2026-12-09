// One of the threads that list folders: it gets paths to list and posts their listings back. A
// folder it can't read lists empty.

import { parentPort, workerData } from "node:worker_threads"
import { type Batch, createLister } from "./walk.ts"

const lister = createLister((workerData as { root: string }).root)
parentPort?.on("message", (paths: string[]) => {
  const batch: Batch = paths.map((path) => [path, lister.list(path) ?? []])
  parentPort?.postMessage(batch)
})
