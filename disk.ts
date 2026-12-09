#!/usr/bin/env node
import {
  center,
  createSpring,
  drawBox,
  type Frame,
  inset,
  type Key,
  matchesShortcut,
  paint,
  type Rect,
  runApp,
  type Spring,
  split,
  text,
  truncate,
  widthOf,
  wrap,
} from "tui"
import { createDemo } from "./demo.ts"
import { type DiskInfo, listDisks } from "./disks.ts"
import { createLive, prepareDelete } from "./live.ts"
import { type FileInfo, type Folder, KINDS, relOf } from "./scan.ts"
import type { Hex, Source } from "./source.ts"

const BG = "#0b0f10"
const FG = "#d5d9d6"
const MUTED = "#7b8486"
const DIM = "#454d4f"
const RULE = "#1d2426"
const BORDER = "#262e30"
const SELECTED = "#141c1e"
const FREE = "#141a1c"
const GREEN = "#6fcf8f"
const BLUE = "#6b9ee8"
const RED = "#e58b84"

// Folders by rank: green for the largest, then teal, blue and grey.
const PALETTE: readonly Hex[] = [
  "#6fcf8f",
  "#5bb088",
  "#4f9775",
  "#4f8a8f",
  "#5a7fb0",
  "#6a73a0",
  "#6b7078",
  "#5d636b",
  "#50565e",
  "#454b52",
]
const REST: Hex = "#3a4046"
const KIND_COLORS: readonly Hex[] = ["#5fc28f", "#4f93a8", "#5a7fb0", "#6a73a0", "#646a8a", "#5d636b"]
const EIGHTHS = ["", "▏", "▎", "▍", "▌", "▋", "▊", "▉"]
const DAY = 86_400_000
// Rows the reclaimable and by-kind sections take under the lists, with their headings.
const BOTTOM = 7

/** A row of the folder list: a folder, or what's left over shown together. */
interface Row {
  key: string
  name: string
  bytes: number
  files: number
  color: Hex
  folder: Folder | null
}

let source: Source = createDemo()
// The folders opened so far: the scan root first, the one shown last.
let trail: Folder[] = []
let selected = ""
// Until a key moves the selection, it stays on the largest folder while the scan reorders them.
let chose = false
let order: Row[] = []
let files: FileInfo[] = []
let fileFocus = false
let selectedFile = ""
let canSelectFolder = false
let deletion: { path: string; directory: boolean; remove: () => Promise<void> } | null = null
let deleting = false
let deleteError = ""
let canConfirm = false
let started = -1
let startedWall = Date.now()
// Seconds the scan took, once it's done.
let tookSeconds = -1
const bars = new Map<string, Spring>()
const ranks = new Map<string, Spring>()
const selectionRow = createSpring(0, { stiffness: 300, damping: 28 })
const progress = createSpring(0, { stiffness: 120, damping: 20 })

// The disk picker: the disks to choose from (none when a path or --demo was given), whether it is
// showing, which disk is selected, and how a chosen disk is scanned.
let disks: DiskInfo[] = []
let picking = false
let pickedRow = 0
let scanOf: (path: string) => Source = createLive
const pickedSpring = createSpring(0, { stiffness: 300, damping: 28 })

function use(next: Source) {
  source = next
  restart()
}

function restart() {
  if (started >= 0) {
    source.restart()
  }
  started = -1
  trail = []
  selected = ""
  chose = false
  files = []
  fileFocus = false
  selectedFile = ""
  deletion = null
  deleteError = ""
  tookSeconds = -1
  bars.clear()
  ranks.clear()
  progress.set(0)
}

/** Opens on the disk picker; `make` scans the disk chosen. */
function pick(list: DiskInfo[], make: (path: string) => Source = createLive) {
  disks = list
  scanOf = make
  picking = list.length > 0
  pickedRow = 0
  pickedSpring.set(0)
}

function current() {
  return trail[trail.length - 1] ?? source.scan.root
}

function keyed<T>(map: Map<string, T>, name: string, make: () => T) {
  let item = map.get(name)
  if (!item) {
    item = make()
    map.set(name, item)
  }
  return item
}

// Formatting

/** Bytes as a number and its unit, base 1000 like Finder: "129" "GB", "83.9" "GB", "594" "MB". */
function sizeParts(bytes: number): [string, string] {
  const units = ["B", "KB", "MB", "GB", "TB", "PB"]
  let value = Math.max(0, bytes)
  let unit = 0
  while (value >= 999.5 && unit < units.length - 1) {
    value /= 1000
    unit++
  }
  const digits = unit === 0 || value >= 99.95 ? 0 : 1
  return [value.toFixed(digits), units[unit] ?? "B"]
}

function size(bytes: number) {
  const [value, unit] = sizeParts(bytes)
  return `${value} ${unit}`
}

function count(value: number) {
  return Math.round(value).toLocaleString("en-US")
}

