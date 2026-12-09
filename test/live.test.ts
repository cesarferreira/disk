import assert from "node:assert/strict"
import { linkSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { test } from "node:test"
import { crawl, createLive, labelOf } from "../live.ts"
import { createScan } from "../scan.ts"

/** Walks `root` with a pool of `workers` and resolves with the finished scan. */
async function scanOf(root: string, workers = 4) {
  const scan = createScan(null, root)
  const stop = crawl(root, scan, workers)
  for (let wait = 0; wait < 250 && !scan.done; wait++) {
    await new Promise((done) => setTimeout(done, 20))
  }
  stop()
  return scan
}

test("the real filesystem: links are skipped and hard links count once", async () => {
  const root = mkdtempSync(join(tmpdir(), "disk-test-"))
  try {
    mkdirSync(join(root, "sub"))
    writeFileSync(join(root, "sub", "big.bin"), Buffer.alloc(64 * 1024, 1))
    linkSync(join(root, "sub", "big.bin"), join(root, "again.bin"))
    symlinkSync(join(root, "sub"), join(root, "link"))
    const scan = await scanOf(root)
    assert.equal(scan.done, true)
    assert.equal(scan.files, 1)
    assert.deepEqual(scan.root.children.map((child) => child.name), ["sub"])
    assert.ok(scan.root.bytes >= 64 * 1024)
  } finally {
    rmSync(root, { recursive: true, force: true })
  }
})

test("many workers listing at once still put every folder under its parent, and every one is counted", async () => {
  const root = mkdtempSync(join(tmpdir(), "disk-test-"))
  try {
    let files = 0
    for (let a = 0; a < 6; a++) {
      for (let b = 0; b < 6; b++) {
        for (let c = 0; c < 4; c++) {
          const folder = join(root, `a${a}`, `b${b}`, `c${c}`)
          mkdirSync(folder, { recursive: true })
          writeFileSync(join(folder, "f.txt"), "x")
          files++
        }
      }
    }
    const scan = await scanOf(root)
    assert.equal(scan.done, true)
    assert.equal(scan.files, files)
    assert.equal(scan.lists, 1 + 6 + 36 + 144)
  } finally {
    rmSync(root, { recursive: true, force: true })
  }
})

test("paths are shown from the home folder", () => {
  assert.equal(labelOf("/Users/me", "/Users/me"), "~")
  assert.equal(labelOf("/Users/me/Developer", "/Users/me"), "~/Developer")
  assert.equal(labelOf("/Users/meow", "/Users/me"), "/Users/meow")
})

test("the live source walks on a worker thread and fills in the scan", async () => {
  const root = mkdtempSync(join(tmpdir(), "disk-test-"))
  try {
    mkdirSync(join(root, "a", "b"), { recursive: true })
    writeFileSync(join(root, "a", "b", "x.bin"), Buffer.alloc(8192, 1))
    const source = createLive(root)
    for (let wait = 0; wait < 100 && !source.scan.done; wait++) {
      await new Promise((done) => setTimeout(done, 20))
    }
    assert.equal(source.scan.done, true)
    assert.equal(source.scan.files, 1)
    assert.deepEqual(source.scan.largest.map((file) => file.name), ["x.bin"])
  } finally {
    rmSync(root, { recursive: true, force: true })
  }
})
