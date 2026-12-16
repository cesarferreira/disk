// The dashboard: the disk picker, then a scan as it fills in, with folders by size, the largest
// files, what could be deleted because it rebuilds on its own, and a confirmed delete.

use crate::canvas::{Canvas, Direction, Rect, Style, center, split, truncate, width_of, wrap};
use crate::disks::DiskInfo;
use crate::live::Deletion;
use crate::motion::Spring;
use crate::scan::{FileInfo, Id, KINDS, ROOT};
use crate::source::{Source, wall_ms};
use anyhow::Result;
use ratatui::buffer::Buffer;
use ratatui::style::Color;
use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

const fn hex(value: u32) -> Color {
    Color::Rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

const BG: Color = hex(0x0b0f10);
const FG: Color = hex(0xd5d9d6);
const MUTED: Color = hex(0x7b8486);
const DIM: Color = hex(0x454d4f);
const RULE: Color = hex(0x1d2426);
const BORDER: Color = hex(0x262e30);
const SELECTED: Color = hex(0x141c1e);
const FREE: Color = hex(0x141a1c);
const GREEN: Color = hex(0x6fcf8f);
const BLUE: Color = hex(0x6b9ee8);
const RED: Color = hex(0xe58b84);
const AMBER: Color = hex(0xd9c86a);
const FULL: Color = hex(0xe0675f);

// Folders by rank: green for the largest, then teal, blue and grey.
const PALETTE: [Color; 10] = [
    hex(0x6fcf8f),
    hex(0x5bb088),
    hex(0x4f9775),
    hex(0x4f8a8f),
    hex(0x5a7fb0),
    hex(0x6a73a0),
    hex(0x6b7078),
    hex(0x5d636b),
    hex(0x50565e),
    hex(0x454b52),
];
const REST: Color = hex(0x3a4046);
const KIND_COLORS: [Color; 6] = [
    hex(0x5fc28f),
    hex(0x4f93a8),
    hex(0x5a7fb0),
    hex(0x6a73a0),
    hex(0x646a8a),
    hex(0x5d636b),
];
const EIGHTHS: [&str; 8] = ["", "▏", "▎", "▍", "▌", "▋", "▊", "▉"];
const DAY: f64 = 86_400_000.0;
// Rows the reclaimable and by-kind sections take under the lists, with their headings.
const BOTTOM: i32 = 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Enter,
    Escape,
    Backspace,
    Tab,
    Char(char),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Quit,
    Redraw,
    Ignore,
}

/// How a disk picked from the list is scanned.
pub type ScanOf = Box<dyn Fn(&str) -> Result<Box<dyn Source>>>;

/// A row of the folder list: a folder, or what's left over shown together.
struct Row {
    key: String,
    name: String,
    bytes: f64,
    files: i64,
    color: Color,
    folder: Option<Id>,
}

enum Target {
    Folder(Id),
    File(FileInfo),
}

/// The deletion the prompt asks about.
struct Pending {
    path: String,
    directory: bool,
    target: Target,
    // Taken when it runs.
    deletion: Option<Deletion>,
}

pub struct Dashboard {
    source: Box<dyn Source>,
    // The folders opened so far: the scan root first, the one shown last.
    trail: Vec<Id>,
    selected: String,
    // Until a key moves the selection, it stays on the largest folder while the scan reorders them.
    chose: bool,
    order: Vec<Row>,
    ranked: Option<(Id, i32, u64, bool)>,
    files: Vec<FileInfo>,
    file_focus: bool,
    selected_file: String,
    can_select_folder: bool,
    pending: Option<Pending>,
    // The answer of a deletion that is running.
    deleting: Option<Receiver<Result<(), String>>>,
    delete_error: String,
    can_confirm: bool,
    // The frame time the dashboard started at, or negative before the next frame.
    started: f64,
    started_wall: f64,
    // Seconds the scan took, once it's done.
    took_seconds: f64,
    bars: HashMap<String, Spring>,
    ranks: HashMap<String, Spring>,
    selection_row: Spring,
    progress: Spring,
    // The disk picker: the disks to choose from (none when a path or --demo was given), whether it
    // is showing, which disk is selected, and how a chosen disk is scanned.
    disks: Vec<DiskInfo>,
    picking: bool,
    picked_row: usize,
    scan_of: Option<ScanOf>,
    picked_spring: Spring,
    pinned_wall: Option<f64>,
    updates: Option<Receiver<String>>,
    newer: Option<String>,
}

// Formatting

/// `value` with `digits` decimals, rounding halves up like JavaScript's toFixed.
fn fixed(value: f64, digits: usize) -> String {
    let scale = 10f64.powi(digits as i32);
    let scaled = value * scale;
    let rounded = if scaled.fract() == 0.5 {
        scaled.ceil()
    } else {
        scaled.round()
    };
    format!("{:.*}", digits, rounded / scale)
}

/// Rounds halves up, like JavaScript's Math.round.
fn round(value: f64) -> f64 {
    (value + 0.5).floor()
}

/// Bytes as a number and its unit, base 1000 like Finder: "129" "GB", "83.9" "GB", "594" "MB".
pub fn size_parts(bytes: f64) -> (String, &'static str) {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut value = bytes.max(0.0);
    let mut unit = 0;
    while value >= 999.5 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    let digits = if unit == 0 || value >= 99.95 { 0 } else { 1 };
    (fixed(value, digits), UNITS[unit])
}

pub fn size(bytes: f64) -> String {
    let (value, unit) = size_parts(bytes);
    format!("{value} {unit}")
}

/// A whole number with thousands separators: "1,847,365".
pub fn count(value: f64) -> String {
    let rounded = round(value) as i64;
    let digits = rounded.unsigned_abs().to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    if rounded < 0 {
        out.insert(0, '-');
    }
    out
}

pub fn age(mtime: f64, now: f64) -> String {
    let days = ((now - mtime) / DAY).floor();
    if days <= 0.0 {
        return "today".into();
    }
    if days >= 365.0 {
        format!("{} y", (days / 365.0).floor())
    } else {
        format!("{days} d")
    }
}

fn percent(part: f64, whole: f64) -> String {
    format!("{}%", round(part / whole.max(1.0) * 100.0))
}

/// A name cut in the middle to fit, keeping its end: "Screen Rec…18.42.17.mov".
pub fn middle(name: &str, columns: i32) -> String {
    if width_of(name) <= columns {
        return name.into();
    }
    if columns <= 1 {
        return "…".into();
    }
    let head = ((columns - 1) as f64 * 0.45).ceil() as usize;
    let tail = (columns - 1) as usize - head;
    let chars: Vec<char> = name.chars().collect();
    let start: String = chars[..head.min(chars.len())].iter().collect();
    let end: String = chars[chars.len().saturating_sub(tail)..].iter().collect();
    format!("{start}…{end}")
}

fn clock(wall: f64) -> String {
    use chrono::{Local, TimeZone};
    Local
        .timestamp_millis_opt(wall as i64)
        .single()
        .map_or_else(String::new, |time| time.format("%H:%M:%S").to_string())
}

/// `text` with what could hide or reorder text on screen written as escapes: control characters
/// and bidirectional overrides.
fn controls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        let code = character as u32;
        if code < 0x20
            || (0x7f..=0x9f).contains(&code)
            || (0x202a..=0x202e).contains(&code)
            || (0x2066..=0x2069).contains(&code)
        {
            out.push_str(&format!("\\u{code:04x}"));
        } else {
            out.push(character);
        }
    }
    out
}

/// A path as JSON writes it, with `controls` escaped too.
fn quoted(path: &str) -> String {
    let mut out = String::from("\"");
    for character in path.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    controls(&out)
}

fn prefix_of(path: &str) -> String {
    if path.ends_with('/') {
        path.into()
    } else {
        format!("{path}/")
    }
}

// Drawing helpers: every text carries the background it sits on.

fn put(canvas: &mut Canvas, x: i32, y: i32, value: &str, fg: Color, bg: Color, bold: bool) -> i32 {
    canvas.text(x, y, value, Style { fg, bg, bold }, None)
}

fn put_right(canvas: &mut Canvas, end: i32, y: i32, value: &str, fg: Color, bg: Color) -> i32 {
    put(canvas, end - width_of(value), y, value, fg, bg, false)
}

fn rule(canvas: &mut Canvas, x: i32, y: i32, columns: i32) {
    if columns > 0 {
        put(canvas, x, y, &"─".repeat(columns as usize), RULE, BG, false);
    }
}