function age(mtime: number, now: number) {
  const days = Math.floor((now - mtime) / DAY)
  if (days <= 0) {
    return "today"
  }
  return days >= 365 ? `${Math.floor(days / 365)} y` : `${days} d`
}

function percent(part: number, whole: number) {
  return `${Math.round((part / Math.max(1, whole)) * 100)}%`
}

/** A name cut in the middle to fit, keeping its end: "Screen Rec…18.42.17.mov". */
function middle(name: string, columns: number) {
  if (widthOf(name) <= columns) {
    return name
  }
  if (columns <= 1) {
    return "…"
  }
  const head = Math.ceil((columns - 1) * 0.45)
  const tail = columns - 1 - head
  return `${name.slice(0, head)}…${name.slice(name.length - tail)}`
}

function clock(wall: number) {
  const date = new Date(wall)
  const two = (value: number) => String(value).padStart(2, "0")
  return `${two(date.getHours())}:${two(date.getMinutes())}:${two(date.getSeconds())}`
}

/** The folder as the header shows it: "~", "~/Library/Caches". */
function labelOf(folder: Folder) {
  const rel = relOf(source.scan.root, folder)
  return rel ? `${source.label.replace(/\/$/, "")}/${rel}` : source.label
}

function pathLabel(path: string) {
  const root = source.scan.root.path
  if (path === root) {
    return source.label
  }
  return `${source.label.replace(/\/$/, "")}/${path.slice(root.length).replace(/^\//, "")}`
}

// Drawing helpers: every text carries the background it sits on.

function put(frame: Frame, x: number, y: number, value: string, fg: Hex, bg: Hex = BG, bold = false) {
  return text(frame, x, y, value, { fg, bg, bold })
}

function putRight(frame: Frame, end: number, y: number, value: string, fg: Hex, bg: Hex = BG) {
  return put(frame, end - widthOf(value), y, value, fg, bg)
}

function rule(frame: Frame, x: number, y: number, columns: number, color: Hex = RULE) {
  if (columns > 0) {
    put(frame, x, y, "─".repeat(columns), color)
  }
}

/** A thin bar: `fraction` of `columns` lit in `color` over a dim rule. */
function meter(frame: Frame, x: number, y: number, columns: number, fraction: number, color: Hex, bg: Hex = BG) {
  if (columns <= 0) {
    return
  }
  const filled = Math.max(0, Math.min(columns, fraction * columns))
  const whole = Math.floor(filled)
  const half = filled - whole >= 0.5 ? "╴" : ""
  put(frame, x, y, "─".repeat(columns), RULE, bg)
  if (whole > 0 || half) {
    put(frame, x, y, "─".repeat(whole) + half, color, bg)
  }
}

function box(frame: Frame, area: Rect, title: string) {
  return drawBox(frame.cells, area, {
    border: "single",
    style: frame.styles.style({ fg: BORDER, bg: BG }),
    title,
    titleStyle: frame.styles.style({ fg: MUTED, bg: BG }),
  })
}

// The model

/** The folder's subfolders, largest first, in at most `room` rows; the rest shown together. */
function rank(folder: Folder, room: number): Row[] {
  const children = [...folder.children].sort((left, right) => right.bytes - left.bytes)
  let held = 0
  for (const child of children) {
    held += child.bytes
  }
  const loose = Math.max(0, folder.bytes - held)
  const extra = loose > 0 ? 1 : 0
  const fits = children.length + extra <= room ? children.length : Math.max(1, room - 1 - extra)
  const rows: Row[] = children.slice(0, fits).map((child, index): Row => ({
    key: child.path,
    name: child.name,
    bytes: child.bytes,
    files: child.files,
    color: PALETTE[index] ?? REST,
    folder: child,
  }))
  const rest = children.slice(fits)
  if (rest.length > 0) {
    let bytes = 0
    let files = 0
    for (const child of rest) {
      bytes += child.bytes
      files += child.files
    }
    rows.push({ key: `${folder.path}\0rest`, name: `${rest.length} more`, bytes, files, color: REST, folder: null })
  }
  if (loose > 0) {
    let files = folder.files
    for (const child of children) {
      files -= child.files
    }
    rows.push({ key: `${folder.path}\0files`, name: "files here", bytes: loose, files, color: REST, folder: null })
  }
  return rows
}

/** The reclaimable folders inside `folder`, by what they are, largest first. */
function reclaimableIn(folder: Folder) {
  const prefix = folder.path.endsWith("/") ? folder.path : `${folder.path}/`
  const groups = new Map<string, { bytes: number; count: number }>()
  for (const item of source.scan.reclaimable) {
    if (item.reclaim === null) {
      continue
    }
    // Inside a reclaimable folder, all of what's shown is.
    const bytes = isInside(folder, item) ? folder.bytes : item.path.startsWith(prefix) ? item.bytes : 0
    if (bytes === 0) {
      continue
    }
    const group = groups.get(item.reclaim) ?? { bytes: 0, count: 0 }
    group.bytes += bytes
    group.count += 1
    groups.set(item.reclaim, group)
  }
  return [...groups.entries()]
    .map(([name, group]) => ({ name, ...group }))
    // Under a megabyte isn't worth a row.
    .filter((group) => group.bytes >= 1e6)
    .sort((left, right) => right.bytes - left.bytes)
}

