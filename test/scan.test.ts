import assert from "node:assert/strict"
import { test } from "node:test"
import { createScan, type Entry, KINDS, kindOf, reclaimOf } from "../scan.ts"

const file = (name: string, bytes: number, mtime = 0): Entry => ({ name, dir: false, bytes, mtime })
const dir = (name: string): Entry => ({ name, dir: true, bytes: 0, mtime: 0 })

function lister(tree: Record<string, Entry[]>) {
  return { list: (path: string) => tree[path] ?? null }
}

test("folders that rebuild on their own are recognized by their path", () => {
  assert.equal(reclaimOf("web/node_modules", "node_modules", new Set()), "node_modules")
  assert.equal(reclaimOf("Library/Caches", "Caches", new Set()), "Library/Caches")
  assert.equal(reclaimOf("Library/Developer/Xcode/DerivedData", "DerivedData", new Set()), "Xcode DerivedData")
  assert.equal(reclaimOf(".npm", ".npm", new Set()), "npm cache")
  assert.equal(reclaimOf("cli/target", "target", new Set(["Cargo.toml", "src"])), "Rust target")
  assert.equal(reclaimOf("site/target", "target", new Set(["pom.xml"])), null)
  assert.equal(reclaimOf("Documents/Caches", "Caches", new Set()), null)
})

test("files are sorted into kinds by extension, then by the folder they're in", () => {
  const kind = (name: string, tag: Parameters<typeof kindOf>[1] = null) => KINDS[kindOf(name, tag)]
  assert.equal(kind("Docker.raw"), "vm images")
  assert.equal(kind("Screen Recording.mov"), "video")
  assert.equal(kind("IMG_0001.HEIC"), "photos")
  assert.equal(kind("index.ts"), "code + deps")
  assert.equal(kind("README", "code"), "code + deps")
  assert.equal(kind("blob", "cache"), "caches")
  assert.equal(kind("taxes.pdf"), "other")
})

test("a scan adds every file to each folder above it and keeps the largest by name", () => {
  const scan = createScan(
    lister({
      "/h": [dir("app"), dir("Movies"), file("notes.txt", 10)],
      "/h/app": [dir("node_modules"), file("index.ts", 100), file("Cargo.toml", 1)],
      "/h/app/node_modules": [dir("left-pad"), file("a.js", 1000)],
      "/h/app/node_modules/left-pad": [dir("node_modules"), file("index.js", 500)],
      "/h/app/node_modules/left-pad/node_modules": [file("b.js", 5)],
      "/h/Movies": [file("trip.mov", 9000), { name: "clips.mov", dir: false, bytes: 3000, mtime: 0, count: 30 }],
    }),
    "/h",
  )
  assert.equal(scan.progress(), 0)
  scan.step({ lists: 2 })
  assert.equal(scan.done, false)
  assert.equal(scan.at, "/h/Movies")
  scan.step({})
  assert.equal(scan.done, true)
  assert.equal(scan.progress(), 1)

  assert.equal(scan.root.bytes, 10 + 101 + 1000 + 500 + 5 + 9000 + 3000)
  assert.equal(scan.files, 7 + 30)
  const app = scan.root.children.find((child) => child.name === "app")
  assert.equal(app?.bytes, 1606)
  assert.equal(app?.done, true)
  // Bulk entries are counted but never listed by name.
  assert.deepEqual(
    scan.largest.slice(0, 3).map((item) => [item.name, item.top]),
    [["trip.mov", "Movies"], ["a.js", "app"], ["index.js", "app"]],
  )
  // Only the outermost node_modules counts, and everything in it is code.
  assert.deepEqual(scan.reclaimable.map((item) => item.path), ["/h/app/node_modules"])
  assert.equal(scan.root.kinds[KINDS.indexOf("code + deps")], 1606)
  assert.equal(scan.root.kinds[KINDS.indexOf("video")], 12000)
})

test("a folder that can't be read counts as empty", () => {
  const scan = createScan(lister({ "/h": [dir("locked"), file("a", 1)] }), "/h")
  scan.step({})
  assert.equal(scan.done, true)
  assert.equal(scan.root.bytes, 1)
})