/// A thin bar: `fraction` of `columns` lit in `color` over a dim rule.
fn meter(
    canvas: &mut Canvas,
    x: i32,
    y: i32,
    columns: i32,
    fraction: f64,
    color: Color,
    bg: Color,
) {
    if columns <= 0 {
        return;
    }
    let filled = (fraction * columns as f64).clamp(0.0, columns as f64);
    let whole = filled.floor();
    let half = if filled - whole >= 0.5 { "╴" } else { "" };
    put(canvas, x, y, &"─".repeat(columns as usize), RULE, bg, false);
    if whole > 0.0 || !half.is_empty() {
        let lit = format!("{}{half}", "─".repeat(whole as usize));
        put(canvas, x, y, &lit, color, bg, false);
    }
}

fn boxed(canvas: &mut Canvas, area: Rect, title: &str) -> Rect {
    canvas.boxed(
        area,
        Style {
            fg: BORDER,
            bg: BG,
            bold: false,
        },
        title,
        Style {
            fg: MUTED,
            bg: BG,
            bold: false,
        },
    )
}

/// Four labelled numbers side by side, as the dashboard and the picker show them.
fn draw_cells(canvas: &mut Canvas, area: Rect, items: &[(&str, Vec<(String, Color)>)]) {
    let cells = split(area, Direction::Columns, &[-1, -1, -1, -1], 3);
    for (index, (label, parts)) in items.iter().enumerate() {
        let Some(&cell) = cells.get(index) else {
            continue;
        };
        if index > 0 {
            put(canvas, cell.x - 2, cell.y, "│", RULE, BG, false);
            put(canvas, cell.x - 2, cell.y + 1, "│", RULE, BG, false);
        }
        put(canvas, cell.x, cell.y, label, MUTED, BG, false);
        let mut x = cell.x;
        for (value, color) in parts {
            x = canvas.text(
                x,
                cell.y + 1,
                value,
                Style {
                    fg: *color,
                    bg: BG,
                    bold: false,
                },
                Some(cell),
            );
        }
    }
}

fn paint_selection(canvas: &mut Canvas, inner: Rect, y: i32, marker: Color) {
    canvas.paint(Rect::new(inner.x - 1, y, inner.columns + 2, 1), SELECTED);
    put(canvas, inner.x - 1, y, "▎", marker, SELECTED, false);
}

fn spring_of<'a>(
    map: &'a mut HashMap<String, Spring>,
    key: &str,
    make: impl FnOnce() -> Spring,
) -> &'a mut Spring {
    if !map.contains_key(key) {
        map.insert(key.to_string(), make());
    }
    map.get_mut(key).expect("just added")
}

impl Dashboard {
    pub fn new(source: Box<dyn Source>) -> Self {
        Self {
            source,
            trail: Vec::new(),
            selected: String::new(),
            chose: false,
            order: Vec::new(),
            ranked: None,
            files: Vec::new(),
            file_focus: false,
            selected_file: String::new(),
            can_select_folder: false,
            pending: None,
            deleting: None,
            delete_error: String::new(),
            can_confirm: false,
            started: -1.0,
            started_wall: wall_ms(),
            took_seconds: -1.0,
            bars: HashMap::new(),
            ranks: HashMap::new(),
            selection_row: Spring::new(0.0, 300.0, 28.0),
            progress: Spring::new(0.0, 120.0, 20.0),
            disks: Vec::new(),
            picking: false,
            picked_row: 0,
            scan_of: None,
            picked_spring: Spring::new(0.0, 300.0, 28.0),
            pinned_wall: None,
            updates: None,
            newer: None,
        }
    }

    /// Opens on the disk picker; `scan_of` scans the disk chosen.
    pub fn pick(&mut self, disks: Vec<DiskInfo>, scan_of: ScanOf) {
        self.picking = !disks.is_empty();
        self.disks = disks;
        self.scan_of = Some(scan_of);
        self.picked_row = 0;
        self.picked_spring.set(0.0);
    }

    /// Shows the wall clock from `wall` (milliseconds since the epoch) instead of now: for the GIF.
    pub fn pin_clock(&mut self, wall: f64) {
        self.pinned_wall = Some(wall);
    }

    /// Shows a newer release once the background check finds one.
    pub fn watch_updates(&mut self, updates: Receiver<String>) {
        self.updates = Some(updates);
    }

    pub fn restart(&mut self) {
        if self.started >= 0.0 {
            self.source.restart();
        }
        self.started = -1.0;
        self.trail.clear();
        self.selected.clear();
        self.chose = false;
        self.order.clear();
        self.ranked = None;
        self.files.clear();
        self.file_focus = false;
        self.selected_file.clear();
        self.pending = None;
        self.delete_error.clear();
        self.took_seconds = -1.0;
        self.bars.clear();
        self.ranks.clear();
        self.progress.set(0.0);
    }

    fn current(&self) -> Id {
        self.trail.last().copied().unwrap_or(ROOT)
    }

    /// The folder as the header shows it: "~", "~/Library/Caches".
    fn label_of(&self, folder: Id) -> String {
        let rel = self.source.scan().rel_of(folder);
        let label = self.source.label();
        if rel.is_empty() {
            label.into()
        } else {
            format!("{}/{rel}", label.strip_suffix('/').unwrap_or(label))
        }
    }

    fn path_label(&self, path: &str) -> String {
        let root = &self.source.scan().root().path;
        let label = self.source.label();
        if path == root {
            return label.into();
        }
        let rest = path.get(root.len()..).unwrap_or(path);
        format!(
            "{}/{}",
            label.strip_suffix('/').unwrap_or(label),
            rest.strip_prefix('/').unwrap_or(rest)
        )
    }

    // The model

    /// The folder's subfolders, largest first, in at most `room` rows; the rest shown together.
    fn rank(&self, folder: Id, room: i32) -> Vec<Row> {
        let scan = self.source.scan();
        let parent = scan.folder(folder);
        let mut children: Vec<Id> = parent.children.clone();
        children.sort_by(|left, right| {
            scan.folder(*right)
                .bytes
                .total_cmp(&scan.folder(*left).bytes)
        });
        let held: f64 = children.iter().map(|&child| scan.folder(child).bytes).sum();
        let loose = (parent.bytes - held).max(0.0);
        let extra = i32::from(loose > 0.0);
        let fits = if children.len() as i32 + extra <= room {
            children.len()
        } else {
            (room - 1 - extra).max(1) as usize
        }
        .min(children.len());
        let mut rows: Vec<Row> = children[..fits]
            .iter()
            .enumerate()
            .map(|(index, &child)| {
                let item = scan.folder(child);
                Row {
                    key: item.path.clone(),
                    name: item.name.clone(),
                    bytes: item.bytes,
                    files: item.files,
                    color: PALETTE.get(index).copied().unwrap_or(REST),
                    folder: Some(child),
                }
            })
            .collect();
        let rest = &children[fits..];
        if !rest.is_empty() {
            rows.push(Row {
                key: format!("{}\0rest", parent.path),
                name: format!("{} more", rest.len()),
                bytes: rest.iter().map(|&child| scan.folder(child).bytes).sum(),
                files: rest.iter().map(|&child| scan.folder(child).files).sum(),
                color: REST,
                folder: None,
            });
        }
        if loose > 0.0 {
            let files = parent.files
                - children
                    .iter()
                    .map(|&child| scan.folder(child).files)
                    .sum::<i64>();
            rows.push(Row {
                key: format!("{}\0files", parent.path),
                name: "files here".into(),
                bytes: loose,
                files,
                color: REST,
                folder: None,
            });
        }
        rows
    }

