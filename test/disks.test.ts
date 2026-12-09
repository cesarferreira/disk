import assert from "node:assert/strict"
import { test } from "node:test"
import { createTestApp } from "tui"
import { createDemo } from "../demo.ts"
import { keys, pick, restart, use, view } from "../disk.ts"
import { parseBsdMounts, parseProcMounts, worthScanning } from "../disks.ts"

test("mounts are read from Linux and macOS, and only disks with your files are kept", () => {
  const linux = parseProcMounts(
    [
      "/dev/root / ext4 rw,relatime 0 0",
      "proc /proc proc rw 0 0",
      "tmpfs /run tmpfs rw 0 0",
      "/dev/sda15 /boot/efi vfat rw 0 0",
      "/dev/sdc /workspace xfs rw 0 0",
      "server:/share /home/me nfs4 rw 0 0",
      "/dev/sdd /mnt/My\\040Disk ext4 rw 0 0",
      "overlay /var/lib/docker/overlay2/x/merged overlay rw 0 0",
    ].join("\n"),
  )
  assert.deepEqual(
    worthScanning(linux).map((mount) => mount.path),
    ["/", "/workspace", "/home/me", "/mnt/My Disk"],
  )
  const mac = parseBsdMounts(
    [
      "/dev/disk3s1s1 on / (apfs, sealed, local, read-only, journaled)",
      "devfs on /dev (devfs, local, nobrowse)",
      "/dev/disk3s5 on /System/Volumes/Data (apfs, local, journaled, nobrowse)",
      "/dev/disk5s1 on /Volumes/Backup Drive (apfs, local, nodev, nosuid, journaled)",
    ].join("\n"),
  )
  assert.deepEqual(
    worthScanning(mac).map((mount) => [mount.path, mount.type]),
    [["/", "apfs"], ["/Volumes/Backup Drive", "apfs"]],
  )
})

test("the picker lists disks, scans the chosen one, and esc comes back to it", () => {
  const chosen: string[] = []
  const disk = (label: string, used: number) => ({ label, path: label, type: "ext4", total: 500e9, used, free: 500e9 - used })
  pick([disk("~", 52e9), disk("/workspace", 248e9)], (path) => {
    chosen.push(path)
    return createDemo()
  })
  const app = createTestApp({ columns: 130, rows: 40, fps: 30, view, keys })
  const frames = (ms: number) => {
    for (let at = 0; at < ms; at += 33) {
      app.advance(33)
    }
    return app.screen().join("\n")
  }
  const picker = frames(1000)
  assert.match(picker, /DISK {3}\/ {2}disks/)
  assert.match(picker, /■ \/workspace\s+ext4\s+[─╴]+\s+248 GB\s+252 GB\s+500 GB\s+50%/)
  assert.match(picker, /enter scan/)

  app.press("down")
  app.press("enter")
  assert.deepEqual(chosen, ["/workspace"])
  const scanning = frames(2000)
  assert.match(scanning, /● SCANNING/)
  assert.match(scanning, /esc disks/)

  app.press("escape")
  assert.match(frames(300), /DISK {3}\/ {2}disks/)

  // Leave the dashboard as the other tests expect it: the demo, no picker.
  pick([])
  use(createDemo())
  restart()
})
