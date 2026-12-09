// The disks the picker offers: your home folder first, then every mounted filesystem that holds
// files, without the kernel's own (proc, sysfs, tmpfs…) and the system's small boot partitions.

import { execFileSync } from "node:child_process"
import { readFileSync, statfsSync } from "node:fs"
import { homedir, platform } from "node:os"

interface Mount {
  device: string
  path: string
  type: string
}

interface DiskInfo {
  label: string
  path: string
  type: string
  // Bytes.
  total: number
  used: number
  free: number
}

const PSEUDO = new Set([
  "proc", "sysfs", "tmpfs", "devtmpfs", "devpts", "overlay", "squashfs", "cgroup", "cgroup2", "mqueue",
  "securityfs", "debugfs", "tracefs", "pstore", "bpf", "autofs", "hugetlbfs", "configfs", "fusectl",
  "efivarfs", "binfmt_misc", "nsfs", "ramfs", "rpc_pipefs", "devfs", "nullfs", "fdesc", "selinuxfs",
  "vfat", "msdos",
])
// Where the system keeps what isn't yours: boot partitions, snaps, containers, and on macOS the
// volumes behind the root one (your home folder is listed on its own).
const SYSTEM = ["/boot", "/snap", "/run", "/sys", "/proc", "/dev", "/var/lib/docker", "/var/snap", "/System/Volumes", "/private/var/vm"]

/** `/proc/self/mounts` lines: device, mount point, type; spaces in paths are written as \040. */
function parseProcMounts(text: string): Mount[] {
  const unescape = (value: string) => value.replace(/\\(\d{3})/g, (_, code: string) => String.fromCharCode(Number.parseInt(code, 8)))
  const mounts: Mount[] = []
  for (const line of text.split("\n")) {
    const [device, path, type] = line.split(" ")
    if (device && path && type) {
      mounts.push({ device: unescape(device), path: unescape(path), type })
    }
  }
  return mounts
}

/** macOS `mount` lines: "/dev/disk3s1 on /Volumes/Backup (apfs, local, journaled)". */
function parseBsdMounts(text: string): Mount[] {
  const mounts: Mount[] = []
  for (const line of text.split("\n")) {
    const match = /^(.+?) on (.+) \(([^,)]+)/.exec(line)
    if (match?.[1] && match[2] && match[3]) {
      mounts.push({ device: match[1], path: match[2], type: match[3] })
    }
  }
  return mounts
}

/** The mounts worth scanning: real filesystems outside the system's own places, each once. */
function worthScanning(mounts: readonly Mount[]) {
  const seen = new Set<string>()
  return mounts.filter((mount) => {
    const system = SYSTEM.some((place) => mount.path === place || mount.path.startsWith(`${place}/`))
    if (PSEUDO.has(mount.type) || system || seen.has(mount.path)) {
      return false
    }
    seen.add(mount.path)
    return true
  })
}

function readMounts(fallback: Mount[] = [{ device: "", path: "/", type: "" }]): Mount[] {
  try {
    if (platform() === "linux") {
      return parseProcMounts(readFileSync("/proc/self/mounts", "utf8"))
    }
    return parseBsdMounts(execFileSync("mount", [], { encoding: "utf8" }))
  } catch {
    return fallback
  }
}

function infoOf(label: string, path: string, type: string): DiskInfo | null {
  try {
    const stats = statfsSync(path)
    const total = stats.blocks * stats.bsize
    return { label, path, type, total, used: total - stats.bfree * stats.bsize, free: stats.bavail * stats.bsize }
  } catch {
    return null
  }
}

/** Your home folder, then the other disks, largest first. A home folder that is a mount isn't listed twice. */
function listDisks(home = homedir(), mounts: readonly Mount[] = readMounts()): DiskInfo[] {
  const usable = worthScanning(mounts)
  const own = usable.find((mount) => mount.path === home)
  const disks: DiskInfo[] = []
  const first = infoOf("~", home, own?.type ?? usable.find((mount) => mount.path === "/")?.type ?? "")
  if (first) {
    disks.push(first)
  }
  const rest: DiskInfo[] = []
  for (const mount of usable) {
    if (mount.path === home) {
      continue
    }
    const info = infoOf(mount.path, mount.path, mount.type)
    if (info && info.total > 0) {
      rest.push(info)
    }
  }
  rest.sort((left, right) => right.total - left.total)
  return [...disks, ...rest]
}

export { type DiskInfo, listDisks, type Mount, parseBsdMounts, parseProcMounts, readMounts, worthScanning }