    /// The reclaimable folders inside `folder`, by what they are, largest first: name, bytes and
    /// how many.
    fn reclaimable_in(&self, folder: Id) -> Vec<(&'static str, f64, usize)> {
        let scan = self.source.scan();
        let shown = scan.folder(folder);
        let prefix = prefix_of(&shown.path);
        let mut groups: Vec<(&'static str, f64, usize)> = Vec::new();
        for &item in &scan.reclaimable {
            let found = scan.folder(item);
            let Some(reclaim) = found.reclaim else {
                continue;
            };
            // Inside a reclaimable folder, all of what's shown is.
            let bytes = if scan.is_inside(folder, item) {
                shown.bytes
            } else if found.path.starts_with(&prefix) {
                found.bytes
            } else {
                0.0
            };
            if bytes == 0.0 {
                continue;
            }
            match groups.iter_mut().find(|group| group.0 == reclaim) {
                Some(group) => {
                    group.1 += bytes;
                    group.2 += 1;
                }
                None => groups.push((reclaim, bytes, 1)),
            }
        }
        // Under a megabyte isn't worth a row.
        groups.retain(|group| group.1 >= 1e6);
        groups.sort_by(|left, right| right.1.total_cmp(&left.1));
        groups
    }

    fn largest_in(&self, folder: Id, room: i32) -> Vec<FileInfo> {
        let scan = self.source.scan();
        let prefix = prefix_of(&scan.folder(folder).path);
        let mut found = Vec::new();
        for file in scan.largest() {
            if found.len() as i32 >= room {
                break;
            }
            if file.path.starts_with(&prefix) {
                found.push(file.clone());
            }
        }
        found
    }

    /// The color of the row a file is under, or REST when it's directly in the folder shown.
    fn color_of_file(&self, folder: Id, file: &FileInfo) -> Color {
        let prefix = prefix_of(&self.source.scan().folder(folder).path);
        let rest = file.path.get(prefix.len()..).unwrap_or("");
        let Some((name, _)) = rest.split_once('/') else {
            return REST;
        };
        self.order
            .iter()
            .find(|row| {
                row.folder
                    .is_some_and(|id| self.source.scan().folder(id).name == name)
            })
            .map_or(REST, |row| row.color)
    }

    fn scale(&self, folder: Id) -> f64 {
        let bytes = self.source.scan().folder(folder).bytes;
        if self.trail.len() <= 1 {
            bytes.max(self.source.disk().total)
        } else {
            bytes
        }
    }

    fn newer(&mut self) -> Option<&str> {
        if let Some(updates) = &self.updates
            && let Ok(version) = updates.try_recv()
        {
            self.newer = Some(version);
        }
        self.newer.as_deref()
    }

    /// The title line: "DISK  /  where", then a newer release when there is one and room for it.
    fn draw_title(&mut self, canvas: &mut Canvas, area: Rect, place: &str, status: i32) {
        let x = put(canvas, area.x, area.y, "DISK", FG, BG, true);
        let end = put(
            canvas,
            x + 3,
            area.y,
            &format!("/  {place}"),
            MUTED,
            BG,
            false,
        );
        if let Some(newer) = self.newer().map(str::to_string) {
            let room = status - end - 4;
            for note in [
                format!("new version {newer} · run disk update"),
                format!("new {newer}"),
            ] {
                if width_of(&note) <= room {
                    put_right(canvas, status - 2, area.y, &note, AMBER, BG);
                    break;
                }
            }
        }
    }

    // Sections

    fn draw_header(&mut self, canvas: &mut Canvas, area: Rect, folder: Id, now: f64) {
        let cached = self.source.refresh().is_some();
        let done = !cached && self.source.scan().done;
        let label = if cached {
            "CACHED"
        } else if done {
            "DONE"
        } else {
            "SCANNING"
        };
        let color = if done { GREEN } else { BLUE };
        let pulse = if done {
            1.0
        } else {
            0.55 + 0.45 * (now / 260.0).sin()
        };
        let end = area.x + area.columns;
        let place = self.label_of(folder);
        self.draw_title(canvas, area, &place, end - width_of(label) - 2);
        put(
            canvas,
            end - width_of(label),
            area.y,
            label,
            color,
            BG,
            false,
        );
        let dot = if pulse > 0.75 { color } else { DIM };
        put(
            canvas,
            end - width_of(label) - 2,
            area.y,
            "●",
            dot,
            BG,
            false,
        );
    }

    fn draw_stats(&self, canvas: &mut Canvas, area: Rect, folder: Id) {
        let scan = self.source.scan();
        let shown = scan.folder(folder);
        let disk = self.source.disk();
        let (used, used_unit) = size_parts(shown.bytes);
        let (free, free_unit) = size_parts(disk.free);
        let (total, _) = size_parts(disk.total);
        let label = self.label_of(folder);
        let top = self.order.iter().find(|row| row.folder.is_some());
        let largest = match top {
            Some(top) => vec![
                (top.name.clone(), FG),
                (
                    format!(" {} of used", percent(top.bytes, shown.bytes)),
                    MUTED,
                ),
            ],
            None => vec![("—".into(), DIM)],
        };
        let found = if scan.done { " found" } else { " scanned" };
        draw_cells(
            canvas,
            area,
            &[
                (
                    "USED HERE",
                    vec![(used, FG), (format!(" {used_unit} in {label}"), MUTED)],
                ),
                (
                    "FREE",
                    vec![(free, FG), (format!(" {free_unit} of {total}"), MUTED)],
                ),
                (
                    "FILES",
                    vec![(count(shown.files as f64), FG), (found.into(), MUTED)],
                ),
                ("LARGEST FOLDER", largest),
            ],
        );
    }

    /// What's being scanned, and how far along the scan is.
    fn draw_progress(&mut self, canvas: &mut Canvas, area: Rect, now: f64) {
        let end = area.x + area.columns;
        let refresh = self.source.refresh();
        let (done, files, at, progress) = {
            let scan = refresh.unwrap_or_else(|| self.source.scan());
            (scan.done, scan.files, scan.at.clone(), scan.progress())
        };
        put(
            canvas,
            area.x,
            area.y,
            if refresh.is_some() {
                "REFRESHING"
            } else if done {
                "SCANNED"
            } else {
                "SCANNING"
            },
            if done { GREEN } else { BLUE },
            BG,
            false,
        );
        let line_x = area.x + round(area.columns as f64 * 0.4) as i32;
        let path_x = area.x + 12;
        let detail = if done {
            format!(
                "{} files in {} s",
                count(files as f64),
                fixed(self.took_seconds.max(0.0), 1)
            )
        } else {
            truncate(&self.path_label(&at), (line_x - path_x - 2).max(4))
        };
        put(
            canvas,
            path_x,
            area.y,
            &detail,
            if done { MUTED } else { FG },
            BG,
            false,
        );

        self.progress.to(progress);
        let fraction = self.progress.update(now).clamp(0.0, 1.0);
        let label = format!("{}%", (fraction * 100.0).floor());
        let columns = end - 6 - line_x;
        if columns > 4 {
            let lit = round(fraction * columns as f64) as i32;
            put(
                canvas,
                line_x,
                area.y,
                &"─".repeat(columns as usize),
                RULE,
                BG,
                false,
            );
            if lit > 0 {
                put(
                    canvas,
                    line_x,
                    area.y,
                    &"─".repeat(lit as usize),
                    BLUE,
                    BG,
                    false,
                );
                if !done {
                    put(canvas, line_x + lit - 1, area.y, "─", FG, BG, false);
                }
            }
        }
        put_right(canvas, end, area.y, &label, MUTED, BG);
    }

    /// The disk (or the folder, once you open one) as one bar of folders, then what's left.
    fn draw_stack(&self, canvas: &mut Canvas, bar: Rect, axis: Rect, folder: Id) {
        let whole = self.scale(folder).max(1.0);
        let mut ends: Vec<f64> = Vec::with_capacity(self.order.len());
        let mut colors: Vec<Color> = Vec::with_capacity(self.order.len());
        let mut at = 0.0;
        for row in &self.order {
            let value = self.bars.get(&row.key).map_or(0.0, |spring| spring.value);
            at += (value.max(0.0) / whole) * bar.columns as f64;
            ends.push(at);
            colors.push(row.color);
        }
        let color_at = |position: f64| {
            ends.iter()
                .position(|&end| position < end)
                .map_or(FREE, |index| colors[index])
        };
        for column in 0..bar.columns {
            let left = color_at(column as f64);
            let right = color_at(column as f64 + 0.999);
            let mut glyph = "";
            if left != right {
                let mut edge = 1.0;
                for &end in &ends {
                    if end > column as f64 && end < column as f64 + 1.0 {
                        edge = end - column as f64;
                        break;
                    }
                }
                glyph = EIGHTHS
                    .get(round(edge * 8.0) as usize)
                    .copied()
                    .unwrap_or("");
            }
            for row in 0..bar.rows {
                let (x, y) = (bar.x + column, bar.y + row);
                if glyph.is_empty() {
                    let dotted = left == FREE && row == bar.rows - 1 && column % 2 == 1;
                    put(
                        canvas,
                        x,
                        y,
                        if dotted { "." } else { " " },
                        DIM,
                        left,
                        false,
                    );
                } else {
                    put(canvas, x, y, glyph, left, right, false);
                }
            }
        }
        put(canvas, axis.x, axis.y, "0", DIM, BG, false);
        put_right(
            canvas,
            axis.x + axis.columns,
            axis.y,
            &size(whole),
            MUTED,
            BG,
        );
    }

    fn draw_folders(&mut self, canvas: &mut Canvas, area: Rect, folder: Id, bottom: i32, now: f64) {
        let inner = boxed(canvas, area, "FOLDERS BY SIZE").inset(1, 2);
        if inner.rows < 3 || inner.columns < 40 {
            return;
        }
        let end = inner.x + inner.columns;
        let name_x = inner.x + 2;
        let files_end = end;
        let wide = inner.columns >= 60;
        let share_end = if wide { end - 16 } else { end - 12 };
        let size_end = share_end - 7;
        let bar_x = name_x + round(inner.columns as f64 * 0.3).clamp(14.0, 26.0) as i32;
        let bar_columns = size_end - 10 - bar_x;
        let name_columns = bar_x - name_x - 2;

        put(canvas, name_x, inner.y, "FOLDER", MUTED, BG, false);
        put_right(canvas, size_end, inner.y, "SIZE", MUTED, BG);
        put_right(canvas, share_end, inner.y, "SHARE", MUTED, BG);
        put_right(canvas, files_end, inner.y, "FILES", MUTED, BG);
        rule(canvas, inner.x, inner.y + 1, inner.columns);

        let list_y = inner.y + 2;
        let list_rows = (inner.rows - 2 - bottom).max(0);
        let at = if self.file_focus {
            None
        } else {
            self.order.iter().position(|row| row.key == self.selected)
        };
        let mut top: f64 = 1.0;
        for row in &self.order {
            top = top.max(self.bars.get(&row.key).map_or(0.0, |spring| spring.value));
        }
        let selected_y = round(self.selection_row.update(now)) as i32;
        if at.is_some() && selected_y >= 0 && selected_y < list_rows {
            paint_selection(canvas, inner, list_y + selected_y, GREEN);
        }
        let scan = self.source.scan();
        if self.order.is_empty() {
            let note = if scan.done {
                "no folders here"
            } else {
                "looking…"
            };
            put(canvas, name_x, list_y, note, DIM, BG, false);
        }
        let shown_bytes = scan.folder(folder).bytes;
        for (position, row) in self.order.iter().enumerate() {
            let y = round(
                self.ranks
                    .get_mut(&row.key)
                    .map_or(position as f64, |spring| spring.update(now)),
            ) as i32;
            if y < 0 || y >= list_rows {
                continue;
            }
            let bg = if y == selected_y && at.is_some() {
                SELECTED
            } else {
                BG
            };
            let value = self
                .bars
                .get(&row.key)
                .map_or(0.0, |spring| spring.value)
                .max(0.0);
            let group = row.folder.is_none();
            let row_y = list_y + y;
            put(canvas, inner.x, row_y, "■", row.color, bg, false);
            put(
                canvas,
                name_x,
                row_y,
                &truncate(&row.name, name_columns),
                if group { MUTED } else { FG },
                bg,
                at == Some(position),
            );
            meter(
                canvas,
                bar_x,
                row_y,
                bar_columns,
                value / top,
                if group { DIM } else { row.color },
                bg,
            );
            if row.folder.is_some_and(|id| !scan.folder(id).listed) {
                // Not reached yet: nothing to say about it.
                put_right(canvas, size_end, row_y, "…", DIM, bg);
                continue;
            }
            put_right(canvas, size_end, row_y, &size(row.bytes), FG, bg);
            put_right(
                canvas,
                share_end,
                row_y,
                &percent(row.bytes, shown_bytes),
                MUTED,
                bg,
            );
            put_right(
                canvas,
                files_end,
                row_y,
                &count(row.files as f64),
                MUTED,
                bg,
            );
        }

        if bottom == 0 {
            return;
        }
        let by = inner.y + inner.rows - bottom;
        rule(canvas, inner.x, by, inner.columns);
        let groups = self.reclaimable_in(folder);
        let total: f64 = groups.iter().map(|group| group.1).sum();
        let x = put(canvas, inner.x, by + 1, "RECLAIMABLE", MUTED, BG, false);
        if groups.is_empty() {
            let note = if self.source.scan().done {
                "nothing that rebuilds on its own"
            } else {
                "looking…"
            };
            put(canvas, x + 3, by + 1, note, DIM, BG, false);
            return;
        }
        let x = put(
            canvas,
            x + 3,
            by + 1,
            &format!("~{}", size(total)),
            GREEN,
            BG,
            false,
        );
        if wide {
            put(
                canvas,
                x + 6,
                by + 1,
                "rebuilds on its own",
                MUTED,
                BG,
                false,
            );
        }
        let item_end = share_end;
        let item_bar_x = name_x + (bar_x - name_x).max(28);
        let item_bar_columns = item_end - 10 - item_bar_x;
        let most = groups.first().map_or(1.0, |group| group.1);
        for (index, (name, bytes, found)) in
            groups.iter().take((bottom - 2).max(0) as usize).enumerate()
        {
            let y = by + 2 + index as i32;
            let label = if *found > 1 {
                let what = if *name == "node_modules" {
                    "repos"
                } else {
                    "folders"
                };
                format!("{name} · {found} {what}")
            } else {
                name.to_string()
            };
            put(
                canvas,
                name_x,
                y,
                &truncate(&label, item_bar_x - name_x - 2),
                FG,
                BG,
                false,
            );
            let color = PALETTE[(index + 1).min(3)];
            meter(
                canvas,
                item_bar_x,
                y,
                item_bar_columns,
                bytes / most,
                color,
                BG,
            );
            put_right(canvas, item_end, y, &size(*bytes), FG, BG);
        }
    }

    fn draw_files(&self, canvas: &mut Canvas, area: Rect, folder: Id, bottom: i32) {
        let inner = boxed(canvas, area, "LARGEST FILES").inset(1, 2);
        if inner.rows < 3 || inner.columns < 24 {
            return;
        }
        let end = inner.x + inner.columns;
        let age_end = end;
        let size_end = end - 8;
        let name_x = inner.x + 2;
        put(canvas, name_x, inner.y, "FILE", MUTED, BG, false);
        put_right(canvas, size_end, inner.y, "SIZE", MUTED, BG);
        put_right(canvas, age_end, inner.y, "AGE", MUTED, BG);
        rule(canvas, inner.x, inner.y + 1, inner.columns);
        if self.files.is_empty() {
            let note = if self.source.scan().done {
                "no files here"
            } else {
                "looking…"
            };
            put(canvas, name_x, inner.y + 2, note, DIM, BG, false);
        }
        let now = self.source.now();
        for (index, file) in self.files.iter().enumerate() {
            let y = inner.y + 2 + index as i32;
            let active = self.file_focus && file.path == self.selected_file;
            let bg = if active { SELECTED } else { BG };
            if active {
                paint_selection(canvas, inner, y, BLUE);
            }
            put(
                canvas,
                inner.x,
                y,
                "■",
                self.color_of_file(folder, file),
                bg,
                false,
            );
            put(
                canvas,
                name_x,
                y,
                &middle(&file.name, size_end - 9 - name_x),
                FG,
                bg,
                active,
            );
            put_right(canvas, size_end, y, &size(file.bytes), FG, bg);
            put_right(canvas, age_end, y, &age(file.mtime, now), MUTED, bg);
        }

        if bottom == 0 {
            return;
        }
        let by = inner.y + inner.rows - bottom;
        rule(canvas, inner.x, by, inner.columns);
        put(canvas, inner.x, by + 1, "BY KIND", MUTED, BG, false);
        let shown = self.source.scan().folder(folder);
        let total = shown.bytes.max(1.0);
        let bar_x = inner.x + 14;
        let bar_columns = end - 6 - bar_x;
        for (index, kind) in KINDS.iter().take((bottom - 1).max(0) as usize).enumerate() {
            let y = by + 2 + index as i32;
            let share = shown.kinds[index] / total;
            put(canvas, inner.x, y, kind, MUTED, BG, false);
            meter(canvas, bar_x, y, bar_columns, share, KIND_COLORS[index], BG);
            put_right(
                canvas,
                end,
                y,
                &format!("{}%", round(share * 100.0)),
                FG,
                BG,
            );
        }
    }

    /// The picker: every disk with how full it is.
    fn draw_disks(&mut self, canvas: &mut Canvas, page: Rect, time: f64, now: f64) {
        let gap = i32::from(page.rows >= 24);
        let parts = split(page, Direction::Rows, &[1, 1, gap, 2, gap, -1, gap, 1], 0);
        let (header, line, stats, panel, footer) =
            (parts[0], parts[1], parts[3], parts[5], parts[7]);
        let status = header.x + header.columns;
        self.draw_title(canvas, header, "disks", status);
        rule(canvas, line.x, line.y, line.columns);

        let used: f64 = self.disks.iter().map(|disk| disk.used).sum();
        let free: f64 = self.disks.iter().map(|disk| disk.free).sum();
        let fullness = |disk: &DiskInfo| disk.used / disk.total.max(1.0);
        let mut by_fullness: Vec<&DiskInfo> = self.disks.iter().collect();
        by_fullness.sort_by(|left, right| fullness(right).total_cmp(&fullness(left)));
        let fullest = match by_fullness.first() {
            Some(disk) => vec![
                (disk.label.clone(), FG),
                (format!(" {} full", percent(disk.used, disk.total)), MUTED),
            ],
            None => vec![("—".into(), DIM)],
        };
        draw_cells(
            canvas,
            stats,
            &[
                (
                    "DISKS",
                    vec![
                        (self.disks.len().to_string(), FG),
                        (" mounted".into(), MUTED),
                    ],
                ),
                ("USED", vec![(size(used), FG), (" in all".into(), MUTED)]),
                ("FREE", vec![(size(free), FG), (" in all".into(), MUTED)]),
                ("FULLEST", fullest),
            ],
        );

        let inner = boxed(canvas, panel, "DISKS").inset(1, 2);
        if inner.rows < 3 || inner.columns < 40 {
            return;
        }
        let end = inner.x + inner.columns;
        let name_x = inner.x + 2;
        let full_end = end;
        let size_end = end - 8;
        let free_end = size_end - 11;
        let used_end = free_end - 11;
        let type_x = name_x + round(inner.columns as f64 * 0.25).clamp(14.0, 28.0) as i32;
        let bar_x = type_x + 8;
        let bar_columns = used_end - 10 - bar_x;
        put(canvas, name_x, inner.y, "DISK", MUTED, BG, false);
        put(canvas, type_x, inner.y, "TYPE", MUTED, BG, false);
        put_right(canvas, used_end, inner.y, "USED", MUTED, BG);
        put_right(canvas, free_end, inner.y, "FREE", MUTED, BG);
        put_right(canvas, size_end, inner.y, "SIZE", MUTED, BG);
        put_right(canvas, full_end, inner.y, "FULL", MUTED, BG);
        rule(canvas, inner.x, inner.y + 1, inner.columns);
        let list_y = inner.y + 2;
        let rows = (inner.rows - 2).max(0) as usize;
        self.picked_spring.to(self.picked_row as f64);
        let selected_y = round(self.picked_spring.update(now)) as i32;
        // The used bars fill in over the first second.
        let reveal = (time / 0.8).min(1.0);
        for (index, disk) in self.disks.iter().take(rows).enumerate() {
            let y = list_y + index as i32;
            let here = index as i32 == selected_y;
            let bg = if here { SELECTED } else { BG };
            if here {
                paint_selection(canvas, inner, y, GREEN);
            }
            let color = PALETTE[(index * 2).min(PALETTE.len() - 1)];
            let share = disk.used / disk.total.max(1.0);
            put(canvas, inner.x, y, "■", color, bg, false);
            let label = truncate(&disk.label, type_x - name_x - 2);
            put(canvas, name_x, y, &label, FG, bg, index == self.picked_row);
            put(
                canvas,
                type_x,
                y,
                &truncate(&disk.kind, 7),
                MUTED,
                bg,
                false,
            );
            let fill = if share >= 0.9 {
                FULL
            } else if share >= 0.75 {
                AMBER
            } else {
                color
            };
            meter(canvas, bar_x, y, bar_columns, share * reveal, fill, bg);
            put_right(canvas, used_end, y, &size(disk.used), FG, bg);
            put_right(canvas, free_end, y, &size(disk.free), FG, bg);
            put_right(canvas, size_end, y, &size(disk.total), MUTED, bg);
            put_right(
                canvas,
                full_end,
                y,
                &format!("{}%", round(share * 100.0)),
                MUTED,
                bg,
            );
        }
        self.draw_footer(canvas, footer, time);
    }

    fn draw_footer(&self, canvas: &mut Canvas, area: Rect, time: f64) {
        let mut hints: Vec<(&str, &str)> = Vec::new();
        if self.picking {
            hints.extend([("↑↓", "select"), ("enter", "scan"), ("q", "quit")]);
        } else {
            hints.push(("↑↓", "select"));
            hints.push(("tab", if self.file_focus { "folders" } else { "files" }));
            if !self.file_focus {
                hints.push(("enter", "open"));
            }
            if self.source.live() {
                hints.push(("d", "delete"));
            }
            let back = if self.trail.len() <= 1 && !self.disks.is_empty() {
                "disks"
            } else {
                "back"
            };
            hints.extend([("esc", back), ("r", "restart"), ("q", "quit")]);
        }
        let mut x = area.x;
        let gap = if area.columns >= 90 { 4 } else { 2 };
        for (keys, label) in hints {
            let color = if keys == "d" { RED } else { BLUE };
            x = put(canvas, x, area.y, keys, color, BG, true);
            x = put(canvas, x + 1, area.y, label, MUTED, BG, false) + gap;
        }
        if x + 8 <= area.x + area.columns {
            let wall = self.pinned_wall.unwrap_or(self.started_wall) + time * 1000.0;
            put_right(
                canvas,
                area.x + area.columns,
                area.y,
                &clock(wall),
                MUTED,
                BG,
            );
        }
    }

    fn draw_deletion(&mut self, canvas: &mut Canvas) {
        let deleting = self.deleting.is_some();
        let detail = match &self.pending {
            Some(pending) => quoted(&pending.path),
            None => controls(&self.delete_error),
        };
        let columns = (width_of(&detail) + 6)
            .clamp(52, 96)
            .min(canvas.rect.columns - 4);
        let lines = wrap(&detail, columns - 6);
        let prompt_rows = i32::from(self.pending.is_some());
        let rows = lines.len() as i32 + 5 + prompt_rows;
        let area = center(canvas.rect, columns, rows);
        let title = if self.pending.is_some() {
            "PERMANENT DELETE"
        } else {
            "DELETE FAILED"
        };
        let inner = boxed(canvas, area, title).inset(1, 2);
        if let Some(pending) = &self.pending {
            let prompt = if deleting {
                "Deleting…"
            } else if pending.directory {
                "Delete folder and its contents?"
            } else {
                "Delete this file?"
            };
            put(
                canvas,
                inner.x,
                inner.y,
                &truncate(prompt, inner.columns),
                RED,
                BG,
                true,
            );
        }
        let room = (inner.rows - 1 - prompt_rows).max(0) as usize;
        for (index, line) in lines.iter().take(room).enumerate() {
            put(
                canvas,
                inner.x,
                inner.y + prompt_rows + index as i32,
                line,
                FG,
                BG,
                false,
            );
        }
        self.can_confirm =
            self.pending.is_some() && !deleting && area.rows == rows && inner.columns >= 33;
        if inner.rows > 1 && !deleting {
            let y = inner.y + inner.rows - 1;
            let x = if self.can_confirm {
                put(canvas, inner.x, y, "y delete    ", RED, BG, true)
            } else {
                inner.x
            };
            let hint = if !self.delete_error.is_empty() {
                "esc dismiss"
            } else if self.can_confirm {
                "n / esc cancel"
            } else {
                "esc cancel · resize to confirm"
            };
            put(
                canvas,
                x,
                y,
                &truncate(hint, inner.x + inner.columns - x),
                BLUE,
                BG,
                false,
            );
        }
    }

    /// Applies the answer of a running deletion, once it has one.
    fn poll_deletion(&mut self) {
        let Some(answer) = &self.deleting else {
            return;
        };
        let result = match answer.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("The deletion stopped unexpectedly.".into()),
        };
        self.deleting = None;
        self.ranked = None;
        let pending = self.pending.take();
        self.can_confirm = false;
        match result {
            Ok(()) => match pending.map(|pending| pending.target) {
                Some(Target::Folder(id)) => self.source.scan_mut().remove_folder(id),
                Some(Target::File(file)) => self.source.scan_mut().remove_file(&file),
                None => {}
            },
            Err(error) => {
                // Some of a folder may be gone already: count it again.
                if pending.is_some_and(|pending| pending.directory) {
                    self.restart();
                }
                self.delete_error = error;
            }
        }
    }

