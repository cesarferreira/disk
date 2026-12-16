// The real filesystem: a pool of threads lists folders, and the main thread only adds what they
// find to the scan, so the screen keeps drawing however slow the disk is.
//
// On a network filesystem such as NFS every stat is a round trip of about a millisecond, so one
// thread at a time crawls. The same pool shares both folders and slow batches of metadata.

use crate::disks;
use crate::scan::cache::{self, Preview};
use crate::scan::{Entry, Id, Scan, join};
use crate::source::{DiskSpace, Source, wall_ms};
use crate::watch::Watch;
use anyhow::{Context, Result, anyhow, bail};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

// Waiting on the network costs no CPU, so this doesn't follow the cores. On NFS, 16 workers took
// 97 s for a cache of 128k files, 32 took 44 s, and 64 no less: the server is the limit by then.
const WORKERS: usize = 32;
// The longest a frame spends adding listings to the scan, so a fast disk never stalls drawing.
const BUDGET: Duration = Duration::from_millis(12);

/// A folder's listing: its path and what's in it.
pub type Listing = (String, Vec<Entry>);

struct Replay {
    previous: Arc<Scan>,
    folders: HashMap<String, Id>,
}

struct Walker {
    replay: Option<Replay>,
    watch: Option<Arc<Watch>>,
    incomplete: Arc<AtomicBool>,
    device: u64,
    stopped: Arc<AtomicBool>,
    sender: mpsc::SyncSender<Listing>,
}

/// A walk of a folder by a pool of threads. Dropping it stops the walk.
pub struct Crawl {
    incomplete: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
    pub listings: Receiver<Listing>,
}

impl Crawl {
    #[cfg(test)]
    pub fn start(root: &str, workers: usize) -> Result<Self> {
        Self::begin(root, workers, None, None)
    }

    fn begin(
        root: &str,
        workers: usize,
        watch: Option<Arc<Watch>>,
        reuse: Option<(Arc<Scan>, HashSet<String>)>,
    ) -> Result<Self> {
        let device = fs::symlink_metadata(root)
            .with_context(|| format!("can't read {root}"))?
            .dev();
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(workers)
            .build()
            .context("couldn't start the scan's threads")?;
        // Replaying snapshots can outpace the 12 ms/frame consumer, especially in a prompt.
        let (sender, listings) = mpsc::sync_channel(256);
        let stopped = Arc::new(AtomicBool::new(false));
        let incomplete = Arc::new(AtomicBool::new(false));
        let mut walker = Walker {
            device,
            stopped: stopped.clone(),
            sender,
            watch,
            incomplete: incomplete.clone(),
            replay: None,
        };
        let path = root.to_owned();
        pool.spawn(move || {
            walker.replay = reuse.map(|(previous, dirty)| Replay {
                folders: previous.reusable(&dirty),
                previous,
            });
            Arc::new(walker).visit(path);
        });
        Ok(Self {
            stopped,
            listings,
            incomplete,
        })
    }
}

impl Drop for Crawl {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
    }
}

