// The real filesystem: a pool of threads lists folders, and the main thread only adds what they
// find to the scan, so the screen keeps drawing however slow the disk is.
//
// On a network filesystem such as NFS every stat is a round trip of about a millisecond, so one
// thread at a time crawls. Each worker lists its folders one stat at a time, and the pool keeps
// WORKERS of them going at once.

use crate::disks;
use crate::scan::cache::{self, Preview};
use crate::scan::{Entry, Scan, join};
use crate::source::{DiskSpace, Source, wall_ms};
use anyhow::{Context, Result, anyhow, bail};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

// Waiting on the network costs no CPU, so this doesn't follow the cores. On NFS, 16 workers took
// 97 s for a cache of 128k files, 32 took 44 s, and 64 no less: the server is the limit by then.
const WORKERS: usize = 32;
// The longest a frame spends adding listings to the scan, so a fast disk never stalls drawing.
const BUDGET: Duration = Duration::from_millis(12);

/// A folder's listing: its path and what's in it.
pub type Listing = (String, Vec<Entry>);

#[derive(Default)]
struct Work {
    // Folders to list, deepest found last: workers take from the end.
    paths: Vec<String>,
    busy: usize,
    stopped: bool,
}

struct Shared {
    work: Mutex<Work>,
    ready: Condvar,
}

/// A walk of a folder by a pool of threads. Dropping it stops the walk.
pub struct Crawl {
    shared: Arc<Shared>,
    pub listings: Receiver<Listing>,
}

impl Crawl {
    /// Walks `root` with `workers` threads, which send each folder's listing as they go. A folder's
    /// listing is always sent before the listings of the folders inside it.
    pub fn start(root: &str, workers: usize) -> Result<Self> {
        let device = fs::symlink_metadata(root)
            .with_context(|| format!("can't read {root}"))?
            .dev();
        let shared = Arc::new(Shared {
            work: Mutex::new(Work {
                paths: vec![root.to_string()],
                ..Work::default()
            }),
            ready: Condvar::new(),
        });
        let (sender, listings) = mpsc::channel();
        for _ in 0..workers {
            let shared = Arc::clone(&shared);
            let sender = sender.clone();
            thread::Builder::new()
                .stack_size(256 * 1024)
                .spawn(move || work(&shared, &sender, device))
                .context("couldn't start the scan's threads")?;
        }
        Ok(Self { shared, listings })
    }

    pub fn stop(&self) {
        let mut work = self.shared.work.lock().unwrap_or_else(|e| e.into_inner());
        work.stopped = true;
        work.paths.clear();
        self.shared.ready.notify_all();
    }
}

impl Drop for Crawl {
    fn drop(&mut self) {
        self.stop();
    }
}

fn work(shared: &Shared, sender: &mpsc::Sender<Listing>, device: u64) {
    loop {
        let path = {
            let mut work = shared.work.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if work.stopped {
                    return;
                }
                if let Some(path) = work.paths.pop() {
                    work.busy += 1;
                    break path;
                }
                if work.busy == 0 {
                    // Nothing left to list and nobody listing: the walk is over.
                    shared.ready.notify_all();
                    return;
                }
                work = shared.ready.wait(work).unwrap_or_else(|e| e.into_inner());
            }
        };
        // A folder it can't read lists empty.
        let entries = crate::walk::list(&path, device).unwrap_or_default();
        let folders: Vec<String> = entries
            .iter()
            .filter(|entry| entry.dir)
            .map(|entry| join(&path, &entry.name))
            .collect();
        let gone = sender.send((path, entries)).is_err();
        let mut work = shared.work.lock().unwrap_or_else(|e| e.into_inner());
        work.busy -= 1;
        if gone {
            work.stopped = true;
        }
        work.paths.extend(folders);
        shared.ready.notify_all();
    }
}

/// Adds the listings that have arrived to `scan`, for at most `budget`.
pub fn drain(listings: &Receiver<Listing>, scan: &mut Scan, budget: Duration) {
    let until = Instant::now() + budget;
    loop {
        match listings.try_recv() {
            Ok((path, entries)) => {
                scan.apply(&path, &entries);
            }
            Err(TryRecvError::Empty | TryRecvError::Disconnected) => return,
        }
        if Instant::now() >= until {
            return;
        }
    }
}

pub fn home() -> String {
    std::env::var("HOME")
        .ok()
        .filter(|home| !home.is_empty())
        .unwrap_or_else(|| "/".into())
}