    pub fn view(&mut self, buffer: &mut Buffer, now: f64) {
        let mut canvas = Canvas::new(buffer);
        if self.started < 0.0 {
            self.started = now;
            self.started_wall = wall_ms();
        }
        let time = (now - self.started) / 1000.0;
        self.can_confirm = false;
        self.can_select_folder = false;
        let screen = canvas.rect;
        canvas.paint(screen, BG);
        self.poll_deletion();
        if self.pending.is_some() || !self.delete_error.is_empty() {
            self.draw_deletion(&mut canvas);
            return;
        }
        if self.picking {
            self.draw_disks(&mut canvas, screen.inset(1, 3), time, now);
            return;
        }
        let cached_path = self
            .source
            .refresh()
            .map(|_| self.source.scan().rel_of(self.current()));
        self.source.tick(time);
        if cached_path.is_none() && self.source.refresh().is_some() && self.took_seconds >= 0.0 {
            self.started = now;
            self.started_wall = wall_ms();
            self.took_seconds = -1.0;
            self.progress.set(0.0);
        }
        if let Some(path) = cached_path
            && self.source.refresh().is_none()
        {
            // Folder IDs depend on worker order. Follow names back to the deepest surviving folder.
            let scan = self.source.scan();
            self.trail = vec![ROOT];
            for name in path.split('/').filter(|name| !name.is_empty()) {
                let Some(&id) = scan
                    .folder(self.current())
                    .children
                    .iter()
                    .find(|&&id| scan.folder(id).name == name)
                else {
                    break;
                };
                self.trail.push(id);
            }
            self.order.clear();
            self.ranked = None;
            self.files.clear();
        }
        if self.source.refresh().is_none() && self.source.scan().done && self.took_seconds < 0.0 {
            self.took_seconds = time;
        }
        if self.trail.is_empty() {
            self.trail.push(ROOT);
        }
        let folder = self.current();

        let page = screen.inset(1, 3);
        // Short terminals lose the gaps between sections, the one between the stats and the scan
        // line last: without it the scan line reads as part of the stats.
        let gap = i32::from(page.rows >= 34);
        let parts = split(
            page,
            Direction::Rows,
            &[
                1,
                1,
                gap,
                2,
                i32::from(page.rows >= 20),
                1,
                if page.rows >= 26 { 2 } else { 1 },
                1,
                gap,
                -1,
                gap,
                1,
            ],
            0,
        );
        let (header, line, stats, scanning, bar, axis, panels, footer) = (
            parts[0], parts[1], parts[3], parts[5], parts[6], parts[7], parts[9], parts[11],
        );
        // Borders and padding take four rows of the panel; the heading and its rule two more.
        let inside = panels.rows - 6;
        let bottom = if inside >= BOTTOM + 4 { BOTTOM } else { 0 };
        let wide = panels.columns >= 110;
        self.can_select_folder = !self.file_focus && panels.columns >= 46 && inside > bottom;
        self.files = if wide || (self.file_focus && panels.columns >= 28) {
            self.largest_in(folder, inside - bottom)
        } else {
            Vec::new()
        };
        if !self
            .files
            .iter()
            .any(|file| file.path == self.selected_file)
        {
            self.selected_file = self
                .files
                .first()
                .map(|file| file.path.clone())
                .unwrap_or_default();
        }
        // Listing count changes on every apply. Deletions and restarts invalidate explicitly.
        let room = (inside - bottom).max(1);
        let key = (
            folder,
            room,
            self.source.scan().lists,
            self.source.refresh().is_some(),
        );
        if self.ranked != Some(key) {
            self.order = self.rank(folder, room);
            self.ranked = Some(key);
        }
        if !self.chose || !self.order.iter().any(|row| row.key == self.selected) {
            self.selected = self
                .order
                .first()
                .map(|row| row.key.clone())
                .unwrap_or_default();
        }
        for (position, row) in self.order.iter().enumerate() {
            let position = position as f64;
            let slide = spring_of(&mut self.ranks, &row.key, || {
                Spring::new(position, 260.0, 26.0)
            });
            slide.to(position);
            if row.key == self.selected {
                self.selection_row.to(position);
            }
            let value = spring_of(&mut self.bars, &row.key, || Spring::new(0.0, 150.0, 17.0));
            value.to(row.bytes);
            value.update(now);
        }

        self.draw_header(&mut canvas, header, folder, now);
        rule(&mut canvas, line.x, line.y, line.columns);
        self.draw_stats(&mut canvas, stats, folder);
        self.draw_progress(&mut canvas, scanning, now);
        self.draw_stack(&mut canvas, bar, axis, folder);
        if wide {
            let halves = split(panels, Direction::Columns, &[-16, -10], 2);
            self.draw_folders(&mut canvas, halves[0], folder, bottom, now);
            self.draw_files(&mut canvas, halves[1], folder, bottom);
        } else if self.file_focus {
            self.draw_files(&mut canvas, panels, folder, bottom);
        } else {
            self.draw_folders(&mut canvas, panels, folder, bottom, now);
        }
        self.draw_footer(&mut canvas, footer, (now - self.started) / 1000.0);
    }

