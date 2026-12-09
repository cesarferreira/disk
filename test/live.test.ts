import assert from "node:assert/strict"
import { linkSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { test } from "node:test"
import { createLive, labelOf } from "../live.ts"
import { createLister, walk } from "../walk.ts"
import { createScan } from "../scan.ts"

test("the real filesystem: links are skipped and hard links count once", () => {
  const root = mkdtempSync(join(tmpdir(), "disk-test-"))
  try {
    mkdirSync(join(root, "sub"))
    writeFileSync(join(root, "sub", "big.bin"), Buffer.alloc(64 * 1024, 1))
    linkSync(join(root, "sub", "big.bin"), join(root, "again.bin"))
    symlinkSync(join(root, "sub"), join(root, "link"))
    const scan = createScan(createLister(root), root)
    scan.step({})
    assert.equal(scan.files, 1)
    // The worker's walk, applied by path, builds the same tree.
    const applied = createScan(null, root)
    walk(root, (batch) => {
      for (const [path, entries] of batch) {
        applied.apply(path, entries)
      }
    })
    assert.equal(applied.done, true)
    assert.equal(applied.files, 1)
    assert.equal(applied.root.bytes, scan.root.bytes)
    assert.deepEqual(scan.root.children.map((child) => child.name), ["sub"])
    assert.ok(scan.root.bytes >= 64 * 1024)
    assert.equal(createLister(root).list(join(root, "missing")), null)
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
