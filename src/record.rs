// Dumps a made-up session frame by frame as JSON lines of cells: what scripts/gif.py draws. It opens
// on a picker of made-up disks, scans the --demo home folder, and looks inside Library. Nothing on
// this machine is read. The clock is pinned so the timestamps in the GIF read like an afternoon.

use crate::dashboard::{Dashboard, Key};
use crate::demo::{Demo, FREE, TOTAL};
use crate::disks::DiskInfo;
use anyhow::{Context, Result};
use chrono::{Local, TimeZone};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};
use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

const COLUMNS: u16 = 130;
const ROWS: u16 = 40;
const SECONDS: u32 = 23;
const FPS: u32 = 12;
const TB: f64 = 1e12;
// Browse the disks and pick your home folder; once the scan is done, open Library, look around,
// and come back.
const PRESSES: [(f64, Key); 10] = [
    (0.9, Key::Down),
    (1.5, Key::Down),
    (2.1, Key::Up),
    (2.7, Key::Up),
    (3.4, Key::Enter),
    (14.5, Key::Enter),
    (16.0, Key::Down),
    (16.6, Key::Down),
    (18.5, Key::Escape),
    (19.5, Key::Down),
];

fn disk(label: &str, path: &str, kind: &str, total: f64, used: f64, free: f64) -> DiskInfo {
    DiskInfo {
        label: label.into(),
        path: path.into(),
        kind: kind.into(),
        total,
        used,
        free,
    }
}

fn color(color: Color) -> String {
    match color {
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        _ => "default".into(),
    }
}

fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn line_of(buffer: &Buffer) -> String {
    let rows: Vec<String> = (0..ROWS)
        .map(|y| {
            let cells: Vec<String> = (0..COLUMNS)
                .map(|x| {
                    let cell = &buffer[(x, y)];
                    format!(
                        "[{},{},{},{}]",
                        quoted(cell.symbol()),
                        quoted(&color(cell.fg)),
                        quoted(&color(cell.bg)),
                        cell.modifier.contains(Modifier::BOLD)
                    )
                })
                .collect();
            format!("[{}]", cells.join(","))
        })
        .collect();
    format!("[{}]", rows.join(","))
}

pub fn frames(path: &Path) -> Result<()> {
    let pinned = Local
        .with_ymd_and_hms(2026, 12, 9, 13, 35, 4)
        .single()
        .context("couldn't pin the clock")?
        .timestamp_millis() as f64;
    let mut dashboard = Dashboard::new(Box::new(Demo::new(pinned)));
    dashboard.pin_clock(pinned);
    dashboard.pick(
        vec![
            disk("~", "/Users/you", "apfs", TOTAL, TOTAL - FREE, FREE),
            disk(
                "/Volumes/Archive",
                "/Volumes/Archive",
                "apfs",
                4.0 * TB,
                2.9 * TB,
                1.1 * TB,
            ),
            disk(
                "/Volumes/Backup",
                "/Volumes/Backup",
                "hfs",
                2.0 * TB,
                1.62 * TB,
                0.38 * TB,
            ),
            disk(
                "/Volumes/SD Card",
                "/Volumes/SD Card",
                "exfat",
                0.256 * TB,
                0.081 * TB,
                0.175 * TB,
            ),
        ],
        Box::new(move |_| Ok(Box::new(Demo::new(pinned)))),
    );
    let mut buffer = Buffer::empty(Rect::new(0, 0, COLUMNS, ROWS));
    let file = File::create(path).with_context(|| format!("couldn't write {}", path.display()))?;
    let mut out = BufWriter::new(file);
    let mut presses = PRESSES.iter().peekable();
    let step = 1000.0 / FPS as f64;
    let mut now = 0.0;
    dashboard.view(&mut buffer, now);
    for index in 0..SECONDS * FPS {
        let target = index as f64 * step;
        while now < target {
            now += (target - now).min(33.0);
            while let Some((_, key)) = presses.next_if(|(at, _)| at * 1000.0 <= now) {
                dashboard.key(*key);
            }
            buffer.reset();
            dashboard.view(&mut buffer, now);
        }
        writeln!(out, "{}", line_of(&buffer))?;
    }
    out.flush()?;
    Ok(())
}