    fn open(&mut self) -> bool {
        let row = self.order.iter().find(|item| item.key == self.selected);
        let Some(folder) = row.and_then(|row| row.folder).filter(|_| !self.file_focus) else {
            return false;
        };
        self.trail.push(folder);
        self.selected.clear();
        self.chose = false;
        self.files.clear();
        self.selected_file.clear();
        self.selection_row.set(0.0);
        true
    }

    fn back(&mut self) -> bool {
        if self.trail.len() <= 1 {
            if self.disks.is_empty() {
                return false;
            }
            self.source.stop();
            self.picking = true;
            self.started = -1.0;
            return true;
        }
        let left = self.trail.pop().expect("more than one");
        self.selected = self.source.scan().folder(left).path.clone();
        self.chose = true;
        self.files.clear();
        self.selected_file.clear();
        true
    }

    fn picker_key(&mut self, key: Key) -> bool {
        if matches!(key, Key::Enter | Key::Right | Key::Char('l')) {
            let Some(disk) = self.disks.get(self.picked_row) else {
                return false;
            };
            let Some(scan_of) = &self.scan_of else {
                return false;
            };
            // Unmounted or unreadable since the list was made: stay on the picker.
            let Ok(source) = scan_of(&disk.path) else {
                return false;
            };
            self.source = source;
            self.picking = false;
            self.started = -1.0;
            self.restart();
            return true;
        }
        let count = self.disks.len();
        match key {
            Key::Up | Key::Char('k') if count > 0 => {
                self.picked_row = (self.picked_row + count - 1) % count;
                true
            }
            Key::Down | Key::Char('j') if count > 0 => {
                self.picked_row = (self.picked_row + 1) % count;
                true
            }
            _ => false,
        }
    }