/// "~" for the home folder, "~/x" inside it, the absolute path otherwise.
pub fn label_of(path: &str, home: &str) -> String {
    if path == home {
        return "~".into();
    }
    match path.strip_prefix(&format!("{home}/")) {
        Some(rest) => format!("~/{rest}"),
        None => path.into(),
    }
}

/// `path` made absolute, with `.` and `..` worked out from the names alone, like Node's
/// `path.resolve`: links are kept as they are.
pub fn resolve(path: &str) -> String {
    let base = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let mut out = PathBuf::from("/");
    for component in base.join(path).components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(name) => out.push(name),
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
        }
    }
    out.to_string_lossy().into_owned()
}

pub struct Live {
    root: String,
    label: String,
    scan: Scan,
    crawl: Option<Crawl>,
    cache: Option<PathBuf>,
    loading: Option<(Receiver<Option<Scan>>, Instant)>,
    preview: Option<Scan>,
    saving: Option<thread::JoinHandle<()>>,
}

impl Live {
    /// Starts scanning `path`. Fails here, before the screen opens, when it can't be read.
    pub fn new(path: &str) -> Result<Self> {
        let root = resolve(path);
        let cache = cache::path(&root);
        Self::with_cache(root, cache)
    }

    pub(crate) fn with_cache(root: String, cache: Option<PathBuf>) -> Result<Self> {
        disks::space(&root).with_context(|| format!("can't read {root}"))?;
        let crawl = Crawl::start(&root, WORKERS)?;
        let mut live = Self {
            label: label_of(&root, &home()),
            scan: Scan::new(&root, false),
            crawl: Some(crawl),
            cache,
            loading: None,
            preview: None,
            saving: None,
            root,
        };
        if let Some(path) = live.cache.clone() {
            let root = live.root.clone();
            let (tx, rx) = mpsc::channel();
            let _ = thread::Builder::new().spawn(move || {
                let _ = tx.send(Preview::load(&path, &root));
            });
            live.loading = Some((rx, Instant::now()));
        }
        Ok(live)
    }

    fn finish_save(&mut self) {
        if let Some(handle) = self.saving.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.finish_save();
    }
}

impl Source for Live {
    fn live(&self) -> bool {
        self.preview.is_none()
    }

    fn label(&self) -> &str {
        &self.label
    }

    fn scan(&self) -> &Scan {
        self.preview.as_ref().unwrap_or(&self.scan)
    }

    fn refresh(&self) -> Option<&Scan> {
        self.preview.as_ref().map(|_| &self.scan)
    }

    fn scan_mut(&mut self) -> &mut Scan {
        // Deletions detach folders from the arena. Never resurrect them from a preview.
        self.finish_save();
        if let Some(path) = self.cache.take() {
            let _ = fs::remove_file(path);
        }
        &mut self.scan
    }

    fn disk(&self) -> DiskSpace {
        disks::space(&self.root).map_or_else(DiskSpace::default, |(total, _, free)| DiskSpace {
            total,
            free,
        })
    }

    fn now(&self) -> f64 {
        wall_ms()
    }

    fn tick(&mut self, _time: f64) {
        // Workers are already walking. Don't let a slow cache hold back live results.
        if let Some((rx, started)) = &self.loading {
            match rx.try_recv() {
                Err(TryRecvError::Empty) if started.elapsed() < Duration::from_secs(1) => return,
                Ok(preview) if !self.scan.done => self.preview = preview,
                _ => {}
            }
            self.loading = None;
        }
        if let Some(crawl) = &self.crawl {
            drain(&crawl.listings, &mut self.scan, BUDGET);
            if self.scan.done {
                self.crawl = None;
                self.preview = None;
                if let Some(path) = self.cache.clone() {
                    let preview = Preview::new(&self.scan);
                    self.saving = thread::Builder::new()
                        .spawn(move || {
                            let _ = preview.save(&path);
                        })
                        .ok();
                }
            }
        }
    }

    fn restart(&mut self) {
        self.finish_save();
        self.loading = None;
        self.preview = None;
        self.cache = cache::path(&self.root);
        self.crawl = None;
        self.scan = Scan::new(&self.root, false);
        // A root that can't be listed any more scans as empty.
        self.crawl = Crawl::start(&self.root, WORKERS).ok();
        if self.crawl.is_none() {
            self.scan.apply(&self.root, &[]);
        }
    }

