// The worker thread that walks the disk: it gets the root and posts batches of listings back.

import { parentPort, workerData } from "node:worker_threads"
import { walk } from "./walk.ts"

const { root } = workerData as { root: string }
walk(root, (batch) => parentPort?.postMessage(batch))