    fn begin_delete(&mut self) -> bool {
        if !self.source.live() {
            return false;
        }
        let folder = if !self.file_focus && self.can_select_folder {
            self.order
                .iter()
                .find(|row| row.key == self.selected)
                .and_then(|row| row.folder)
        } else {
            None
        };
        let file = if self.file_focus {
            self.files
                .iter()
                .find(|item| item.path == self.selected_file)
                .cloned()
        } else {
            None
        };
        let scan = self.source.scan();
        let (path, target) = match (folder, file) {
            (Some(id), _) => {
                if scan.folder(id).parent != Some(self.current()) {
                    return false;
                }
                (scan.folder(id).path.clone(), Target::Folder(id))
            }
            (None, Some(file)) => (file.path.clone(), Target::File(file)),
            (None, None) => return false,
        };
        let directory = matches!(target, Target::Folder(_));
        let expected_stamp = self.source.refresh().map(|_| match &target {
            Target::Folder(id) => scan.folder(*id).stamp,
            Target::File(file) => file.stamp,
        });
        match Deletion::prepare(&scan.root().path, &path, directory, expected_stamp) {
            Ok(deletion) => {
                self.pending = Some(Pending {
                    path,
                    directory,
                    target,
                    deletion: Some(deletion),
                });
            }
            Err(error) => self.delete_error = format!("{error:#}"),
        }
        true
    }

