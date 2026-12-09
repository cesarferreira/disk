import assert from "node:assert/strict"
import { existsSync, mkdirSync, mkdtempSync, renameSync, rmSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { test } from "node:test"
import { createTestApp } from "tui"
import { createDemo } from "../demo.ts"
import { age, keys, middle, restart, size, use, view } from "../disk.ts"
import { createLive } from "../live.ts"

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
  assert.doesNotMatch(screen, /d delete/)
  app.press("d")
  assert.doesNotMatch(run(100, app), /PERMANENT DELETE/)
  app.press("tab")
  assert.match(run(100, app), /▎■ Docker\.raw/)
  app.press("tab")
  assert.match(run(100, app), /FOLDERS BY SIZE/)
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

test("delete confirms the selected item, rejects replacements, and keeps the current scan", async () => {
  const root = mkdtempSync(join(tmpdir(), "disk-delete-"))
  const folder = join(root, "sub")
  const largeFile = join(root, "keep.bin")
  const smallFile = join(root, "-delete.bin")
  const original = join(root, "original.bin")
  mkdirSync(folder)
  writeFileSync(largeFile, Buffer.alloc(64 * 1024))
  writeFileSync(smallFile, Buffer.alloc(32 * 1024))
  writeFileSync(join(folder, "nested.txt"), "inside")
  const source = createLive(root)
  use(source)
  const app = createTestApp({ columns: 110, rows: 30, fps: 30, view, keys })
  const waitFor = async (pattern: RegExp) => {
    let screen = run(100, app)
    for (let wait = 0; !pattern.test(screen) && wait < 100; wait++) {
      await new Promise((done) => setTimeout(done, 20))
      screen = run(100, app)
    }
    assert.match(screen, pattern)
  }
  try {
    await waitFor(/● DONE/)
    const scan = source.scan
    const lists = scan.lists
    const finishedAt = scan.finishedAt
    const footer = app.screen().findIndex((line) => line.includes("d delete"))
    assert.ok(footer >= 0)
    assert.notEqual(app.cell(3, footer).fg, app.cell(6, footer).fg)

    app.press("d")
    assert.match(run(100, app), /Delete folder and its contents\?/)
    app.press("enter")
    assert.match(run(100, app), /PERMANENT DELETE/)
    assert.ok(existsSync(join(folder, "nested.txt")))
    app.press("n")

    app.press("tab")
    assert.match(run(100, app), /▎■ keep\.bin/)
    app.press("down")
    app.press("d")
    assert.match(run(100, app), /\/-delete\.bin/)
    renameSync(smallFile, original)
    writeFileSync(smallFile, Buffer.alloc(48 * 1024))
    app.press("y")
    await waitFor(/DELETE FAILED/)
    assert.ok(existsSync(smallFile) && existsSync(original))
    app.press("escape")

    await waitFor(/● DONE/)
    app.press("d")
    assert.match(run(100, app), /\/-delete\.bin/)
    app.press("y")
    await waitFor(/● DONE/)
    assert.equal(existsSync(smallFile), false)
    assert.ok(existsSync(largeFile) && existsSync(original))
    assert.doesNotMatch(run(100, app), /-delete\.bin/)
    assert.equal(source.scan, scan)
    assert.equal(scan.files, 2)

    app.press("tab")
    run(100, app)
    app.press("enter")
    assert.match(run(100, app), /DISK {3}\/.*\/sub/)
    app.press("tab")
    run(100, app)
    app.press("d")
    assert.match(run(100, app), /\/sub\/nested\.txt/)
    app.press("y")
    await waitFor(/DISK {3}\/.*\/sub/)
    assert.equal(existsSync(join(folder, "nested.txt")), false)
    assert.equal(scan.files, 1)

    app.press("tab")
    run(100, app)
    app.press("escape")
    run(100, app)
    app.press("d")
    assert.match(run(100, app), /Delete folder and its contents\?/)
    app.press("y")
    await waitFor(/● DONE/)
    assert.equal(existsSync(folder), false)
    assert.ok(existsSync(largeFile))
    assert.equal(source.scan, scan)
    assert.equal(scan.lists, lists)
    assert.equal(scan.finishedAt, finishedAt)
  } finally {
    source.stop()
    use(createDemo())
    rmSync(root, { recursive: true, force: true })
  }
})