/** Whether `folder` is inside `item`: then all of `folder` is reclaimable as `item` is. */
function isInside(folder: Folder, item: Folder) {
  for (let at: Folder | null = folder; at; at = at.parent) {
    if (at === item) {
      return true
    }
  }
  return false
}

function largestIn(folder: Folder, room: number) {
  const prefix = folder.path.endsWith("/") ? folder.path : `${folder.path}/`
  const found: FileInfo[] = []
  for (const file of source.scan.largest) {
    if (found.length >= room) {
      break
    }
    if (file.path.startsWith(prefix)) {
      found.push(file)
    }
  }
  return found
}

/** The color of the row a file is under, or REST when it's directly in the folder shown. */
function colorOfFile(folder: Folder, file: FileInfo) {
  const prefix = folder.path.endsWith("/") ? folder.path : `${folder.path}/`
  const rest = file.path.slice(prefix.length)
  const slash = rest.indexOf("/")
  if (slash < 0) {
    return REST
  }
  const name = rest.slice(0, slash)
  return order.find((row) => row.folder?.name === name)?.color ?? REST
}

function scale(folder: Folder) {
  return trail.length <= 1 ? Math.max(folder.bytes, source.disk().total) : folder.bytes
}

// Sections

function drawHeader(frame: Frame, area: Rect, folder: Folder) {
  const x = put(frame, area.x, area.y, "DISK", FG, BG, true)
  put(frame, x + 3, area.y, `/  ${labelOf(folder)}`, MUTED)
  const done = source.scan.done
  const label = done ? "DONE" : "SCANNING"
  const color = done ? GREEN : BLUE
  const pulse = done ? 1 : 0.55 + 0.45 * Math.sin(frame.time / 260)
  const end = area.x + area.columns
  put(frame, end - widthOf(label), area.y, label, color)
  put(frame, end - widthOf(label) - 2, area.y, "●", pulse > 0.75 ? color : DIM)
}

function drawStats(frame: Frame, area: Rect, folder: Folder) {
  const cells = split(area, "columns", [-1, -1, -1, -1], 3)
  const disk = source.disk()
  const [used, usedUnit] = sizeParts(folder.bytes)
  const [free, freeUnit] = sizeParts(disk.free)
  const [total] = sizeParts(disk.total)
  const top = order.find((row) => row.folder)
  const stats: [string, [string, Hex][]][] = [
    ["USED HERE", [[used, FG], [` ${usedUnit} in ${labelOf(folder)}`, MUTED]]],
    ["FREE", [[free, FG], [` ${freeUnit} of ${total}`, MUTED]]],
    ["FILES", [[count(folder.files), FG], [source.scan.done ? " found" : " scanned", MUTED]]],
    ["LARGEST FOLDER", top ? [[top.name, FG], [` ${percent(top.bytes, folder.bytes)} of used`, MUTED]] : [["—", DIM]]],
  ]
  stats.forEach(([label, parts], index) => {
    const cell = cells[index]
    if (!cell) {
      return
    }
    if (index > 0) {
      put(frame, cell.x - 2, cell.y, "│", RULE)
      put(frame, cell.x - 2, cell.y + 1, "│", RULE)
    }
    put(frame, cell.x, cell.y, label, MUTED)
    let x = cell.x
    for (const [value, color] of parts) {
      x = text(frame, x, cell.y + 1, value, { fg: color, bg: BG }, cell)
    }
  })
}

/** What's being scanned, and how far along the scan is. */
function drawProgress(frame: Frame, area: Rect) {
  const scan = source.scan
  const end = area.x + area.columns
  const done = scan.done
  put(frame, area.x, area.y, done ? "SCANNED" : "SCANNING", done ? GREEN : BLUE)
  const lineX = area.x + Math.round(area.columns * 0.4)
  const pathX = area.x + 12
  const detail = done
    ? `${count(scan.files)} files in ${Math.max(0, tookSeconds).toFixed(1)} s`
    : truncate(pathLabel(scan.at), Math.max(4, lineX - pathX - 2))
  put(frame, pathX, area.y, detail, done ? MUTED : FG)

  progress.to(scan.progress())
  const fraction = Math.max(0, Math.min(1, progress.update(frame)))
  const label = `${Math.floor(fraction * 100)}%`
  const columns = end - 6 - lineX
  if (columns > 4) {
    const lit = Math.round(fraction * columns)
    put(frame, lineX, area.y, "─".repeat(columns), RULE)
    if (lit > 0) {
      put(frame, lineX, area.y, "─".repeat(lit), BLUE)
      if (!done) {
        put(frame, lineX + lit - 1, area.y, "─", FG)
      }
    }
  }
  putRight(frame, end, area.y, label, MUTED)
}