    fn confirm_delete(&mut self) {
        let Some(deletion) = self
            .pending
            .as_mut()
            .and_then(|pending| pending.deletion.take())
        else {
            return;
        };
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let _ = sender.send(deletion.run().map_err(|error| format!("{error:#}")));
        });
        self.deleting = Some(receiver);
    }

    pub fn key(&mut self, key: Key) -> Action {
        let redraw = |changed: bool| {
            if changed {
                Action::Redraw
            } else {
                Action::Ignore
            }
        };
        if self.pending.is_some() || !self.delete_error.is_empty() {
            let deleting = self.deleting.is_some();
            if !deleting && matches!(key, Key::Escape | Key::Char('n')) {
                self.pending = None;
                self.delete_error.clear();
                self.can_confirm = false;
                return Action::Redraw;
            }
            if self.pending.is_some() && self.can_confirm && !deleting && key == Key::Char('y') {
                self.confirm_delete();
                return Action::Redraw;
            }
            return Action::Ignore;
        }
        if key == Key::Char('q') {
            return Action::Quit;
        }
        if self.picking {
            return redraw(self.picker_key(key));
        }
        match key {
            Key::Char('r') => {
                self.restart();
                return Action::Redraw;
            }
            Key::Tab => {
                self.file_focus = !self.file_focus;
                return Action::Redraw;
            }
            Key::Char('d') => return redraw(self.begin_delete()),
            Key::Enter | Key::Right | Key::Char('l') => return redraw(self.open()),
            Key::Escape | Key::Backspace | Key::Left | Key::Char('h') => {
                return redraw(self.back());
            }
            _ => {}
        }
        let step: i64 = match key {
            Key::Up | Key::Char('k') => -1,
            Key::Down | Key::Char('j') => 1,
            _ => return Action::Ignore,
        };
        let moved = |length: usize, at: Option<usize>| {
            let at = at.map_or(-1, |at| at as i64);
            (at + step).rem_euclid(length as i64) as usize
        };
        if self.file_focus {
            if self.files.is_empty() {
                return Action::Ignore;
            }
            let at = self
                .files
                .iter()
                .position(|file| file.path == self.selected_file);
            self.selected_file = self.files[moved(self.files.len(), at)].path.clone();
            return Action::Redraw;
        }
        if self.order.is_empty() {
            return Action::Ignore;
        }
        let at = self.order.iter().position(|row| row.key == self.selected);
        self.selected = self.order[moved(self.order.len(), at)].key.clone();
        self.chose = true;
        Action::Redraw
    }

    #[cfg(test)]
    fn source(&self) -> &dyn Source {
        &*self.source
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::screen;
    use crate::demo::Demo;
    use crate::live::Live;
    use ratatui::layout::Rect as Area;
    use std::cell::RefCell;
    use std::fs;
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::time::Duration;

    /// A headless dashboard that steps 33 ms a frame, like the app at 30 fps.
    struct TestApp {
        dashboard: Dashboard,
        buffer: Buffer,
        now: f64,
    }

    impl TestApp {
        fn new(dashboard: Dashboard, columns: u16, rows: u16) -> Self {
            Self {
                dashboard,
                buffer: Buffer::empty(Area::new(0, 0, columns, rows)),
                now: 0.0,
            }
        }

        fn draw(&mut self) {
            self.buffer.reset();
            self.dashboard.view(&mut self.buffer, self.now);
        }

        fn run(&mut self, ms: f64) -> String {
            let mut at = 0.0;
            while at < ms {
                self.now += 33.0;
                self.draw();
                at += 33.0;
            }
            screen(&self.buffer)
        }

        fn press(&mut self, key: Key) {
            self.dashboard.key(key);
        }

        /// Runs frames until `needle` is on screen, waiting for real threads in between.
        fn wait_for(&mut self, needle: &str) -> String {
            let mut screen = self.run(100.0);
            for _ in 0..200 {
                if screen.contains(needle) {
                    break;
                }
                thread::sleep(Duration::from_millis(20));
                screen = self.run(100.0);
            }
            assert!(
                screen.contains(needle),
                "{needle:?} never showed:\n{screen}"
            );
            screen
        }
    }

    fn demo() -> Dashboard {
        Dashboard::new(Box::new(Demo::new(wall_ms())))
    }

    /// Whether some line of `screen` has `parts` in order, with anything between them.
    fn has(screen: &str, parts: &[&str]) -> bool {
        screen.lines().any(|line| {
            let mut rest = line;
            parts.iter().all(|part| match rest.find(part) {
                Some(at) => {
                    rest = &rest[at + part.len()..];
                    true
                }
                None => false,
            })
        })
    }

    #[test]
    fn rankings_survive_idle_frames_but_not_resize_or_restart() {
        let mut app = TestApp::new(demo(), 130, 36);
        app.run(9000.0);
        let key = app.dashboard.ranked.unwrap();
        let rows = app.dashboard.order.as_ptr();
        app.draw();
        assert_eq!(app.dashboard.order.as_ptr(), rows);
        app.buffer = Buffer::empty(Area::new(0, 0, 130, 23));
        app.draw();
        assert_ne!(app.dashboard.ranked.unwrap().1, key.1);
        app.dashboard.restart();
        assert!(app.dashboard.ranked.is_none());
    }

    #[test]
    #[ignore = "run with make bench"]
    fn bench_wide_dashboard() {
        use crate::scan::{Entry, Scan};
        let mut dashboard = demo();
        let scan = dashboard.source.scan_mut();
        *scan = Scan::new("/root", false);
        let folders: Vec<_> = (0..100_000)
            .map(|i| Entry::dir(&format!("d{i}"), 0.0))
            .collect();
        scan.apply("/root", &folders);
        for (i, folder) in folders.iter().enumerate() {
            let bytes = (i * 7919 % 100003 + 1) as f64 * 4096.0;
            scan.apply(
                &format!("/root/{}", folder.name),
                &[Entry::file("f", bytes, 0.0)],
            );
        }
        assert!(scan.done);
        let mut app = TestApp::new(dashboard, 130, 36);
        app.draw();
        for reuse in [false, true] {
            let start = std::time::Instant::now();
            for _ in 0..30 {
                if !reuse {
                    app.dashboard.ranked = None;
                }
                app.now += 33.0;
                app.draw();
                std::hint::black_box(&app.buffer);
            }
            println!(
                "100k folders, reuse={reuse}: {:?}/frame",
                start.elapsed() / 30
            );
        }
    }

    #[test]
    fn sizes_ages_and_long_names_read_the_way_finder_shows_them() {
        assert_eq!(size(129e9), "129 GB");
        assert_eq!(size(83.94e9), "83.9 GB");
        assert_eq!(size(594e6), "594 MB");
        assert_eq!(size(999.7e9), "1.0 TB");
        assert_eq!(size(12.0), "12 B");
        let day = |days: f64, hours: f64| 1_767_225_600_000.0 + days * DAY + hours * 3_600_000.0;
        assert_eq!(age(day(0.0, 0.0), day(0.0, 5.0)), "today");
        assert_eq!(age(day(0.0, 0.0), day(7.0, 0.0)), "7 d");
        assert_eq!(age(day(0.0, 0.0), day(800.0, 0.0)), "2 y");
        assert_eq!(
            middle("Screen Recording 2026-12-02 at 18.42.17.mov", 23),
            "Screen Rec…18.42.17.mov"
        );
        assert_eq!(count(1_847_365.0), "1,847,365");
        assert_eq!(count(97.0), "97");
        assert_eq!(fixed(0.25, 1), "0.3");
    }

    #[test]
    fn paths_in_the_prompt_cant_hide_or_reorder_text() {
        assert_eq!(quoted("/a/b\nc"), "\"/a/b\\nc\"");
        assert_eq!(quoted("x\u{202e}y"), "\"x\\u202ey\"");
        assert_eq!(quoted("say \"hi\""), "\"say \\\"hi\\\"\"");
        assert_eq!(controls("rm: x\u{1b}[2J"), "rm: x\\u001b[2J");
    }

    #[test]
    fn the_demo_scans_a_home_folder_then_opens_library_and_comes_back() {
        let mut app = TestApp::new(demo(), 130, 40);
        let scanning = app.run(3000.0);
        assert!(scanning.contains("● SCANNING"), "{scanning}");
        assert!(scanning.contains("SCANNING    ~/"), "{scanning}");

        let done = app.run(9000.0);
        assert!(done.contains("● DONE"), "{done}");
        assert!(done.contains("372 GB in ~"), "{done}");
        assert!(done.contains("485 GB of 995"), "{done}");
        assert!(done.contains("1,847,365 found"), "{done}");
        assert!(done.contains("Library 35% of used"), "{done}");
        assert!(
            has(&done, &["■ Library", "─", "129 GB", "35%", "412,380"]),
            "{done}"
        );
        assert!(has(&done, &["■ Docker.raw", "64.0 GB", "today"]), "{done}");
        assert!(
            has(&done, &["node_modules · 14 repos", "─", "18.6 GB"]),
            "{done}"
        );
        assert!(has(&done, &["vm images", "─", "18%"]), "{done}");

        app.press(Key::Enter);
        let library = app.run(500.0);
        assert!(library.contains("DISK   /  ~/Library"), "{library}");
        assert!(library.contains("129 GB in ~/Library"), "{library}");
        assert!(library.contains("Containers 51% of used"), "{library}");
        assert!(!library.contains("node_modules"), "{library}");

        app.press(Key::Escape);
        assert!(app.run(500.0).contains("372 GB in ~"));

        app.press(Key::Char('r'));
        assert!(app.run(500.0).contains("● SCANNING"));
    }

    #[test]
    fn a_small_terminal_drops_the_files_panel_and_folds_folders_that_dont_fit() {
        let mut app = TestApp::new(demo(), 80, 24);
        let screen = app.run(12000.0);
        assert!(screen.contains("FOLDERS BY SIZE"), "{screen}");
        assert!(!screen.contains("LARGEST FILES"));
        assert!(has(&screen, &["■ ", " more"]), "{screen}");
        assert!(!screen.contains("d delete"));
        app.press(Key::Char('d'));
        assert!(!app.run(100.0).contains("PERMANENT DELETE"));
        app.press(Key::Tab);
        let files = app.run(100.0);
        assert!(files.contains("▎■ Docker.raw"), "{files}");
        app.press(Key::Tab);
        assert!(app.run(100.0).contains("FOLDERS BY SIZE"));
    }

    #[test]
    fn a_short_terminal_keeps_a_blank_row_between_the_stats_and_the_scan_line() {
        let mut app = TestApp::new(demo(), 160, 30);
        let screen = app.run(3000.0);
        let lines: Vec<&str> = screen.lines().collect();
        let scanning = lines
            .iter()
            .position(|line| line.starts_with("   SCANNING"))
            .expect("a scan line");
        assert!(scanning > 1);
        assert_eq!(lines[scanning - 1].trim(), "");
        assert!(lines[scanning - 2].contains("GB in ~"), "{screen}");
    }

    #[test]
    fn the_picker_lists_disks_scans_the_chosen_one_and_esc_comes_back_to_it() {
        let chosen = Rc::new(RefCell::new(Vec::<String>::new()));
        let disk = |label: &str, used: f64| DiskInfo {
            label: label.into(),
            path: label.into(),
            kind: "ext4".into(),
            total: 500e9,
            used,
            free: 500e9 - used,
        };
        let mut dashboard = demo();
        let seen = Rc::clone(&chosen);
        dashboard.pick(
            vec![disk("~", 52e9), disk("/workspace", 248e9)],
            Box::new(move |path| {
                seen.borrow_mut().push(path.to_string());
                Ok(Box::new(Demo::new(wall_ms())))
            }),
        );
        let mut app = TestApp::new(dashboard, 130, 40);
        let picker = app.run(1000.0);
        assert!(picker.contains("DISK   /  disks"), "{picker}");
        assert!(
            has(
                &picker,
                &[
                    "■ /workspace",
                    "ext4",
                    "─",
                    "248 GB",
                    "252 GB",
                    "500 GB",
                    "50%"
                ]
            ),
            "{picker}"
        );
        assert!(picker.contains("enter scan"));

        app.press(Key::Down);
        app.press(Key::Enter);
        assert_eq!(*chosen.borrow(), ["/workspace"]);
        let scanning = app.run(2000.0);
        assert!(scanning.contains("● SCANNING"), "{scanning}");
        assert!(scanning.contains("esc disks"), "{scanning}");

        app.press(Key::Escape);
        assert!(app.run(300.0).contains("DISK   /  disks"));
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("disk-delete-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.canonicalize().unwrap()
    }

    #[test]
    fn delete_confirms_the_selected_item_rejects_replacements_and_keeps_the_current_scan() {
        let root = temp("flow");
        let folder = root.join("sub");
        let large_file = root.join("keep.bin");
        let small_file = root.join("-delete.bin");
        let original = root.join("original.bin");
        fs::create_dir(&folder).unwrap();
        fs::write(&large_file, vec![0u8; 64 * 1024]).unwrap();
        fs::write(&small_file, vec![0u8; 32 * 1024]).unwrap();
        fs::write(folder.join("nested.txt"), "inside").unwrap();
        let source = Live::with_cache(root.to_string_lossy().into_owned(), None).unwrap();
        let mut app = TestApp::new(Dashboard::new(Box::new(source)), 110, 30);

        let screen = app.wait_for("● DONE");
        let lists = app.dashboard.source().scan().lists;
        let footer = screen
            .lines()
            .position(|line| line.contains("d delete"))
            .expect("a delete hint");
        let fg = |x: u16| app.buffer[(x, footer as u16)].fg;
        assert_ne!(fg(3), fg(6));

        app.press(Key::Char('d'));
        assert!(app.run(100.0).contains("Delete folder and its contents?"));
        app.press(Key::Enter);
        assert!(app.run(100.0).contains("PERMANENT DELETE"));
        assert!(folder.join("nested.txt").exists());
        app.press(Key::Char('n'));

        app.press(Key::Tab);
        assert!(app.run(100.0).contains("▎■ keep.bin"));
        app.press(Key::Down);
        app.press(Key::Char('d'));
        assert!(app.run(100.0).contains("/-delete.bin"));
        fs::rename(&small_file, &original).unwrap();
        fs::write(&small_file, vec![0u8; 48 * 1024]).unwrap();
        app.press(Key::Char('y'));
        app.wait_for("DELETE FAILED");
        assert!(small_file.exists() && original.exists());
        app.press(Key::Escape);

        app.wait_for("● DONE");
        app.press(Key::Char('d'));
        assert!(app.run(100.0).contains("/-delete.bin"));
        app.press(Key::Char('y'));
        app.wait_for("● DONE");
        assert!(!small_file.exists());
        assert!(large_file.exists() && original.exists());
        assert!(!app.run(100.0).contains("-delete.bin"));
        assert_eq!(app.dashboard.source().scan().files, 2);

        app.press(Key::Tab);
        app.run(100.0);
        app.press(Key::Enter);
        assert!(app.run(100.0).contains("/sub"));
        app.press(Key::Tab);
        app.run(100.0);
        app.press(Key::Char('d'));
        assert!(app.run(100.0).contains("/sub/nested.txt"));
        app.press(Key::Char('y'));
        app.wait_for("● DONE");
        for _ in 0..100 {
            if !folder.join("nested.txt").exists() && app.dashboard.source().scan().files == 1 {
                break;
            }
            thread::sleep(Duration::from_millis(20));
            app.run(100.0);
        }
        assert!(!folder.join("nested.txt").exists());
        assert_eq!(app.dashboard.source().scan().files, 1);

        app.press(Key::Tab);
        app.run(100.0);
        app.press(Key::Escape);
        app.run(100.0);
        app.press(Key::Char('d'));
        assert!(app.run(100.0).contains("Delete folder and its contents?"));
        app.press(Key::Char('y'));
        for _ in 0..100 {
            if !folder.exists() {
                break;
            }
            thread::sleep(Duration::from_millis(20));
            app.run(100.0);
        }
        let screen = app.wait_for("● DONE");
        assert!(!folder.exists(), "{screen}");
        assert!(large_file.exists());
        // The same scan, updated in place: nothing was listed again.
        assert_eq!(app.dashboard.source().scan().lists, lists);
        fs::remove_dir_all(root).unwrap();
    }
}