impl Walker {
    fn visit(self: Arc<Self>, path: String) {
        if self.stopped.load(Ordering::Relaxed) {
            return;
        }
        let cached = self
            .replay
            .as_ref()
            .and_then(|old| old.folders.get(&path).map(|&id| old.previous.replay(id)));
        let entries = cached.unwrap_or_else(|| {
            if !self.incomplete.load(Ordering::Relaxed)
                && self.watch.as_ref().is_some_and(|w| !w.add(&path))
            {
                self.incomplete.store(true, Ordering::Relaxed);
            }
            crate::walk::list(&path, self.device, &self.stopped).unwrap_or_default()
        });
        let folders: Vec<_> = entries
            .iter()
            .filter(|entry| entry.dir)
            .map(|entry| join(&path, &entry.name))
            .collect();
        // Send the parent first so apply() knows every child before its listing arrives.
        if self.sender.send((path, entries)).is_err() {
            return;
        }
        for folder in folders {
            if self.stopped.load(Ordering::Relaxed) {
                break;
            }
            let walker = self.clone();
            rayon::spawn(move || walker.visit(folder));
        }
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
    detached: bool,
    loading: Option<(Receiver<Option<Scan>>, Instant)>,
    preview: Option<Arc<Scan>>,
    watch: Option<Arc<Watch>>,
    last_check: Instant,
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
        let watch = Watch::new(&root);
        let crawl = Crawl::begin(&root, WORKERS, watch.clone(), None)?;
        let mut live = Self {
            label: label_of(&root, &home()),
            scan: Scan::new(&root, false),
            crawl: Some(crawl),
            cache,
            detached: false,
            loading: None,
            preview: None,
            watch,
            last_check: Instant::now(),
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

    fn check_changes(&mut self) {
        let Some(watch) = &self.watch else { return };
        self.last_check = Instant::now();
        let dirty = watch.changes(self.cache.as_deref());
        if dirty.as_ref().is_some_and(HashSet::is_empty) {
            return;
        }
        if dirty.is_none() {
            // The event stream has a gap. Start watching again before walking from scratch.
            self.watch = Watch::new(&self.root);
        }
        let previous = Arc::new(std::mem::replace(
            &mut self.scan,
            Scan::new(&self.root, false),
        ));
        let reuse = dirty.map(|paths| (previous.clone(), paths));
        match Crawl::begin(&self.root, WORKERS, self.watch.clone(), reuse) {
            Ok(crawl) => {
                self.detached = false;
                self.preview = Some(previous);
                self.crawl = Some(crawl);
            }
            Err(_) => {
                self.scan = Arc::into_inner(previous).expect("walk never started");
                self.watch = None;
            }
        }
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
        true
    }

    fn label(&self) -> &str {
        &self.label
    }

    fn scan(&self) -> &Scan {
        self.preview.as_deref().unwrap_or(&self.scan)
    }

    fn refresh(&self) -> Option<&Scan> {
        self.preview.as_ref().map(|_| &self.scan)
    }

    fn scan_mut(&mut self) -> &mut Scan {
        // Deletions detach folders from the arena. Never resurrect them from a preview.
        self.finish_save();
        if let Some(path) = &self.cache {
            let _ = fs::remove_file(path);
        }
        if let Some(mut preview) = self.preview.take() {
            // The target IDs belong to the displayed tree, not the new one. Discard any
            // pre-delete listings (including queued replays) and rebuild behind that view.
            self.restart();
            if Arc::get_mut(&mut preview).is_none() {
                preview = Arc::new(preview.summary());
            }
            return Arc::get_mut(self.preview.insert(preview)).expect("exclusive preview");
        }
        self.detached = true;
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
        if self.crawl.is_none() && self.scan.done && self.preview.is_some() {
            // Restart after a deletion couldn't reopen the root.
            self.preview = None;
        }
        if self.crawl.is_none()
            && self.scan.done
            && self.last_check.elapsed() >= Duration::from_secs(2)
            && self
                .saving
                .as_ref()
                .is_none_or(thread::JoinHandle::is_finished)
        {
            self.check_changes();
            return;
        }
        // Workers are already walking. Don't let a slow cache hold back live results.
        if let Some((rx, started)) = &self.loading {
            match rx.try_recv() {
                Err(TryRecvError::Empty) if started.elapsed() < Duration::from_secs(1) => return,
                Ok(preview) if !self.scan.done => self.preview = preview.map(Arc::new),
                _ => {}
            }
            self.loading = None;
        }
        if let Some(crawl) = &self.crawl {
            drain(&crawl.listings, &mut self.scan, BUDGET);
            if self.scan.done {
                if crawl.incomplete.load(Ordering::Relaxed) {
                    self.watch = None;
                }
                self.last_check = Instant::now();
                self.crawl = None;
                self.preview = None;
                if let Some(path) = self.cache.clone().filter(|_| !self.detached) {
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
        self.detached = false;
        self.crawl = None;
        self.scan = Scan::new(&self.root, false);
        // A root that can't be listed any more scans as empty.
        self.watch = Watch::new(&self.root);
        self.crawl = Crawl::begin(&self.root, WORKERS, self.watch.clone(), None).ok();
        if self.crawl.is_none() {
            self.scan.apply(&self.root, &[]);
        }
    }

    fn stop(&mut self) {
        self.crawl = None;
        self.watch = None;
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
    expected_stamp: Option<u64>,
}

fn real(path: &str) -> Result<String> {
    Ok(fs::canonicalize(path)?.to_string_lossy().into_owned())
}

impl Deletion {
    /// Captures the entry shown in the prompt so confirmation can reject a replacement.
    pub fn prepare(
        root: &str,
        path: &str,
        directory: bool,
        expected_stamp: Option<u64>,
    ) -> Result<Self> {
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
            expected_stamp,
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
        if self
            .expected_stamp
            .is_some_and(|stamp| stamp != crate::walk::stamp(&stat))
        {
            bail!("The item changed since the cached scan. Wait for fresh results and try again.");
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
    fn cached_scan_is_available_until_refreshed_and_replaced() {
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
        assert!(source.live() && source.refresh().is_some());
        assert_eq!(source.scan().largest(), old.largest());
        assert_eq!(source.scan().root().kinds, old.root().kinds);
        assert_eq!(
            source.scan().folder(source.scan().reclaimable[0]).reclaim,
            Some("node_modules")
        );
        source.crawl = crawl;
        for _ in 0..100 {
            source.tick(0.0);
            if source.refresh().is_none() {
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

    fn finish(source: &mut Live) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !source.scan.done {
            assert!(Instant::now() < deadline, "scan timed out");
            source.tick(0.0);
            thread::sleep(Duration::from_millis(2));
        }
        source.finish_save();
    }

    #[test]
    fn incremental_scan_reads_changed_folders_and_replays_clean_ones() {
        let root = temp("incremental");
        for name in ["changed", "clean"] {
            fs::create_dir(root.join(name)).unwrap();
            fs::write(root.join(name).join("file"), "x").unwrap();
        }
        let old = Arc::new(scan_of(&root, 4));
        // A deliberately unreported change proves the clean listing isn't read again.
        fs::remove_file(root.join("clean/file")).unwrap();
        fs::write(root.join("changed/file"), vec![7; 65536]).unwrap();
        fs::create_dir(root.join("changed/new")).unwrap();
        fs::write(root.join("changed/new/extra"), "x").unwrap();
        let root = root.to_string_lossy();
        let dirty = HashSet::from([join(&root, "changed")]);
        let crawl = Crawl::begin(&root, 4, None, Some((old, dirty))).unwrap();
        let mut fresh = Scan::new(&root, false);
        for (path, entries) in &crawl.listings {
            assert!(fresh.apply(&path, &entries));
        }
        assert!(fresh.done);
        assert_eq!(fresh.files, 3);
        assert_eq!(fresh.largest()[0].path, join(&root, "changed/file"));
        assert!(fresh.largest()[0].bytes >= 65536.0);
        fs::remove_dir_all(root.as_ref()).unwrap();
    }

    #[test]
    #[ignore = "run with make bench"]
    fn bench_incremental_refresh() {
        let root = temp("bench-refresh");
        for i in 0..256 {
            let dir = root.join(i.to_string());
            fs::create_dir(&dir).unwrap();
            for j in 0..100 {
                fs::File::create(dir.join(format!("{j}.rs"))).unwrap();
            }
        }
        let old = Arc::new(scan_of(&root, WORKERS));
        fs::write(root.join("0/new"), "new").unwrap();
        let path = root.to_string_lossy();
        for incremental in [false, true] {
            let mut times = Vec::new();
            for _ in 0..5 {
                let reuse = incremental.then(|| (old.clone(), HashSet::from([join(&path, "0")])));
                let start = Instant::now();
                let mut scan = Scan::new(&path, false);
                let crawl = Crawl::begin(&path, WORKERS, None, reuse).unwrap();
                for (path, entries) in &crawl.listings {
                    scan.apply(&path, &entries);
                }
                times.push(start.elapsed());
                assert!(scan.done && scan.files == 25601);
            }
            times.sort();
            println!(
                "256 folders, 1 dirty, incremental={incremental}: {:?} median",
                times[2]
            );
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn watcher_detects_in_place_writes_and_ignores_preview_saves() {
        let root = temp("watch");
        let file = root.join("file");
        fs::write(&file, "x").unwrap();
        let mut live = Live::with_cache(
            root.to_string_lossy().into_owned(),
            Some(root.join("cache")),
        )
        .unwrap();
        finish(&mut live);
        if live.watch.is_none() {
            // Network mounts and hosts without filesystem notifications use explicit rescans.
            fs::remove_dir_all(root).unwrap();
            return;
        }
        live.check_changes();
        assert!(live.crawl.is_none());
        fs::write(&file, vec![1; 65536]).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while live.crawl.is_none() {
            assert!(Instant::now() < deadline, "write was not observed");
            thread::sleep(Duration::from_millis(20));
            live.check_changes();
        }
        assert!(live.live() && live.refresh().is_some());
        finish(&mut live);
        assert!(live.refresh().is_none());
        assert!(live.scan.root().bytes >= 65536.0);
        live.check_changes();
        assert!(live.crawl.is_none());
        live.stop();
        assert!(live.watch.is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn deleting_from_a_preview_discards_pre_delete_results_and_rewrites_the_cache() {
        let dir = temp("preview-delete");
        let root = dir.join("root");
        let cache = dir.join("cache");
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("large"), vec![1; 65536]).unwrap();
        fs::write(root.join("sub/item"), vec![2; 4096]).unwrap();
        let root_text = root.to_string_lossy().into_owned();
        let mut source = Live::with_cache(root_text.clone(), Some(cache.clone())).unwrap();
        finish(&mut source);
        for directory in [false, true] {
            // Simulate the queued walk having already seen the item while the prompt is up.
            let preview = Preview::load(&cache, &root_text).unwrap();
            source.preview = Some(Arc::new(preview));
            // Incremental workers can still hold an Arc to the displayed tree.
            let worker = directory.then(|| source.preview.clone().unwrap());
            let scan = source.scan();
            let before = scan.files;
            let folder = scan.root().children[0];
            let file = scan.largest()[0].clone();
            let (path, stamp) = if directory {
                (&scan.folder(folder).path, scan.folder(folder).stamp)
            } else {
                (&file.path, file.stamp)
            };
            let deletion = Deletion::prepare(&root_text, path, directory, Some(stamp)).unwrap();
            deletion.run().unwrap();
            if directory {
                source.scan_mut().remove_folder(folder);
            } else {
                source.scan_mut().remove_file(&file);
            }
            assert!(!cache.exists());
            assert_eq!(source.scan().files, before - 1);
            if let Some(worker) = worker {
                assert_eq!(worker.files, before);
            }
            assert!(!source.scan().largest().contains(&file));
            let bytes = source.scan().root().bytes;
            finish(&mut source);
            assert!(source.refresh().is_none());
            assert_eq!(source.scan().files, before - 1);
            assert_eq!(source.scan().root().bytes, bytes);
            assert_eq!(Preview::load(&cache, &root_text).unwrap().files, before - 1);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cached_deletion_rejects_replacements_before_and_after_the_prompt() {
        let root = temp("stale");
        let text = root.to_string_lossy();
        for directory in [false, true] {
            let path = join(&text, if directory { "folder" } else { "file" });
            let create = || {
                if directory {
                    fs::create_dir(&path).unwrap()
                } else {
                    fs::write(&path, "same").unwrap()
                }
            };
            create();
            let stamp = crate::walk::stamp(&fs::symlink_metadata(&path).unwrap());
            let prepare = || Deletion::prepare(&text, &path, directory, Some(stamp));
            let pending = prepare().unwrap();
            fs::rename(&path, format!("{path}.original")).unwrap();
            create();
            assert!(prepare().is_err());
            assert!(pending.run().is_err());
            assert!(Path::new(&path).exists());
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_deletion_refuses_paths_outside_the_root_and_replaced_items() {
        let root = temp("prepare");
        let root_text = root.to_string_lossy().into_owned();
        fs::write(root.join("a.bin"), "a").unwrap();
        assert!(Deletion::prepare(&root_text, "/etc/passwd", false, None).is_err());
        assert!(Deletion::prepare(&root_text, &join(&root_text, ""), true, None).is_err());
        let path = join(&root_text, "a.bin");
        // A file isn't a folder.
        assert!(Deletion::prepare(&root_text, &path, true, None).is_err());
        let deletion = Deletion::prepare(&root_text, &path, false, None).unwrap();
        fs::rename(root.join("a.bin"), root.join("b.bin")).unwrap();
        fs::write(root.join("a.bin"), "replaced").unwrap();
        assert!(deletion.run().is_err());
        assert!(root.join("a.bin").exists());
        let deletion = Deletion::prepare(&root_text, &path, false, None).unwrap();
        deletion.run().unwrap();
        assert!(!root.join("a.bin").exists());
        fs::remove_dir_all(root).unwrap();
    }
}