/** The disk (or the folder, once you open one) as one bar of folders, then what's left. */
function drawStack(frame: Frame, bar: Rect, axis: Rect, folder: Folder) {
  const whole = Math.max(1, scale(folder))
  const ends: number[] = []
  const colors: Hex[] = []
  let at = 0
  for (const row of order) {
    at += (Math.max(0, bars.get(row.key)?.value ?? 0) / whole) * bar.columns
    ends.push(at)
    colors.push(row.color)
  }
  const colorAt = (position: number) => {
    for (let index = 0; index < ends.length; index++) {
      if (position < (ends[index] ?? 0)) {
        return colors[index] ?? FREE
      }
    }
    return FREE
  }
  for (let column = 0; column < bar.columns; column++) {
    const left = colorAt(column)
    const right = colorAt(column + 0.999)
    let glyph = " "
    if (left !== right) {
      let edge = 1
      for (const end of ends) {
        if (end > column && end < column + 1) {
          edge = end - column
          break
        }
      }
      glyph = EIGHTHS[Math.round(edge * 8)] ?? " "
    }
    for (let row = 0; row < bar.rows; row++) {
      if (glyph === " " || glyph === "") {
        const dotted = left === FREE && row === bar.rows - 1 && column % 2 === 1
        put(frame, bar.x + column, bar.y + row, dotted ? "." : " ", DIM, left)
      } else {
        put(frame, bar.x + column, bar.y + row, glyph, left, right)
      }
    }
  }
  put(frame, axis.x, axis.y, "0", DIM)
  putRight(frame, axis.x + axis.columns, axis.y, size(whole), MUTED)
}

function drawFolders(frame: Frame, area: Rect, folder: Folder, bottom: number) {
  const inner = inset(box(frame, area, "FOLDERS BY SIZE"), [1, 2])
  if (inner.rows < 3 || inner.columns < 40) {
    return
  }
  const end = inner.x + inner.columns
  const nameX = inner.x + 2
  const filesEnd = end
  const wide = inner.columns >= 60
  const shareEnd = wide ? end - 16 : end - 12
  const sizeEnd = shareEnd - 7
  const barX = nameX + Math.min(26, Math.max(14, Math.round(inner.columns * 0.3)))
  const barColumns = sizeEnd - 10 - barX
  const nameColumns = barX - nameX - 2

  put(frame, nameX, inner.y, "FOLDER", MUTED)
  putRight(frame, sizeEnd, inner.y, "SIZE", MUTED)
  putRight(frame, shareEnd, inner.y, "SHARE", MUTED)
  putRight(frame, filesEnd, inner.y, "FILES", MUTED)
  rule(frame, inner.x, inner.y + 1, inner.columns)

  const listY = inner.y + 2
  const listRows = Math.max(0, inner.rows - 2 - bottom)
  const at = fileFocus ? -1 : order.findIndex((row) => row.key === selected)
  let top = 1
  for (const row of order) {
    top = Math.max(top, bars.get(row.key)?.value ?? 0)
  }
  const selectedY = Math.round(selectionRow.update(frame))
  if (at >= 0 && selectedY >= 0 && selectedY < listRows) {
    paint(frame, { x: inner.x - 1, y: listY + selectedY, columns: inner.columns + 2, rows: 1 }, { bg: SELECTED })
    put(frame, inner.x - 1, listY + selectedY, "▎", GREEN, SELECTED)
  }
  if (order.length === 0) {
    put(frame, nameX, listY, source.scan.done ? "no folders here" : "looking…", DIM)
  }
  order.forEach((row, position) => {
    const y = Math.round(ranks.get(row.key)?.update(frame) ?? position)
    if (y < 0 || y >= listRows) {
      return
    }
    const bg = y === selectedY && at >= 0 ? SELECTED : BG
    const value = Math.max(0, bars.get(row.key)?.value ?? 0)
    const group = row.folder === null
    put(frame, inner.x, listY + y, "■", row.color, bg)
    put(frame, nameX, listY + y, truncate(row.name, nameColumns), group ? MUTED : FG, bg, at === position)
    meter(frame, barX, listY + y, barColumns, value / top, group ? DIM : row.color, bg)
    if (row.folder && !row.folder.listed) {
      // Not reached yet: nothing to say about it.
      putRight(frame, sizeEnd, listY + y, "…", DIM, bg)
      return
    }
    putRight(frame, sizeEnd, listY + y, size(row.bytes), FG, bg)
    putRight(frame, shareEnd, listY + y, percent(row.bytes, folder.bytes), MUTED, bg)
    putRight(frame, filesEnd, listY + y, count(row.files), MUTED, bg)
  })

  if (bottom === 0) {
    return
  }
  const by = inner.y + inner.rows - bottom
  rule(frame, inner.x, by, inner.columns)
  const groups = reclaimableIn(folder)
  let total = 0
  for (const group of groups) {
    total += group.bytes
  }
  let x = put(frame, inner.x, by + 1, "RECLAIMABLE", MUTED)
  if (groups.length === 0) {
    put(frame, x + 3, by + 1, source.scan.done ? "nothing that rebuilds on its own" : "looking…", DIM)
    return
  }
  x = put(frame, x + 3, by + 1, `~${size(total)}`, GREEN)
  if (wide) {
    put(frame, x + 6, by + 1, "rebuilds on its own", MUTED)
  }
  const itemEnd = shareEnd
  const itemBarX = nameX + Math.max(28, barX - nameX)
  const itemBarColumns = itemEnd - 10 - itemBarX
  const most = groups[0]?.bytes ?? 1
  groups.slice(0, bottom - 2).forEach((group, index) => {
    const y = by + 2 + index
    const name = group.count > 1 ? `${group.name} · ${group.count} ${group.name === "node_modules" ? "repos" : "folders"}` : group.name
    put(frame, nameX, y, truncate(name, itemBarX - nameX - 2), FG)
    meter(frame, itemBarX, y, itemBarColumns, group.bytes / most, PALETTE[Math.min(3, index + 1)] ?? GREEN)
    putRight(frame, itemEnd, y, size(group.bytes), FG)
  })
}

