// The demo: a made-up home folder on a 995 GB disk, scanned at a steady pace so the dashboard can be
// watched filling in. Each folder's size and file count is fixed; what isn't placed by name is
// spread over a few made-up subfolders, as bulk entries that stand for many files at once.

use crate::scan::{Entry, Lister, Scan, join};
use crate::source::{DiskSpace, Source};
use std::collections::HashMap;

const GB: f64 = 1e9;
const DAY: f64 = 86_400_000.0;
const ROOT: &str = "~";
pub const TOTAL: f64 = 995.0 * GB;
pub const FREE: f64 = 485.0 * GB;
// Seconds the demo scan takes, after it starts DELAY seconds in.
const DURATION: f64 = 9.0;
const DELAY: f64 = 0.3;

/// A file placed by name, `at` a path inside its top folder.
struct Big {
    at: &'static str,
    name: &'static str,
    gb: f64,
    days: f64,
}

/// Many files together, `at` a path inside its top folder.
struct Bulk {
    at: String,
    gb: f64,
    files: u64,
    ext: &'static str,
}

struct Top {
    name: &'static str,
    gb: f64,
    files: u64,
    // The extension the rest of its files have.
    ext: &'static str,
    // Where the rest of it goes.
    spread: Vec<String>,
    big: Vec<Big>,
    bulk: Vec<Bulk>,
}

const REPOS: [&str; 14] = [
    "api",
    "web",
    "mobile",
    "dashboard",
    "infra",
    "docs-site",
    "design-system",
    "cli",
    "sdk-js",
    "playground",
    "extension",
    "worker",
    "admin",
    "landing",
];
// node_modules in each repo, in GB: 18.6 together.
const MODULES: [f64; 14] = [
    3.1, 2.6, 2.2, 1.9, 1.6, 1.4, 1.2, 1.1, 0.9, 0.8, 0.6, 0.5, 0.4, 0.3,
];

fn big(at: &'static str, name: &'static str, gb: f64, days: f64) -> Big {
    Big { at, name, gb, days }
}

fn bulk(at: &str, gb: f64, files: u64, ext: &'static str) -> Bulk {
    Bulk {
        at: at.to_string(),
        gb,
        files,
        ext,
    }
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| item.to_string()).collect()
}

fn top(name: &'static str, gb: f64, files: u64, ext: &'static str, spread: &[&str]) -> Top {
    Top {
        name,
        gb,
        files,
        ext,
        spread: strings(spread),
        big: Vec::new(),
        bulk: Vec::new(),
    }
}

fn tops() -> Vec<Top> {
    let library = Top {
        big: vec![big(
            "Containers/com.docker.docker/Data/vms/0/data",
            "Docker.raw",
            64.0,
            0.0,
        )],
        bulk: vec![
            bulk("Caches/com.apple.Safari", 4.1, 21_000, "db"),
            bulk("Caches/Google/Chrome", 9.8, 44_000, "data"),
            bulk("Caches/com.spotify.client", 5.2, 18_000, "file"),
            bulk("Caches/Homebrew", 2.6, 15_000, "tar"),
            bulk("Developer/Xcode/DerivedData/App-abc", 5.6, 38_000, "o"),
            bulk("Developer/Xcode/DerivedData/Widgets-def", 3.3, 23_000, "o"),
        ],
        ..top(
            "Library",
            129.0,
            412_380,
            "plist",
            &[
                "Application Support/Google/Chrome",
                "Application Support/Slack",
                "Application Support/Code/User",
                "Group Containers/group.com.apple.notes",
                "Mail/V10",
                "Messages/Attachments",
                "Developer/CoreSimulator/Devices",
                "Developer/Xcode/iOS DeviceSupport",
                "Containers/com.apple.mail/Data",
                "Mobile Documents/com~apple~CloudDocs",
            ],
        )
    };
    let mut developer_spread: Vec<String> = REPOS
        .iter()
        .map(|repo| format!("{repo}/.git/objects/pack"))
        .collect();
    developer_spread.extend(REPOS[..6].iter().map(|repo| format!("{repo}/src")));
    developer_spread.extend(strings(&[
        "android/sdk/platforms",
        "go/pkg/mod",
        "ml/checkpoints",
    ]));
    let developer = Top {
        name: "Developer",
        gb: 83.9,
        files: 1_284_912,
        ext: "ts",
        big: vec![
            big("models", "llama-3.1-8b-instruct-q4.gguf", 4.9, 12.0),
            big("ml/data", "dataset-train.parquet", 2.4, 1.0),
        ],
        bulk: REPOS
            .iter()
            .zip(MODULES)
            .map(|(repo, gb)| {
                bulk(
                    &format!("{repo}/node_modules"),
                    gb,
                    (gb * 34_000.0).round() as u64,
                    "js",
                )
            })
            .collect(),
        spread: developer_spread,
    };
    let movies = Top {
        big: vec![
            big("", "Screen Recording 2026-12-02 at 18.42.17.mov", 7.8, 7.0),
            big("", "Screen Recording 2026-12-06 at 11.07.54.mov", 4.6, 3.0),
        ],
        ..top(
            "Movies",
            61.7,
            214,
            "mov",
            &[
                "Final Cut Projects/Trip.fcpbundle",
                "iMovie Library.imovielibrary",
                "Screen Studio",
                "Captures",
            ],
        )
    };
    let pictures = Top {
        big: vec![big(
            "Photos Library.photoslibrary/database",
            "Photos.sqlite",
            1.9,
            0.0,
        )],
        ..top(
            "Pictures",
            48.9,
            31_477,
            "heic",
            &[
                "Photos Library.photoslibrary/originals/0",
                "Photos Library.photoslibrary/originals/4",
                "Photos Library.photoslibrary/originals/A",
                "Photos Library.photoslibrary/resources/derivatives",
                "Lightroom",
            ],
        )
    };
    let downloads = Top {
        big: vec![
            big("", "Xcode_16.2.xip", 3.1, 19.0),
            big("", "Docker.dmg", 0.594, 34.0),
        ],
        ..top("Downloads", 23.8, 386, "zip", &["", "installers", "papers"])
    };
    vec![
        library,
        developer,
        movies,
        pictures,
        downloads,
        top(
            "Documents",
            9.3,
            4_812,
            "pdf",
            &["Work", "Taxes", "Notes", "Scans"],
        ),
        top(
            ".npm",
            6.8,
            98_640,
            "tgz",
            &["_cacache/content-v2/sha512", "_cacache/index-v5"],
        ),
        top(
            "Music",
            4.2,
            1_903,
            "m4a",
            &["Music/Media.localized", "Logic"],
        ),
        top(
            ".cache",
            3.1,
            12_544,
            "bin",
            &["huggingface/hub", "pip", "uv"],
        ),
        top("Desktop", 1.4, 97, "png", &["", "Screenshots"]),
    ]
}