    fn stop(&mut self) {
        self.crawl = None;
    }
}

/// A deletion checked when the prompt opens, and checked again when it runs.
pub struct Deletion {
    pub path: String,
    pub directory: bool,
    root: String,
    base: String,
    target: String,
    device: u64,
    inode: u64,
}

fn real(path: &str) -> Result<String> {
    Ok(fs::canonicalize(path)?.to_string_lossy().into_owned())
}

impl Deletion {
    /// Captures the entry shown in the prompt so confirmation can reject a replacement.
    pub fn prepare(root: &str, path: &str, directory: bool) -> Result<Self> {
        let prefix = join(root, "");
        if !path.starts_with(&prefix) || path == prefix {
            bail!("The item must be inside the scan root.");
        }
        let base = real(root)?;
        let target = join(&base, &path[prefix.len()..]);
        let device = fs::symlink_metadata(&base)?.dev();
        let mut deletion = Self {
            path: path.to_string(),
            directory,
            root: root.to_string(),
            base,
            target,
            device,
            inode: 0,
        };
        deletion.inode = deletion.check()?;
        Ok(deletion)
    }

    /// The target's inode, when it is still what the prompt showed.
    fn check(&self) -> Result<u64> {
        let changed = || anyhow!("The item changed or is outside the scanned filesystem.");
        let stat = fs::symlink_metadata(&self.target)?;
        if stat.file_type().is_symlink()
            || stat.is_dir() != self.directory
            || stat.dev() != self.device
            || real(&self.target)? != self.target
        {
            return Err(changed());
        }
        Ok(stat.ino())
    }

    /// Deletes it, with `rm`, staying on its filesystem.
    pub fn run(&self) -> Result<()> {
        if self.directory {
            let inside =
                |mount: &str, folder: &str| mount == folder || mount.starts_with(&join(folder, ""));
            let mounts = disks::read_mounts().unwrap_or_default();
            if mounts.is_empty()
                || mounts.iter().any(|mount| {
                    inside(&mount.path, &self.target) || inside(&mount.path, &self.path)
                })
            {
                bail!("The folder contains a mount point or its mounts could not be checked.");
            }
        }
        if real(&self.root)? != self.base || self.check()? != self.inode {
            bail!("The item changed after the confirmation prompt opened.");
        }
        let mut rm = Command::new("/bin/rm");
        if self.directory {
            rm.arg("-r").arg(if cfg!(target_os = "macos") {
                "-x"
            } else {
                "--one-file-system"
            });
        }
        let output = rm
            .arg("--")
            .arg(Path::new(&self.target))
            .output()
            .context("couldn't run rm")?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let line = stderr.lines().next().unwrap_or("").trim();
            if line.is_empty() {
                bail!("rm failed with {}", output.status);
            }
            bail!("{line}");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    pub fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "disk-test-{name}-{}-{:?}",
            std::process::id(),
            Instant::now()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir.canonicalize().unwrap()
    }