function drawFiles(frame: Frame, area: Rect, folder: Folder, bottom: number) {
  const inner = inset(box(frame, area, "LARGEST FILES"), [1, 2])
  if (inner.rows < 3 || inner.columns < 24) {
    return
  }
  const end = inner.x + inner.columns
  const ageEnd = end
  const sizeEnd = end - 8
  const nameX = inner.x + 2
  put(frame, nameX, inner.y, "FILE", MUTED)
  putRight(frame, sizeEnd, inner.y, "SIZE", MUTED)
  putRight(frame, ageEnd, inner.y, "AGE", MUTED)
  rule(frame, inner.x, inner.y + 1, inner.columns)
  if (files.length === 0) {
    put(frame, nameX, inner.y + 2, source.scan.done ? "no files here" : "looking…", DIM)
  }
  const now = source.now()
  files.forEach((file, index) => {
    const y = inner.y + 2 + index
    const active = fileFocus && file.path === selectedFile
    const bg = active ? SELECTED : BG
    if (active) {
      paint(frame, { x: inner.x - 1, y, columns: inner.columns + 2, rows: 1 }, { bg })
      put(frame, inner.x - 1, y, "▎", BLUE, bg)
    }
    put(frame, inner.x, y, "■", colorOfFile(folder, file), bg)
    put(frame, nameX, y, middle(file.name, sizeEnd - 9 - nameX), FG, bg, active)
    putRight(frame, sizeEnd, y, size(file.bytes), FG, bg)
    const when = age(file.mtime, now)
    putRight(frame, ageEnd, y, when, MUTED, bg)
  })

  if (bottom === 0) {
    return
  }
  const by = inner.y + inner.rows - bottom
  rule(frame, inner.x, by, inner.columns)
  put(frame, inner.x, by + 1, "BY KIND", MUTED)
  const total = Math.max(1, folder.bytes)
  const barX = inner.x + 14
  const barColumns = end - 6 - barX
  KINDS.slice(0, bottom - 1).forEach((kind, index) => {
    const y = by + 2 + index
    const share = (folder.kinds[index] ?? 0) / total
    put(frame, inner.x, y, kind, MUTED)
    meter(frame, barX, y, barColumns, share, KIND_COLORS[index] ?? MUTED)
    putRight(frame, end, y, `${Math.round(share * 100)}%`, FG)
  })
}

