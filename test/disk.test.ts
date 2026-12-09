import assert from "node:assert/strict"
import { test } from "node:test"
import { createTestApp } from "tui"
import { age, keys, middle, restart, size, view } from "../disk.ts"

function run(ms: number, app: ReturnType<typeof createTestApp>) {
  for (let at = 0; at < ms; at += 33) {
    app.advance(33)
  }
  return app.screen().join("\n")
}

test("sizes, ages and long names read the way Finder shows them", () => {
  assert.equal(size(129e9), "129 GB")
  assert.equal(size(83.94e9), "83.9 GB")
  assert.equal(size(594e6), "594 MB")
  assert.equal(size(999.7e9), "1.0 TB")
  assert.equal(size(12), "12 B")
  assert.equal(age(Date.UTC(2026, 0, 1), Date.UTC(2026, 0, 1, 5)), "today")
  assert.equal(age(Date.UTC(2026, 0, 1), Date.UTC(2026, 0, 8)), "7 d")
  assert.equal(middle("Screen Recording 2026-12-02 at 18.42.17.mov", 23), "Screen Rec…18.42.17.mov")
})

test("the demo scans a home folder, then opens Library and comes back", () => {
  restart()
  const app = createTestApp({ columns: 130, rows: 40, fps: 30, view, keys })
  const scanning = run(3000, app)
  assert.match(scanning, /● SCANNING/)
  assert.match(scanning, /SCANNING {4}~\//)

  const done = run(9000, app)
  assert.match(done, /● DONE/)
  assert.match(done, /372 GB in ~/)
  assert.match(done, /485 GB of 995/)
  assert.match(done, /1,847,365 found/)
  assert.match(done, /Library 35% of used/)
  assert.match(done, /■ Library\s+[─╴]+\s+129 GB\s+35%\s+412,380/)
  assert.match(done, /■ Docker\.raw\s+64\.0 GB\s+today/)
  assert.match(done, /node_modules · 14 repos\s+[─╴]+\s+18\.6 GB/)
  assert.match(done, /vm images\s+[─╴]+\s+18%/)

  app.press("enter")
  const library = run(500, app)
  assert.match(library, /DISK {3}\/ {2}~\/Library/)
  assert.match(library, /129 GB in ~\/Library/)
  assert.match(library, /Containers 51% of used/)
  assert.doesNotMatch(library, /node_modules/)

  app.press("escape")
  assert.match(run(500, app), /372 GB in ~/)

  app.press("r")
  assert.match(run(500, app), /● SCANNING/)
})

test("a small terminal drops the files panel and folds folders that don't fit", () => {
  restart()
  const app = createTestApp({ columns: 80, rows: 24, fps: 30, view, keys })
  const screen = run(12000, app)
  assert.match(screen, /FOLDERS BY SIZE/)
  assert.doesNotMatch(screen, /LARGEST FILES/)
  assert.match(screen, /■ \d+ more/)
})

test("a short terminal keeps a blank row between the stats and the scan line", () => {
  restart()
  const app = createTestApp({ columns: 160, rows: 30, fps: 30, view, keys })
  const lines = run(3000, app).split("\n")
  const scanning = lines.findIndex((line) => /^ {3}SCANNING/.test(line))
  assert.ok(scanning > 0)
  assert.equal(lines[scanning - 1]?.trim(), "")
  assert.match(lines[scanning - 2] ?? "", /GB in ~/)
})