    /// Walks `root` with a pool of `workers` and returns the finished scan.
    fn scan_of(root: &Path, workers: usize) -> Scan {
        let root = root.to_string_lossy();
        let mut scan = Scan::new(&root, false);
        let crawl = Crawl::start(&root, workers).unwrap();
        for _ in 0..500 {
            drain(&crawl.listings, &mut scan, BUDGET);
            if scan.done {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        scan
    }

    #[test]
    fn links_are_skipped_and_hard_links_count_once() {
        let root = temp("links");
        fs::create_dir(root.join("sub")).unwrap();
        fs::write(root.join("sub/big.bin"), vec![1u8; 64 * 1024]).unwrap();
        fs::hard_link(root.join("sub/big.bin"), root.join("again.bin")).unwrap();
        symlink(root.join("sub"), root.join("link")).unwrap();
        let scan = scan_of(&root, 4);
        assert!(scan.done);
        assert_eq!(scan.files, 1);
        let names: Vec<&str> = scan
            .root()
            .children
            .iter()
            .map(|&id| scan.folder(id).name.as_str())
            .collect();
        assert_eq!(names, ["sub"]);
        assert!(scan.root().bytes >= 64.0 * 1024.0);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn many_workers_listing_at_once_still_put_every_folder_under_its_parent() {
        let root = temp("many");
        let mut files = 0;
        for a in 0..6 {
            for b in 0..6 {
                for c in 0..4 {
                    let folder = root.join(format!("a{a}/b{b}/c{c}"));
                    fs::create_dir_all(&folder).unwrap();
                    fs::write(folder.join("f.txt"), "x").unwrap();
                    files += 1;
                }
            }
        }
        let scan = scan_of(&root, 4);
        assert!(scan.done);
        assert_eq!(scan.files, files);
        assert_eq!(scan.lists, 1 + 6 + 36 + 144);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn paths_are_shown_from_the_home_folder() {
        assert_eq!(label_of("/Users/me", "/Users/me"), "~");
        assert_eq!(label_of("/Users/me/Developer", "/Users/me"), "~/Developer");
        assert_eq!(label_of("/Users/meow", "/Users/me"), "/Users/meow");
    }

    #[test]
    fn paths_resolve_like_node() {
        assert_eq!(resolve("/a/b/../c/./d"), "/a/c/d");
        assert_eq!(resolve("/"), "/");
        assert_eq!(resolve("/.."), "/");
    }

    #[test]
    fn the_live_source_walks_on_worker_threads_and_fills_in_the_scan() {
        let root = temp("live");
        fs::create_dir_all(root.join("a/b")).unwrap();
        fs::write(root.join("a/b/x.bin"), vec![1u8; 8192]).unwrap();
        let mut source = Live::with_cache(root.to_string_lossy().into_owned(), None).unwrap();
        for _ in 0..200 {
            source.tick(0.0);
            if source.scan().done {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(source.scan().done);
        assert_eq!(source.scan().files, 1);
        let names: Vec<&str> = source
            .scan()
            .largest()
            .iter()
            .map(|file| file.name.as_str())
            .collect();
        assert_eq!(names, ["x.bin"]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cached_scan_is_read_only_until_refreshed_and_replaced() {
        let dir = temp("preview");
        let root = dir.join("root");
        let path = dir.join("cache");
        fs::create_dir_all(root.join("node_modules")).unwrap();
        fs::write(root.join("node_modules/old"), vec![1; 8192]).unwrap();
        let old = scan_of(&root, 1);
        Preview::new(&old).save(&path).unwrap();
        let root = root.to_string_lossy().into_owned();
        assert!(Preview::load(&path, "/elsewhere").is_none());
        fs::remove_dir_all(join(&root, "node_modules")).unwrap();
        fs::write(join(&root, "new"), vec![1; 4096]).unwrap();
        let mut source = Live::with_cache(root.clone(), Some(path.clone())).unwrap();
        // Hold the live listings back until we've inspected the preview.
        let crawl = source.crawl.take();
        for _ in 0..100 {
            source.tick(0.0);
            if source.refresh().is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert!(!source.live());
        assert_eq!(source.scan().largest(), old.largest());
        assert_eq!(source.scan().root().kinds, old.root().kinds);
        assert_eq!(
            source.scan().folder(source.scan().reclaimable[0]).reclaim,
            Some("node_modules")
        );
        source.crawl = crawl;
        for _ in 0..100 {
            source.tick(0.0);
            if source.live() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert!(source.live() && source.scan().done);
        assert_eq!(source.scan().largest()[0].name, "new");
        source.finish_save();
        assert_eq!(
            Preview::load(&path, &root).unwrap().largest(),
            source.scan().largest()
        );
        source.scan_mut();
        assert!(!path.exists());
        fs::write(&path, b"broken").unwrap();
        assert!(Preview::load(&path, &root).is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_deletion_refuses_paths_outside_the_root_and_replaced_items() {
        let root = temp("prepare");
        let root_text = root.to_string_lossy().into_owned();
        fs::write(root.join("a.bin"), "a").unwrap();
        assert!(Deletion::prepare(&root_text, "/etc/passwd", false).is_err());
        assert!(Deletion::prepare(&root_text, &join(&root_text, ""), true).is_err());
        let path = join(&root_text, "a.bin");
        // A file isn't a folder.
        assert!(Deletion::prepare(&root_text, &path, true).is_err());
        let deletion = Deletion::prepare(&root_text, &path, false).unwrap();
        fs::rename(root.join("a.bin"), root.join("b.bin")).unwrap();
        fs::write(root.join("a.bin"), "replaced").unwrap();
        assert!(deletion.run().is_err());
        assert!(root.join("a.bin").exists());
        let deletion = Deletion::prepare(&root_text, &path, false).unwrap();
        deletion.run().unwrap();
        assert!(!root.join("a.bin").exists());
        fs::remove_dir_all(root).unwrap();
    }
}