/** The picker: every disk with how full it is. */
function drawDisks(frame: Frame, page: Rect, time: number) {
  const gap = page.rows >= 24 ? 1 : 0
  const [header, line, , stats, , panel, , footer] = split(page, "rows", [1, 1, gap, 2, gap, -1, gap, 1])
  if (!header || !line || !stats || !panel || !footer) {
    return
  }
  const x = put(frame, header.x, header.y, "DISK", FG, BG, true)
  put(frame, x + 3, header.y, "/  disks", MUTED)
  rule(frame, line.x, line.y, line.columns)

  let used = 0
  let free = 0
  for (const disk of disks) {
    used += disk.used
    free += disk.free
  }
  const fullest = [...disks].sort((left, right) => right.used / Math.max(1, right.total) - left.used / Math.max(1, left.total))[0]
  const cells = split(stats, "columns", [-1, -1, -1, -1], 3)
  const items: [string, [string, Hex][]][] = [
    ["DISKS", [[String(disks.length), FG], [" mounted", MUTED]]],
    ["USED", [[size(used), FG], [" in all", MUTED]]],
    ["FREE", [[size(free), FG], [" in all", MUTED]]],
    ["FULLEST", fullest ? [[fullest.label, FG], [` ${percent(fullest.used, fullest.total)} full`, MUTED]] : [["—", DIM]]],
  ]
  items.forEach(([label, parts], index) => {
    const cell = cells[index]
    if (!cell) {
      return
    }
    if (index > 0) {
      put(frame, cell.x - 2, cell.y, "│", RULE)
      put(frame, cell.x - 2, cell.y + 1, "│", RULE)
    }
    put(frame, cell.x, cell.y, label, MUTED)
    let at = cell.x
    for (const [value, color] of parts) {
      at = text(frame, at, cell.y + 1, value, { fg: color, bg: BG }, cell)
    }
  })

  const inner = inset(box(frame, panel, "DISKS"), [1, 2])
  if (inner.rows < 3 || inner.columns < 40) {
    return
  }
  const end = inner.x + inner.columns
  const nameX = inner.x + 2
  const fullEnd = end
  const sizeEnd = end - 8
  const freeEnd = sizeEnd - 11
  const usedEnd = freeEnd - 11
  const typeX = nameX + Math.min(28, Math.max(14, Math.round(inner.columns * 0.25)))
  const barX = typeX + 8
  const barColumns = usedEnd - 10 - barX
  put(frame, nameX, inner.y, "DISK", MUTED)
  put(frame, typeX, inner.y, "TYPE", MUTED)
  putRight(frame, usedEnd, inner.y, "USED", MUTED)
  putRight(frame, freeEnd, inner.y, "FREE", MUTED)
  putRight(frame, sizeEnd, inner.y, "SIZE", MUTED)
  putRight(frame, fullEnd, inner.y, "FULL", MUTED)
  rule(frame, inner.x, inner.y + 1, inner.columns)
  const listY = inner.y + 2
  const rows = Math.max(0, inner.rows - 2)
  pickedSpring.to(pickedRow)
  const selectedY = Math.round(pickedSpring.update(frame))
  // The used bars fill in over the first second.
  const reveal = Math.min(1, time / 0.8)
  disks.slice(0, rows).forEach((disk, index) => {
    const y = listY + index
    const bg = index === selectedY ? SELECTED : BG
    if (index === selectedY) {
      paint(frame, { x: inner.x - 1, y, columns: inner.columns + 2, rows: 1 }, { bg: SELECTED })
      put(frame, inner.x - 1, y, "▎", GREEN, SELECTED)
    }
    const color = PALETTE[Math.min(PALETTE.length - 1, index * 2)] ?? REST
    const share = disk.used / Math.max(1, disk.total)
    put(frame, inner.x, y, "■", color, bg)
    put(frame, nameX, y, truncate(disk.label, typeX - nameX - 2), FG, bg, index === pickedRow)
    put(frame, typeX, y, truncate(disk.type, 7), MUTED, bg)
    meter(frame, barX, y, barColumns, share * reveal, share >= 0.9 ? "#e0675f" : share >= 0.75 ? "#d9c86a" : color, bg)
    putRight(frame, usedEnd, y, size(disk.used), FG, bg)
    putRight(frame, freeEnd, y, size(disk.free), FG, bg)
    putRight(frame, sizeEnd, y, size(disk.total), MUTED, bg)
    putRight(frame, fullEnd, y, `${Math.round(share * 100)}%`, MUTED, bg)
  })
  drawFooter(frame, footer, time)
}

function drawFooter(frame: Frame, area: Rect, time: number) {
  const hints = picking
    ? [
        ["↑↓", "select"],
        ["enter", "scan"],
        ["q", "quit"],
      ]
    : [
        ["↑↓", "select"],
        ["tab", fileFocus ? "folders" : "files"],
        ...(fileFocus ? [] : [["enter", "open"]]),
        ...(source.live ? [["d", "delete"]] : []),
        ["esc", trail.length <= 1 && disks.length > 0 ? "disks" : "back"],
        ["r", "restart"],
        ["q", "quit"],
      ]
  let x = area.x
  const gap = area.columns >= 90 ? 4 : 2
  for (const [keys, label] of hints) {
    x = put(frame, x, area.y, keys ?? "", keys === "d" ? RED : BLUE, BG, true)
    x = put(frame, x + 1, area.y, label ?? "", MUTED) + gap
  }
  if (x + 8 <= area.x + area.columns) {
    putRight(frame, area.x + area.columns, area.y, clock(startedWall + time * 1000), MUTED)
  }
}

