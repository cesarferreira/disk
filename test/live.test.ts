import assert from "node:assert/strict"
import { linkSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { test } from "node:test"
import { createLister, labelOf } from "../live.ts"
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
