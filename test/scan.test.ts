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

test("deleting a subtree refills the largest files from entries outside the reserve", () => {
  const scan = createScan(null, "/h")
  scan.apply("/h", [dir("remove"), dir("keep")])
  scan.apply("/h/remove", Array.from({ length: 450 }, (_, i) => file(i + ".bin", 1000 + i)))
  scan.apply("/h/keep", Array.from({ length: 240 }, (_, i) => file(i + ".mov", 1 + i)))
  const removed = scan.root.children.find((folder) => folder.name === "remove")!
  scan.removeFolder(removed)
  assert.equal(scan.files, 240)
  assert.equal(scan.root.bytes, (240 * 241) / 2)
  assert.equal(scan.root.kinds[KINDS.indexOf("video")], scan.root.bytes)
  assert.equal(scan.largest.length, 200)
  assert.equal(scan.largest[0]?.path, "/h/keep/239.mov")
  assert.equal(scan.largest[199]?.path, "/h/keep/40.mov")

  scan.removeFile(scan.largest[0]!)
  assert.equal(scan.files, 239)
  assert.equal(scan.root.bytes, (239 * 240) / 2)
  assert.equal(scan.root.children[0]?.bytes, scan.root.bytes)
  assert.equal(scan.largest.length, 200)
  assert.equal(scan.largest[199]?.path, "/h/keep/39.mov")
  assert.equal(scan.lists, 3)
})

test("deletion transfers hard-link totals and ignores late listings from a removed subtree", () => {
  const scan = createScan(null, "/h")
  const linked = (name: string): Entry => ({ ...file(name, 100), link: "1:2" })
  scan.apply("/h", [dir("node_modules"), dir("keep")])
  scan.apply("/h/node_modules", [linked("asset.js"), file("remove.js", 40), dir("pending")])
  scan.apply("/h/keep", [linked("asset.mov"), linked("asset.heic")])
  const folder = scan.root.children.find((item) => item.name === "node_modules")!
  assert.equal(scan.done, false)
  assert.equal(scan.files, 2)
  assert.equal(scan.reclaimable.length, 1)

  scan.removeFolder(folder)
  assert.equal(scan.apply("/h/node_modules/pending", [file("late.js", 50)]), false)
  assert.equal(scan.done, true)
  assert.equal(scan.files, 1)
  assert.equal(scan.root.bytes, 100)
  assert.deepEqual(scan.reclaimable, [])
  assert.deepEqual(scan.largest.map((item) => item.path), ["/h/keep/asset.mov"])
  assert.equal(scan.root.kinds[KINDS.indexOf("video")], 100)
  assert.equal(scan.root.kinds[KINDS.indexOf("code + deps")], 0)

  scan.removeFile(scan.largest[0]!)
  assert.equal(scan.files, 1)
  assert.deepEqual(scan.largest.map((item) => item.path), ["/h/keep/asset.heic"])
  assert.equal(scan.root.kinds[KINDS.indexOf("video")], 0)
  assert.equal(scan.root.kinds[KINDS.indexOf("photos")], 100)

  scan.removeFile(scan.largest[0]!)
  assert.equal(scan.files, 0)
  assert.equal(scan.root.bytes, 0)
  assert.deepEqual(scan.largest, [])
})

test("deleting a Cargo manifest updates reclaimable folders and file kinds in place", () => {
  const scan = createScan(null, "/h")
  scan.apply("/h", [file("Cargo.toml", 1), dir("target")])
  scan.apply("/h/target", [file("artifact", 100), dir("node_modules")])
  scan.apply("/h/target/node_modules", [file("package", 50)])
  assert.deepEqual(scan.reclaimable.map((item) => item.name), ["target"])
  assert.equal(scan.root.kinds[KINDS.indexOf("code + deps")], 151)

  scan.removeFile(scan.largest.find((file) => file.name === "Cargo.toml")!)
  assert.deepEqual(scan.reclaimable.map((item) => item.name), ["node_modules"])
  assert.equal(scan.root.kinds[KINDS.indexOf("code + deps")], 50)
  assert.equal(scan.root.kinds[KINDS.indexOf("other")], 100)
  assert.equal(scan.lists, 3)
})