function drawDeletion(frame: Frame) {
  const detail = deletion ? JSON.stringify(deletion.path) : deleteError
  const escaped = detail.replace(/[\u0000-\u001f\u007f-\u009f\u202a-\u202e\u2066-\u2069]/g,
    (char) => `\\u${char.charCodeAt(0).toString(16).padStart(4, "0")}`)
  const columns = Math.min(Math.max(52, widthOf(escaped) + 6), 96, frame.rect.columns - 4)
  const lines = wrap(escaped, columns - 6)
  const promptRows = deletion ? 1 : 0
  const rows = lines.length + 5 + promptRows
  const area = center(frame.rect, columns, rows)
  const inner = inset(box(frame, area, deletion ? "PERMANENT DELETE" : "DELETE FAILED"), [1, 2])
  const prompt = deleting ? "Deleting…" : deletion?.directory ? "Delete folder and its contents?" : "Delete this file?"
  if (deletion) {
    put(frame, inner.x, inner.y, truncate(prompt, inner.columns), RED, BG, true)
  }
  lines.slice(0, Math.max(0, inner.rows - 1 - promptRows)).forEach((line, index) => {
    put(frame, inner.x, inner.y + promptRows + index, line, FG)
  })
  canConfirm = !!deletion && !deleting && area.rows === rows && inner.columns >= 33
  if (inner.rows > 1 && !deleting) {
    const y = inner.y + inner.rows - 1
    const x = canConfirm ? put(frame, inner.x, y, "y delete    ", RED, BG, true) : inner.x
    const hint = deleteError ? "esc dismiss" : canConfirm ? "n / esc cancel" : "esc cancel · resize to confirm"
    put(frame, x, y, truncate(hint, inner.x + inner.columns - x), BLUE)
  }
}

function view(frame: Frame) {
  if (started < 0) {
    started = frame.time
    startedWall = Date.now()
  }
  const time = (frame.time - started) / 1000
  canConfirm = false
  canSelectFolder = false
  paint(frame, frame.rect, { bg: BG })
  if (deletion || deleteError) {
    drawDeletion(frame)
    return
  }
  if (picking) {
    drawDisks(frame, inset(frame.rect, [1, 3]), time)
    return
  }
  source.tick(time)
  if (source.scan.done && tookSeconds < 0) {
    tookSeconds = time
  }
  if (trail.length === 0) {
    trail = [source.scan.root]
  }
  const folder = current()

  const page = inset(frame.rect, [1, 3])
  // Short terminals lose the gaps between sections, the one between the stats and the scan last:
  // without it the scan line reads as part of the stats.
  const gap = page.rows >= 34 ? 1 : 0
  const [header, line, , stats, , scanning, bar, axis, , panels, , footer] = split(page, "rows", [
    1,
    1,
    gap,
    2,
    page.rows >= 20 ? 1 : 0,
    1,
    page.rows >= 26 ? 2 : 1,
    1,
    gap,
    -1,
    gap,
    1,
  ])
  if (!header || !line || !stats || !scanning || !bar || !axis || !panels || !footer) {
    files = []
    return
  }
  // Borders and padding take four rows of the panel; the heading and its rule two more.
  const inside = panels.rows - 6
  const bottom = inside >= BOTTOM + 4 ? BOTTOM : 0
  const wide = panels.columns >= 110
  canSelectFolder = !fileFocus && panels.columns >= 46 && inside > bottom
  files = wide || (fileFocus && panels.columns >= 28) ? largestIn(folder, inside - bottom) : []
  if (!files.some((file) => file.path === selectedFile)) {
    selectedFile = files[0]?.path ?? ""
  }
  order = rank(folder, Math.max(1, inside - bottom))
  if (!chose || !order.some((row) => row.key === selected)) {
    selected = order[0]?.key ?? ""
  }
  order.forEach((row, position) => {
    const slide = keyed(ranks, row.key, () => createSpring(position, { stiffness: 260, damping: 26 }))
    slide.to(position)
    if (row.key === selected) {
      selectionRow.to(position)
    }
    const value = keyed(bars, row.key, () => createSpring(0, { stiffness: 150, damping: 17 }))
    value.to(row.bytes)
    value.update(frame)
  })

  drawHeader(frame, header, folder)
  rule(frame, line.x, line.y, line.columns)
  drawStats(frame, stats, folder)
  drawProgress(frame, scanning)
  drawStack(frame, bar, axis, folder)
  if (wide) {
    const [left, right] = split(panels, "columns", [-16, -10], 2)
    if (left && right) {
      drawFolders(frame, left, folder, bottom)
      drawFiles(frame, right, folder, bottom)
    }
  } else if (fileFocus) {
    drawFiles(frame, panels, folder, bottom)
  } else {
    drawFolders(frame, panels, folder, bottom)
  }
  drawFooter(frame, footer, time)
}

function open() {
  const row = order.find((item) => item.key === selected)
  if (fileFocus || !row?.folder) {
    return false
  }
  trail.push(row.folder)
  selected = ""
  chose = false
  files = []
  selectedFile = ""
  selectionRow.set(0)
  return true
}

function back() {
  if (trail.length <= 1) {
    if (disks.length === 0) {
      return false
    }
    source.stop()
    picking = true
    started = -1
    return true
  }
  selected = trail.pop()?.path ?? ""
  chose = true
  files = []
  selectedFile = ""
  return true
}

