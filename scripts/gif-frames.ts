// Dumps the --demo scan frame by frame as JSON lines of cells: what scripts/gif.py draws.
// The clock is pinned so the timestamps in the GIF read like an afternoon.
const fixed = new Date(2026, 11, 9, 13, 35, 4).getTime()
Date.now = () => fixed
import { createWriteStream } from "node:fs"
import { createTestApp } from "tui"
import { keys, restart, view } from "../disk.ts"

const [columns, rows, seconds, fps, out] = [130, 40, 20, 12, process.argv[2] ?? "frames.jsonl"]
const step = 1000 / Number(fps)
// Once the scan is done: open Library, look around, and come back.
const presses: [number, string][] = [[11.5, "enter"], [13, "down"], [13.6, "down"], [15.5, "escape"], [16.5, "down"]]
restart()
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
