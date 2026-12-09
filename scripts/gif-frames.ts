// Dumps a made-up session frame by frame as JSON lines of cells: what scripts/gif.py draws. It opens
// on a picker of made-up disks, scans the --demo home folder, and looks inside Library. Nothing on
// this machine is read. The clock is pinned so the timestamps in the GIF read like an afternoon.
const fixed = new Date(2026, 11, 9, 13, 35, 4).getTime()
Date.now = () => fixed
import { createWriteStream } from "node:fs"
import { createTestApp } from "tui"
import { createDemo, FREE, TOTAL } from "../demo.ts"
import { keys, pick, view } from "../disk.ts"

const [columns, rows, seconds, fps, out] = [130, 40, 23, 12, process.argv[2] ?? "frames.jsonl"]
const TB = 1e12
const disks = [
  { label: "~", path: "/Users/you", type: "apfs", total: TOTAL, used: TOTAL - FREE, free: FREE },
  { label: "/Volumes/Archive", path: "/Volumes/Archive", type: "apfs", total: 4 * TB, used: 2.9 * TB, free: 1.1 * TB },
  { label: "/Volumes/Backup", path: "/Volumes/Backup", type: "hfs", total: 2 * TB, used: 1.62 * TB, free: 0.38 * TB },
  { label: "/Volumes/SD Card", path: "/Volumes/SD Card", type: "exfat", total: 0.256 * TB, used: 0.081 * TB, free: 0.175 * TB },
]
const step = 1000 / Number(fps)
// Browse the disks and pick your home folder; once the scan is done, open Library, look around,
// and come back.
const presses: [number, string][] = [
  [0.9, "down"], [1.5, "down"], [2.1, "up"], [2.7, "up"], [3.4, "enter"],
  [14.5, "enter"], [16, "down"], [16.6, "down"], [18.5, "escape"], [19.5, "down"],
]
pick(disks, () => createDemo())
const app = createTestApp({ columns, rows, view, keys, fps: 30 })
const file = createWriteStream(out)
let now = 0
for (let index = 0; index < Number(seconds) * Number(fps); index++) {
  const target = index * step
  while (now < target) {
    app.advance(Math.min(33, target - now))
    now += Math.min(33, target - now)
    while (presses.length && presses[0]![0] * 1000 <= now) {
      app.press(presses.shift()![1])
    }
  }
  const frame: [string, string, string, boolean][][] = []
  for (let y = 0; y < Number(rows); y++) {
    const line: [string, string, string, boolean][] = []
    for (let x = 0; x < Number(columns); x++) {
      const cell = app.cell(x, y)
      line.push([cell.text, String(cell.fg), String(cell.bg), cell.bold])
    }
    frame.push(line)
  }
  file.write(JSON.stringify(frame) + "\n")
}
file.end()