function pickerKeys(key: Key) {
  if (key.name === "enter" || key.name === "right" || matchesShortcut(key, "l")) {
    const disk = disks[pickedRow]
    if (!disk) {
      return false
    }
    try {
      source = scanOf(disk.path)
    } catch {
      // Unmounted or unreadable since the list was made: stay on the picker.
      return false
    }
    picking = false
    started = -1
    restart()
    return true
  }
  const move =
    key.name === "up" || matchesShortcut(key, "k") ? -1 : key.name === "down" || matchesShortcut(key, "j") ? 1 : 0
  if (move !== 0 && disks.length > 0) {
    pickedRow = (pickedRow + move + disks.length) % disks.length
    return true
  }
  return false
}

function beginDelete() {
  if (!source.live) {
    return false
  }
  const folder = !fileFocus && canSelectFolder ? order.find((row) => row.key === selected)?.folder : null
  const file = fileFocus ? files.find((item) => item.path === selectedFile) : null
  const target = folder ?? file
  if (!target || (folder && folder.parent !== current())) {
    return false
  }
  try {
    const scan = source.scan
    const directory = !!folder
    const remove = prepareDelete(scan.root.path, target.path, directory, restart)
    deletion = {
      path: target.path,
      directory,
      remove: async () => {
        await remove()
        if (folder) {
          scan.removeFolder(folder)
        } else if (file) {
          scan.removeFile(file)
        }
      },
    }
  } catch (error) {
    deleteError = error instanceof Error ? error.message : String(error)
  }
  return true
}

async function confirmDelete(remove: () => Promise<void>) {
  deleting = true
  try {
    await remove()
  } catch (error) {
    deleteError = error instanceof Error ? error.message : String(error)
  }
  deletion = null
  canConfirm = false
  deleting = false
}

function keys(key: Key) {
  if (matchesShortcut(key, "ctrl+c")) {
    process.exit(0)
  }
  if (deletion || deleteError) {
    if (!deleting && (key.name === "escape" || matchesShortcut(key, "n"))) {
      deletion = null
      deleteError = ""
      canConfirm = false
      return true
    }
    if (deletion && canConfirm && !deleting && matchesShortcut(key, "y")) {
      void confirmDelete(deletion.remove)
      return true
    }
    return false
  }
  if (matchesShortcut(key, "q")) {
    process.exit(0)
  }
  if (picking) {
    return pickerKeys(key)
  }
  if (matchesShortcut(key, "r")) {
    restart()
    return true
  }
  if (key.name === "tab") {
    fileFocus = !fileFocus
    return true
  }
  if (matchesShortcut(key, "d")) {
    return beginDelete()
  }
  if (key.name === "enter" || key.name === "right" || matchesShortcut(key, "l")) {
    return open()
  }
  if (key.name === "escape" || key.name === "backspace" || key.name === "left" || matchesShortcut(key, "h")) {
    return back()
  }
  const move =
    key.name === "up" || matchesShortcut(key, "k") ? -1 : key.name === "down" || matchesShortcut(key, "j") ? 1 : 0
  if (fileFocus) {
    if (move !== 0 && files.length > 0) {
      const at = files.findIndex((file) => file.path === selectedFile)
      selectedFile = files[(at + move + files.length) % files.length]?.path ?? selectedFile
      return true
    }
    return false
  }
  if (move !== 0 && order.length > 0) {
    const at = order.findIndex((row) => row.key === selected)
    selected = order[(at + move + order.length) % order.length]?.key ?? selected
    chose = true
    return true
  }
  return false
}

const HELP = `disk: see what is filling your disk, while it scans

Usage: disk [path] [--demo]

Without a path, opens on your disks: pick one to scan. With a path, scans it.
Shows folders by size, the largest files, and what could be deleted because
it rebuilds on its own.

  Tab         switch between folders and files
  d           permanently delete the selected item after confirmation (y)

  --demo      replay a scripted scan of a made-up home folder instead
  -h, --help  show this help
`

if (import.meta.main) {
  const args = process.argv.slice(2)
  if (args.includes("-h") || args.includes("--help")) {
    process.stdout.write(HELP)
    process.exit(0)
  }
  const unknown = args.find((arg) => arg.startsWith("-") && arg !== "--demo")
  const paths = args.filter((arg) => !arg.startsWith("-"))
  if (unknown || paths.length > 1) {
    process.stderr.write(`disk: unknown option ${unknown ?? paths[1]}\n\n${HELP}`)
    process.exit(2)
  }
  if (!args.includes("--demo") && paths.length === 0) {
    pick(listDisks())
  } else if (!args.includes("--demo")) {
    try {
      use(createLive(paths[0]))
    } catch (error) {
      process.stderr.write(`disk: can't read ${paths[0] ?? "your home folder"}: ${error instanceof Error ? error.message : String(error)}\n`)
      process.exit(1)
    }
  }
  runApp({ fps: 30, view, keys })
}

export { age, keys, middle, pick, restart, size, sizeParts, use, view }
