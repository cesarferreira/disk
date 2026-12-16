mod canvas;
mod dashboard;
mod demo;
mod disks;
mod live;
mod motion;
mod record;
mod scan;
mod source;
mod update;
mod walk;
mod watch;

use anyhow::Result;
use clap::{Parser, Subcommand};
use dashboard::{Action, Dashboard, Key};
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use source::Source;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const FPS: u64 = 30;

#[derive(Parser, Debug)]
#[command(
    name = "disk",
    version,
    about = "See what is filling your disk, while it scans",
    long_about = "See what is filling your disk, while it scans.\n\n\
                  Without a path, opens on your disks: pick one to scan. With a path, scans it.\n\
                  You can delete verified items while cached results refresh in the background.\n\
                  On supported local disks, changes refresh automatically while disk is open.\n\
                  Shows folders by size, the largest files, and what could be deleted because\n\
                  it rebuilds on its own.",
    after_help = "Keys: ↑/↓ or k/j select, enter opens a folder, tab switches between folders and\n      \
                  files, d permanently deletes the selected item after confirmation (y),\n      \
                  esc goes back, r forces a full rescan, q quits.",
    args_conflicts_with_subcommands = true
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,

    /// Folder to scan. Without one, disk opens on the disk picker
    path: Option<PathBuf>,

    /// Replay a scripted scan of a made-up home folder instead
    #[arg(long, conflicts_with = "path")]
    demo: bool,

    /// Write a scripted session's frames as JSON lines for scripts/gif.py, then exit
    #[arg(long, value_name = "FILE", hide = true)]
    record: Option<PathBuf>,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Upgrade disk to the latest release, the same way it was installed
    Update,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if let Some(Command::Update) = cli.command {
        return update::run();
    }
    if let Some(path) = cli.record {
        return record::frames(&path);
    }
    let demo = Box::new(demo::Demo::new(source::wall_ms()));
    let mut dashboard = if cli.demo {
        Dashboard::new(demo)
    } else if let Some(path) = cli.path {
        let path = path.to_string_lossy();
        match live::Live::new(&path) {
            Ok(live) => Dashboard::new(Box::new(live)),
            Err(error) => {
                eprintln!("disk: {error:#}");
                std::process::exit(1);
            }
        }
    } else {
        let mounts = disks::read_mounts().unwrap_or_else(|| {
            vec![disks::Mount {
                device: String::new(),
                path: "/".into(),
                kind: String::new(),
            }]
        });
        let mut dashboard = Dashboard::new(demo);
        dashboard.pick(
            disks::list_disks(&live::home(), &mounts),
            Box::new(|path| Ok(Box::new(live::Live::new(path)?) as Box<dyn Source>)),
        );
        dashboard
    };
    if let Some(newer) = update::spawn_check() {
        dashboard.watch_updates(newer);
    }
    run(dashboard)
}

fn key_of(code: KeyCode) -> Option<Key> {
    Some(match code {
        KeyCode::Up => Key::Up,
        KeyCode::Down => Key::Down,
        KeyCode::Left => Key::Left,
        KeyCode::Right => Key::Right,
        KeyCode::Enter => Key::Enter,
        KeyCode::Esc => Key::Escape,
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Tab | KeyCode::BackTab => Key::Tab,
        KeyCode::Char(character) => Key::Char(character),
        _ => return None,
    })
}

fn run(mut dashboard: Dashboard) -> Result<()> {
    let mut terminal = ratatui::init();
    let started = Instant::now();
    let frame = Duration::from_millis(1000 / FPS);
    let result = (|| -> Result<()> {
        loop {
            let drawn = Instant::now();
            let now = started.elapsed().as_secs_f64() * 1000.0;
            terminal.draw(|f| dashboard.view(f.buffer_mut(), now))?;
            let deadline = drawn + frame;
            while let Some(left) = deadline.checked_duration_since(Instant::now()) {
                if !event::poll(left)? {
                    break;
                }
                let Event::Key(press) = event::read()? else {
                    continue;
                };
                if press.kind == KeyEventKind::Release {
                    continue;
                }
                if press.code == KeyCode::Char('c')
                    && press.modifiers.contains(KeyModifiers::CONTROL)
                {
                    return Ok(());
                }
                let Some(key) = key_of(press.code) else {
                    continue;
                };
                if let Action::Quit = dashboard.key(key) {
                    return Ok(());
                }
            }
        }
    })();
    ratatui::restore();
    result
}