/// Every folder of the made-up tree and what it holds, by path.
pub fn build_tree(now: f64) -> HashMap<String, Vec<Entry>> {
    let mut folders: HashMap<String, Vec<Entry>> = HashMap::new();
    folders.insert(ROOT.to_string(), Vec::new());

    fn folder_at<'a>(
        folders: &'a mut HashMap<String, Vec<Entry>>,
        path: &str,
        now: f64,
    ) -> &'a mut Vec<Entry> {
        if !folders.contains_key(path) {
            folders.insert(path.to_string(), Vec::new());
            let slash = path.rfind('/').unwrap_or(0);
            folder_at(folders, &path[..slash], now).push(Entry::dir(&path[slash + 1..], now));
        }
        folders.get_mut(path).expect("just made")
    }
    let path_of = |top: &str, at: &str| {
        if at.is_empty() {
            join(ROOT, top)
        } else {
            join(&join(ROOT, top), at)
        }
    };

    for top in tops() {
        folder_at(&mut folders, &path_of(top.name, ""), now);
        let mut bytes = top.gb * GB;
        let mut files = top.files as i64;
        for big in &top.big {
            let size = (big.gb * GB).round();
            folder_at(&mut folders, &path_of(top.name, big.at), now).push(Entry::file(
                big.name,
                size,
                now - big.days * DAY - 3_600_000.0,
            ));
            bytes -= size;
            files -= 1;
        }
        for bulk in &top.bulk {
            let size = (bulk.gb * GB).round();
            folder_at(&mut folders, &path_of(top.name, &bulk.at), now).push(Entry {
                count: bulk.files,
                ..Entry::file(&format!("files.{}", bulk.ext), size, now - 5.0 * DAY)
            });
            bytes -= size;
            files -= bulk.files as i64;
        }
        // The rest, heavier on the first places.
        let weights: Vec<f64> = (0..top.spread.len())
            .map(|index| 1.0 / (index as f64 + 1.4))
            .collect();
        let sum: f64 = weights.iter().sum();
        let mut placed_bytes = 0.0;
        let mut placed_files = 0;
        for (index, at) in top.spread.iter().enumerate() {
            let last = index == top.spread.len() - 1;
            let share = weights[index] / sum;
            let size = if last {
                bytes - placed_bytes
            } else {
                (bytes * share).round()
            };
            let count = if last {
                files - placed_files
            } else {
                (files as f64 * share).round() as i64
            };
            placed_bytes += size;
            placed_files += count;
            if count > 0 {
                folder_at(&mut folders, &path_of(top.name, at), now).push(Entry {
                    count: count as u64,
                    ..Entry::file(
                        &format!("files.{}", top.ext),
                        size,
                        now - (9.0 + index as f64) * DAY,
                    )
                });
            }
        }
    }
    folders
}

struct Tree(HashMap<String, Vec<Entry>>);

impl Lister for Tree {
    fn list(&self, path: &str) -> Option<Vec<Entry>> {
        self.0.get(path).cloned()
    }
}

pub struct Demo {
    tree: Tree,
    now: f64,
    scan: Scan,
}

impl Demo {
    /// The demo, with file ages counted from `now` (milliseconds since the epoch).
    pub fn new(now: f64) -> Self {
        Self {
            tree: Tree(build_tree(now)),
            now,
            scan: Scan::new(ROOT, true),
        }
    }
}

impl Source for Demo {
    fn live(&self) -> bool {
        false
    }

    fn label(&self) -> &str {
        ROOT
    }

    fn scan(&self) -> &Scan {
        &self.scan
    }

    fn scan_mut(&mut self) -> &mut Scan {
        &mut self.scan
    }

    fn disk(&self) -> DiskSpace {
        DiskSpace {
            total: TOTAL,
            free: FREE,
        }
    }

    fn now(&self) -> f64 {
        self.now
    }

    fn tick(&mut self, time: f64) {
        let rate = self.tree.0.len() as f64 / DURATION;
        let due = ((time - DELAY).max(0.0) * rate).floor() as u64;
        if due > self.scan.lists {
            self.scan.step(&self.tree, (due - self.scan.lists) as usize);
        }
    }

    fn restart(&mut self) {
        self.scan = Scan::new(ROOT, true);
    }

    fn stop(&mut self) {}
}
