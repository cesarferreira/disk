// What the dashboard reads: a scan, the disk it is on, and how to start it over.

import type { Scan } from "./scan.ts"

type Hex = `#${string}`

interface DiskSpace {
  // Bytes.
  total: number
  free: number
}

interface Source {
  live: boolean
  // How the scan root is shown, such as "~".
  label: string
  scan: Scan
  disk(): DiskSpace
  /** The wall clock, in milliseconds: file ages are counted from it. */
  now(): number
  /** Called every frame with seconds since the dashboard started: the demo scans here. */
  tick(time: number): void
  /** Starts a new scan of the same root. */
  restart(): void
  /** Stops scanning for good: the dashboard is leaving this source. */
  stop(): void
}

export type { DiskSpace, Hex, Source }
