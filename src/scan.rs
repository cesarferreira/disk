// The scan: the tree of folders and their running totals, built one folder listing at a time so
// every number grows while it runs. Listings come from a walk on worker threads (`apply`), or, for
// the demo, from a lister it calls itself (`step`). Each folder retains a compact snapshot of its
// files so deletions can update the totals and largest files without walking the filesystem again.
//
// Folders live in one arena and refer to each other by index; a deleted folder stays in the arena,
// detached from its parent.

use std::collections::{BTreeMap, HashMap, HashSet};

pub mod cache;

pub type Id = usize;
/// A file with more than one hard link: its device and inode. The same key is the same file.
pub type Link = (u64, u64);

pub const ROOT: Id = 0;

/// One thing in a folder. `count` > 1 stands for that many files together (the demo uses it).
#[derive(Clone, Debug)]
pub struct Entry {
    pub stamp: u64,
    pub name: String,
    pub dir: bool,
    pub bytes: f64,
    // Milliseconds since the epoch.
    pub mtime: f64,
    pub count: u64,
    pub link: Option<Link>,
}

impl Entry {
    pub fn file(name: &str, bytes: f64, mtime: f64) -> Self {
        Self {
            name: name.to_string(),
            stamp: 0,
            dir: false,
            bytes,
            mtime,
            count: 1,
            link: None,
        }
    }

    pub fn dir(name: &str, mtime: f64) -> Self {
        Self {
            name: name.to_string(),
            stamp: 0,
            dir: true,
            bytes: 0.0,
            mtime,
            count: 1,
            link: None,
        }
    }
}

/// Where entries come from: the real filesystem or the demo's made-up one.
pub trait Lister {
    /// The entries in `path`, or None when it can't be read.
    fn list(&self, path: &str) -> Option<Vec<Entry>>;
}

pub const KINDS: [&str; 6] = [
    "code + deps",
    "vm images",
    "video",
    "photos",
    "caches",
    "other",
];
pub const CODE_KIND: usize = 0;
pub const VM_KIND: usize = 1;
pub const VIDEO_KIND: usize = 2;
pub const PHOTO_KIND: usize = 3;
pub const CACHE_KIND: usize = 4;
pub const OTHER_KIND: usize = 5;

/// What a folder's contents are, inherited by everything inside it unless a folder says otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tag {
    Code,
    Cache,
    Photos,
}

#[derive(Clone, Debug)]
pub struct Folder {
    pub stamp: u64,
    pub name: String,
    pub path: String,
    pub parent: Option<Id>,
    pub bytes: f64,
    pub files: i64,
    // Bytes per kind, in KINDS order.
    pub kinds: [f64; 6],
    pub children: Vec<Id>,
    pub listed: bool,
    pub done: bool,
    // Child folders not done yet, plus one until this folder is listed.
    pending: i64,
    pub tag: Option<Tag>,
    // What it is, when deleting it is safe because it rebuilds on its own.
    pub reclaim: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FileInfo {
    pub stamp: u64,
    pub name: String,
    pub path: String,
    pub bytes: f64,
    pub mtime: f64,
    // The scan root's child it lives in.
    pub top: String,
    pub folder: Id,
    pub link: Option<Link>,
    // Position in the folder snapshot for regular files; hard links use -1.
    pub index: i64,
}

struct Snapshot {
    // Concatenated names, sliced using the offsets of adjacent entries.
    names: String,
    offsets: Vec<u32>,
    // Alternating allocated bytes and modification time, with -1 bytes for a deleted file.
    stats: Vec<f64>,
    stamps: Vec<u64>,
    max_bytes: f64,
}

impl Snapshot {
    fn count(&self) -> usize {
        self.offsets.len() - 1
    }

    fn name(&self, index: usize) -> &str {
        &self.names[self.offsets[index] as usize..self.offsets[index + 1] as usize]
    }
}

const KEEP_LARGEST: usize = 200;
const KEEP_CANDIDATES: usize = KEEP_LARGEST * 2;

const VM: &[&str] = &[
    "raw", "vmdk", "qcow2", "img", "iso", "vdi", "vhd", "vhdx", "dmg", "xip", "ova", "utm",
];
const VIDEO: &[&str] = &[
    "mov", "mp4", "m4v", "mkv", "avi", "webm", "wmv", "flv", "mpg", "mpeg", "prores",
];
const PHOTO: &[&str] = &[
    "jpg", "jpeg", "heic", "heif", "png", "gif", "tif", "tiff", "webp", "dng", "cr2", "cr3", "nef",
    "arw", "raf", "psd",
];
const CODE: &[&str] = &[
    "ts", "tsx", "js", "jsx", "mjs", "cjs", "json", "map", "py", "pyc", "rs", "go", "c", "h", "cc",
    "cpp", "hpp", "m", "mm", "swift", "kt", "kts", "java", "class", "jar", "rb", "php", "cs", "o",
    "a", "so", "dylib", "rlib", "rmeta", "d", "wasm", "lock", "toml", "yaml", "yml", "gradle",
    "pack", "idx", "node", "whl", "gem",
];

pub fn ext_of(name: &str) -> String {
    match name.rfind('.') {
        Some(dot) if dot > 0 => name[dot + 1..].to_lowercase(),
        _ => String::new(),
    }
}

pub fn kind_of(name: &str, tag: Option<Tag>) -> usize {
    let ext = ext_of(name);
    let ext = ext.as_str();
    if VM.contains(&ext) {
        return VM_KIND;
    }
    if VIDEO.contains(&ext) {
        return VIDEO_KIND;
    }
    if tag == Some(Tag::Cache) {
        return CACHE_KIND;
    }
    if tag == Some(Tag::Photos) || PHOTO.contains(&ext) {
        return PHOTO_KIND;
    }
    if tag == Some(Tag::Code) || CODE.contains(&ext) {
        return CODE_KIND;
    }
    OTHER_KIND
}

/// Folders that rebuild on their own, by their path from the scan root. `cargo` says whether a
/// Cargo.toml sits next to it.
pub fn reclaim_of(rel: &str, name: &str, cargo: bool) -> Option<&'static str> {
    let ends = |suffix: &str| rel == suffix || rel.ends_with(&format!("/{suffix}"));
    if name == "node_modules" {
        return Some("node_modules");
    }
    if name == "target" && cargo {
        return Some("Rust target");
    }
    if ends("Library/Caches") {
        return Some("Library/Caches");
    }
    if ends("Library/Developer/Xcode/DerivedData") {
        return Some("Xcode DerivedData");
    }
    if ends(".npm/_cacache") || rel == ".npm" {
        return Some("npm cache");
    }
    if rel == ".cache" {
        return Some("~/.cache");
    }
    if ends(".gradle/caches") {
        return Some("Gradle caches");
    }
    if ends(".cargo/registry") {
        return Some("Cargo registry");
    }
    None
}

const CODE_RECLAIM: [&str; 3] = ["node_modules", "Rust target", "Cargo registry"];

fn tag_of(name: &str, reclaim: Option<&str>, inherited: Option<Tag>) -> Option<Tag> {
    if let Some(reclaim) = reclaim {
        return Some(if CODE_RECLAIM.contains(&reclaim) {
            Tag::Code
        } else {
            Tag::Cache
        });
    }
    if inherited.is_some() {
        return inherited;
    }
    if matches!(name, ".git" | ".venv" | "venv" | "Pods") {
        return Some(Tag::Code);
    }
    if name.ends_with(".photoslibrary") {
        return Some(Tag::Photos);
    }
    None
}

pub fn join(parent: &str, name: &str) -> String {
    if parent.ends_with('/') {
        format!("{parent}{name}")
    } else {
        format!("{parent}/{name}")
    }
}

fn new_folder(
    name: &str,
    path: String,
    parent: Option<Id>,
    tag: Option<Tag>,
    reclaim: Option<&'static str>,
) -> Folder {
    Folder {
        stamp: 0,
        name: name.to_string(),
        path,
        parent,
        bytes: 0.0,
        files: 0,
        kinds: [0.0; 6],
        children: Vec::new(),
        listed: false,
        done: false,
        pending: 1,
        tag,
        reclaim,
    }
}

fn fits(candidates: &[FileInfo], bytes: f64) -> bool {
    candidates.len() < KEEP_CANDIDATES || candidates.last().is_some_and(|last| bytes > last.bytes)
}

/// Adds `file` to the candidates for the largest files, largest first, keeping a reserve.
fn keep_largest(candidates: &mut Vec<FileInfo>, omitted: &mut bool, file: FileInfo) {
    if !fits(candidates, file.bytes) {
        *omitted = true;
        return;
    }
    let mut at = candidates.len();
    while at > 0 && candidates[at - 1].bytes < file.bytes {
        at -= 1;
    }
    candidates.insert(at, file);
    if candidates.len() > KEEP_CANDIDATES {
        candidates.pop();
        *omitted = true;
    }
}

pub struct Scan {
    summary_only: bool,
    folders: Vec<Folder>,
    pub files: i64,
    pub lists: u64,
    // The folder being listed.
    pub at: String,
    pub done: bool,
    // Every reclaimable folder found, outermost only.
    pub reclaimable: Vec<Id>,
    // Whether `step` walks it: then folders found are kept on a stack, in walk order.
    stepped: bool,
    stack: Vec<Id>,
    // Folders found but not listed yet, by path.
    waiting: HashMap<String, Id>,
    links: HashMap<Link, Vec<FileInfo>>,
    folder_links: HashMap<Id, Vec<FileInfo>>,
    snapshots: BTreeMap<Id, Snapshot>,
    // Largest first: the largest files, then a reserve that deletes promote from.
    candidates: Vec<FileInfo>,
    // Whether a file was left out of the candidates for being too small.
    omitted: bool,
}

impl Scan {
    /// A scan of `root`. `stepped` scans list folders with `step`, the others get listings by
    /// path with `apply`.
    pub fn new(root: &str, stepped: bool) -> Self {
        let mut waiting = HashMap::new();
        waiting.insert(root.to_string(), ROOT);
        Self {
            summary_only: false,
            folders: vec![new_folder(root, root.to_string(), None, None, None)],
            files: 0,
            lists: 0,
            at: root.to_string(),
            done: false,
            reclaimable: Vec::new(),
            stepped,
            stack: vec![ROOT],
            waiting,
            links: HashMap::new(),
            folder_links: HashMap::new(),
            snapshots: BTreeMap::new(),
            candidates: Vec::new(),
            omitted: false,
        }
    }

    pub fn root(&self) -> &Folder {
        &self.folders[ROOT]
    }

    pub fn folder(&self, id: Id) -> &Folder {
        &self.folders[id]
    }

    /// The largest files, largest first.
    pub fn largest(&self) -> &[FileInfo] {
        &self.candidates[..self.candidates.len().min(KEEP_LARGEST)]
    }

    /// The folder's path from the scan root: "" for the root itself.
    pub fn rel_of(&self, id: Id) -> String {
        if id == ROOT {
            return String::new();
        }
        let prefix = join(&self.folders[ROOT].path, "");
        self.folders[id].path[prefix.len()..].to_string()
    }

    /// Whether `id` is `ancestor` or inside it.
    pub fn is_inside(&self, id: Id, ancestor: Id) -> bool {
        let mut at = Some(id);
        while let Some(current) = at {
            if current == ancestor {
                return true;
            }
            at = self.folders[current].parent;
        }
        false
    }

    /// Lists folders with `lister` until `lists` more are done.
    pub fn step(&mut self, lister: &dyn Lister, lists: usize) {
        let mut left = lists;
        while left > 0 {
            let Some(next) = self.stack.pop() else {
                break;
            };
            let path = self.folders[next].path.clone();
            if self.waiting.contains_key(&path) {
                let entries = lister.list(&path).unwrap_or_default();
                self.list_one(next, &entries);
            }
            left -= 1;
        }
    }

    // Keep the deletion snapshots in memory only. Hard links can change through another
    // name, so always re-read those directories when replaying unchanged listings.
    pub fn reusable(&self, dirty: &HashSet<String>) -> HashMap<String, Id> {
        let mut ids = HashMap::new();
        let mut pending = vec![ROOT];
        while let Some(id) = pending.pop() {
            let folder = &self.folders[id];
            pending.extend(&folder.children);
            if !dirty.contains(&folder.path) && !self.folder_links.contains_key(&id) {
                ids.insert(folder.path.clone(), id);
            }
        }
        ids
    }

    // An incremental worker may still own the original scan. Copy only what is displayed.
    pub fn summary(&self) -> Self {
        Self {
            summary_only: true,
            folders: self.folders.clone(),
            files: self.files,
            done: true,
            reclaimable: self.reclaimable.clone(),
            candidates: self.largest().to_vec(),
            ..Self::new(&self.root().path, false)
        }
    }

    pub fn replay(&self, id: Id) -> Vec<Entry> {
        let mut entries: Vec<_> = self.folders[id]
            .children
            .iter()
            .map(|&child| Entry {
                stamp: self.folders[child].stamp,
                ..Entry::dir(&self.folders[child].name, 0.0)
            })
            .collect();
        if let Some(files) = self.snapshots.get(&id) {
            entries.reserve(files.count());
            for (index, stats) in files.stats.as_chunks::<2>().0.iter().enumerate() {
                if stats[0] >= 0.0 {
                    entries.push(Entry {
                        stamp: files.stamps[index],
                        ..Entry::file(files.name(index), stats[0], stats[1])
                    });
                }
            }
        }
        entries
    }

    /// Adds a pending folder's listing, returning false if it was already listed or removed.
    pub fn apply(&mut self, path: &str, entries: &[Entry]) -> bool {
        let Some(&id) = self.waiting.get(path) else {
            return false;
        };
        self.list_one(id, entries);
        true
    }

    /// How far the walk is, 0 to 1.
    pub fn progress(&self) -> f64 {
        if self.done {
            1.0
        } else {
            self.progress_of(ROOT, 3)
        }
    }

    /// 0 to 1, from how many folders are done, a few levels down.
    fn progress_of(&self, id: Id, depth: u32) -> f64 {
        let folder = &self.folders[id];
        if folder.done {
            return 1.0;
        }
        if !folder.listed {
            return 0.0;
        }
        let count = folder.children.len();
        if count == 0 {
            return 1.0;
        }
        let mut sum = 0.0;
        for &child in &folder.children {
            sum += if depth > 0 && count <= 400 {
                self.progress_of(child, depth - 1)
            } else if self.folders[child].done {
                1.0
            } else {
                0.0
            };
        }
        sum / count as f64
    }

    fn finish_scan(&mut self) {
        if self.folders[ROOT].done && !self.done {
            self.done = true;
            self.at = self.folders[ROOT].path.clone();
        }
    }

    fn finish(&mut self, id: Id) {
        let mut at = Some(id);
        while let Some(current) = at {
            let folder = &mut self.folders[current];
            folder.pending -= 1;
            if folder.pending > 0 {
                return;
            }
            folder.done = true;
            at = folder.parent;
        }
    }

    fn top_of(folders: &[Folder], id: Id) -> String {
        let mut current = id;
        while let Some(parent) = folders[current].parent {
            if parent == ROOT {
                break;
            }
            current = parent;
        }
        if current == ROOT {
            String::new()
        } else {
            folders[current].name.clone()
        }
    }

    fn file_of(folders: &[Folder], id: Id, entry: &Entry, index: i64) -> FileInfo {
        FileInfo {
            stamp: entry.stamp,
            name: entry.name.clone(),
            path: join(&folders[id].path, &entry.name),
            bytes: entry.bytes,
            mtime: entry.mtime,
            top: Self::top_of(folders, id),
            folder: id,
            link: entry.link,
            index,
        }
    }

    fn has_reclaim_above(&self, id: Id) -> bool {
        let mut at = self.folders[id].parent;
        while let Some(current) = at {
            if self.folders[current].reclaim.is_some() {
                return true;
            }
            at = self.folders[current].parent;
        }
        false
    }

    fn add_totals(&mut self, id: Id, bytes: f64, count: i64, kind: usize) {
        self.files += count;
        let mut at = Some(id);
        while let Some(current) = at {
            let folder = &mut self.folders[current];
            folder.bytes += bytes;
            folder.files += count;
            folder.kinds[kind] += bytes;
            at = folder.parent;
        }
    }

    fn add_file_totals(&mut self, file: &FileInfo, sign: i64) {
        let kind = kind_of(&file.name, self.folders[file.folder].tag);
        self.add_totals(file.folder, sign as f64 * file.bytes, sign, kind);
    }

    fn remove_links(&mut self, link: Link, removed: &dyn Fn(&FileInfo) -> bool) {
        let Some(group) = self.links.get(&link) else {
            return;
        };
        let Some(owner) = group.first().map(|file| file.path.clone()) else {
            return;
        };
        let survivors: Vec<FileInfo> = group
            .iter()
            .filter(|file| !removed(file))
            .cloned()
            .collect();
        match survivors.first().cloned() {
            Some(next) => {
                self.links.insert(link, survivors);
                if next.path != owner {
                    self.add_file_totals(&next, 1);
                    keep_largest(&mut self.candidates, &mut self.omitted, next);
                }
            }
            None => {
                self.links.remove(&link);
            }
        }
    }

    fn refill_largest(&mut self) {
        // Keep a reserve so repeated deletes can promote the next files without revisiting the
        // index.
        if !self.omitted || self.candidates.len() >= KEEP_LARGEST {
            return;
        }
        let kept: HashSet<String> = self
            .candidates
            .iter()
            .map(|file| file.path.clone())
            .collect();
        self.omitted = false;
        for (&id, snapshot) in &self.snapshots {
            if !fits(&self.candidates, snapshot.max_bytes) {
                self.omitted = true;
                continue;
            }
            for index in 0..snapshot.count() {
                let bytes = snapshot.stats[index * 2];
                if bytes < 0.0 {
                    continue;
                }
                if !fits(&self.candidates, bytes) {
                    self.omitted = true;
                    continue;
                }
                let name = snapshot.name(index);
                if !kept.contains(&join(&self.folders[id].path, name)) {
                    let file = Self::file_of(
                        &self.folders,
                        id,
                        &Entry {
                            stamp: snapshot.stamps[index],
                            ..Entry::file(name, bytes, snapshot.stats[index * 2 + 1])
                        },
                        index as i64,
                    );
                    keep_largest(&mut self.candidates, &mut self.omitted, file);
                }
            }
        }
        for group in self.links.values() {
            if let Some(owner) = group.first()
                && !kept.contains(&owner.path)
            {
                keep_largest(&mut self.candidates, &mut self.omitted, owner.clone());
            }
        }
    }

    fn list_one(&mut self, id: Id, entries: &[Entry]) {
        let path = self.folders[id].path.clone();
        self.waiting.remove(&path);
        self.at.clone_from(&path);
        self.lists += 1;
        let cargo = entries.iter().any(|entry| entry.name == "Cargo.toml");
        let parent_rel = self.rel_of(id);
        let inside = self.folders[id].reclaim.is_some() || self.has_reclaim_above(id);
        let tag = self.folders[id].tag;
        let mut subfolders: Vec<Id> = Vec::new();
        let mut names = String::new();
        let mut offsets: Vec<u32> = vec![0];
        let mut stats: Vec<f64> = Vec::new();
        let mut stamps = Vec::new();
        let mut max_bytes: f64 = 0.0;
        let mut linked: Vec<FileInfo> = Vec::new();
        let mut totals = [(0.0, 0i64); KINDS.len()];
        for entry in entries {
            if entry.dir {
                let rel = if parent_rel.is_empty() {
                    entry.name.clone()
                } else {
                    format!("{parent_rel}/{}", entry.name)
                };
                let reclaim = if inside {
                    None
                } else {
                    reclaim_of(&rel, &entry.name, cargo)
                };
                let child = self.folders.len();
                let child_path = join(&path, &entry.name);
                self.waiting.insert(child_path.clone(), child);
                self.folders.push(new_folder(
                    &entry.name,
                    child_path,
                    Some(id),
                    tag_of(&entry.name, reclaim, tag),
                    reclaim,
                ));
                self.folders[child].stamp = entry.stamp;
                subfolders.push(child);
                if reclaim.is_some() {
                    self.reclaimable.push(child);
                }
                continue;
            }
            if let Some(link) = entry.link {
                let file = Self::file_of(&self.folders, id, entry, -1);
                linked.push(file.clone());
                if let Some(group) = self.links.get_mut(&link) {
                    group.push(file);
                    continue;
                }
                self.links.insert(link, vec![file.clone()]);
                self.add_file_totals(&file, 1);
                keep_largest(&mut self.candidates, &mut self.omitted, file);
                continue;
            }
            let count = entry.count.max(1);
            let total = &mut totals[kind_of(&entry.name, tag)];
            total.0 += entry.bytes;
            total.1 += count as i64;
            if count == 1 {
                let index = offsets.len() - 1;
                names.push_str(&entry.name);
                offsets.push(names.len() as u32);
                stats.push(entry.bytes);
                stats.push(entry.mtime);
                stamps.push(entry.stamp);
                max_bytes = max_bytes.max(entry.bytes);
                if fits(&self.candidates, entry.bytes) {
                    let file = Self::file_of(&self.folders, id, entry, index as i64);
                    keep_largest(&mut self.candidates, &mut self.omitted, file);
                } else {
                    self.omitted = true;
                }
            }
        }
        // Walk the ancestors once per kind, not once per regular file.
        for (kind, (bytes, count)) in totals.into_iter().enumerate() {
            if count > 0 {
                self.add_totals(id, bytes, count, kind);
            }
        }
        if !stats.is_empty() {
            self.snapshots.insert(
                id,
                Snapshot {
                    names,
                    offsets,
                    stamps,
                    stats,
                    max_bytes,
                },
            );
        }
        if !linked.is_empty() {
            self.folder_links.insert(id, linked);
        }
        let folders = &self.folders;
        subfolders.sort_by(|left, right| folders[*left].name.cmp(&folders[*right].name));
        let folder = &mut self.folders[id];
        folder.pending += subfolders.len() as i64;
        folder.listed = true;
        if self.stepped {
            self.stack.extend(subfolders.iter().rev());
        }
        self.folders[id].children = subfolders;
        self.finish(id);
        self.finish_scan();
    }

    /// Takes a removed Cargo.toml's effect back: the `target` next to it is no longer reclaimable,
    /// and the kinds of what's inside it follow.
    fn remove_cargo_manifest(&mut self, parent: Id, name: &str) {
        // Cargo.toml is the only sibling that can affect a folder's reclaim status and file kinds.
        if name != "Cargo.toml" {
            return;
        }
        let Some(target) = self.folders[parent]
            .children
            .iter()
            .copied()
            .find(|&child| self.folders[child].reclaim == Some("Rust target"))
        else {
            return;
        };
        self.reclaimable.retain(|&item| item != target);
        self.retag(target, None);
    }

    fn retag(&mut self, id: Id, reclaim: Option<&'static str>) {
        let old_tag = self.folders[id].tag;
        let inherited = self.folders[id]
            .parent
            .and_then(|parent| self.folders[parent].tag);
        let new_tag = tag_of(&self.folders[id].name, reclaim, inherited);
        self.folders[id].reclaim = reclaim;
        self.folders[id].tag = new_tag;
        if reclaim.is_some() {
            self.reclaimable.push(id);
        }
        let mut files: Vec<(String, f64)> = Vec::new();
        if let Some(snapshot) = self.snapshots.get(&id) {
            for index in 0..snapshot.count() {
                let bytes = snapshot.stats[index * 2];
                if bytes >= 0.0 {
                    files.push((snapshot.name(index).to_string(), bytes));
                }
            }
        }
        for file in self.folder_links.get(&id).into_iter().flatten() {
            let owner = file
                .link
                .and_then(|link| self.links.get(&link))
                .and_then(|group| group.first());
            let bytes = if owner.is_some_and(|owner| owner.path == file.path) {
                file.bytes
            } else {
                0.0
            };
            files.push((file.name.clone(), bytes));
        }
        let mut cargo = false;
        for (name, bytes) in files {
            if name == "Cargo.toml" {
                cargo = true;
            }
            if new_tag != old_tag {
                let from = kind_of(&name, old_tag);
                let to = kind_of(&name, new_tag);
                if from != to {
                    self.add_totals(id, -bytes, 0, from);
                    self.add_totals(id, bytes, 0, to);
                }
            }
        }
        let children = self.folders[id].children.clone();
        if children
            .iter()
            .any(|&child| self.folders[child].name == "Cargo.toml")
        {
            cargo = true;
        }
        let inside = reclaim.is_some() || self.has_reclaim_above(id);
        for child in children {
            let next = if inside {
                None
            } else {
                reclaim_of(&self.rel_of(child), &self.folders[child].name, cargo)
            };
            self.retag(child, next);
        }
    }

    pub fn remove_file(&mut self, file: &FileInfo) {
        let removed = |item: &FileInfo| item.path == file.path;
        if self.summary_only {
            // No deletion index: the new walk resolves hard link ownership and refills the list.
            if !self.candidates.iter().any(removed) {
                return;
            }
        } else if file.link.is_some() {
            let Some(linked) = self.folder_links.get_mut(&file.folder) else {
                return;
            };
            if !linked.iter().any(removed) {
                return;
            }
            linked.retain(|item| !removed(item));
        } else {
            let Some(snapshot) = self.snapshots.get_mut(&file.folder) else {
                return;
            };
            let index = file.index as usize * 2;
            if file.index < 0 || snapshot.stats.get(index).is_none_or(|&bytes| bytes < 0.0) {
                return;
            }
            snapshot.stats[index] = -1.0;
        }
        self.add_file_totals(file, -1);
        self.candidates.retain(|item| !removed(item));
        if let Some(link) = file.link {
            self.remove_links(link, &removed);
        }
        self.remove_cargo_manifest(file.folder, &file.name);
        self.refill_largest();
    }

    pub fn remove_folder(&mut self, id: Id) {
        let Some(parent) = self.folders[id].parent else {
            return;
        };
        if !self.folders[parent].children.contains(&id) {
            return;
        }
        self.folders[parent].children.retain(|&child| child != id);
        let (bytes, files, kinds) = {
            let folder = &self.folders[id];
            (folder.bytes, folder.files, folder.kinds)
        };
        self.files -= files;
        let mut at = Some(parent);
        while let Some(current) = at {
            let folder = &mut self.folders[current];
            folder.bytes -= bytes;
            folder.files -= files;
            for (total, removed) in folder.kinds.iter_mut().zip(kinds) {
                *total -= removed;
            }
            at = folder.parent;
        }
        let mut removed_ids: HashSet<Id> = HashSet::new();
        let mut removed_links: HashSet<Link> = HashSet::new();
        let mut pending = vec![id];
        while let Some(child) = pending.pop() {
            removed_ids.insert(child);
            let path = self.folders[child].path.clone();
            self.waiting.remove(&path);
            self.snapshots.remove(&child);
            if let Some(linked) = self.folder_links.remove(&child) {
                removed_links.extend(linked.iter().filter_map(|file| file.link));
            }
            pending.extend(self.folders[child].children.iter().copied());
        }
        let removed = |file: &FileInfo| removed_ids.contains(&file.folder);
        self.candidates.retain(|file| !removed(file));
        for link in removed_links {
            self.remove_links(link, &removed);
        }
        self.reclaimable.retain(|item| !removed_ids.contains(item));
        let name = self.folders[id].name.clone();
        self.remove_cargo_manifest(parent, &name);
        let path = &self.folders[id].path;
        if self.at == *path || self.at.starts_with(&join(path, "")) {
            self.at = self.folders[parent].path.clone();
        }
        if !self.folders[id].done {
            self.finish(parent);
            self.finish_scan();
        }
        self.refill_largest();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct Tree(HashMap<&'static str, Vec<Entry>>);

    impl Lister for Tree {
        fn list(&self, path: &str) -> Option<Vec<Entry>> {
            self.0.get(path).cloned()
        }
    }

    fn file(name: &str, bytes: f64) -> Entry {
        Entry::file(name, bytes, 0.0)
    }

    fn dir(name: &str) -> Entry {
        Entry::dir(name, 0.0)
    }

    fn kind(name: &str) -> usize {
        KINDS.iter().position(|kind| *kind == name).unwrap()
    }

    fn child(scan: &Scan, name: &str) -> Id {
        *scan
            .root()
            .children
            .iter()
            .find(|&&id| scan.folder(id).name == name)
            .unwrap()
    }

    #[test]
    fn folders_that_rebuild_on_their_own_are_recognized_by_their_path() {
        assert_eq!(
            reclaim_of("web/node_modules", "node_modules", false),
            Some("node_modules")
        );
        assert_eq!(
            reclaim_of("Library/Caches", "Caches", false),
            Some("Library/Caches")
        );
        assert_eq!(
            reclaim_of("Library/Developer/Xcode/DerivedData", "DerivedData", false),
            Some("Xcode DerivedData")
        );
        assert_eq!(reclaim_of(".npm", ".npm", false), Some("npm cache"));
        assert_eq!(
            reclaim_of("cli/target", "target", true),
            Some("Rust target")
        );
        assert_eq!(reclaim_of("site/target", "target", false), None);
        assert_eq!(reclaim_of("Documents/Caches", "Caches", false), None);
    }

    #[test]
    fn replay_skips_deleted_entries_dirty_paths_and_hard_links() {
        let mut scan = Scan::new("/r", false);
        scan.apply(
            "/r",
            &[
                dir("links"),
                dir("dirty"),
                dir("gone"),
                file("zero", 0.0),
                file("old", 200.0),
            ],
        );
        scan.apply(
            "/r/links",
            &[Entry {
                link: Some((1, 2)),
                ..file("link", 20.0)
            }],
        );
        scan.apply("/r/dirty", &[]);
        scan.apply("/r/gone", &[]);
        scan.remove_folder(child(&scan, "gone"));
        let old = scan.largest()[0].clone();
        scan.remove_file(&old);
        let ids = scan.reusable(&HashSet::from(["/r/dirty".into()]));
        assert_eq!(ids, HashMap::from([("/r".to_owned(), ROOT)]));
        let names: Vec<_> = scan
            .replay(ROOT)
            .into_iter()
            .map(|entry| entry.name)
            .collect();
        assert_eq!(names, ["dirty", "links", "zero"]);
    }

    #[test]
    #[ignore = "run with make bench"]
    fn bench_deep_totals() {
        let files: Vec<_> = (0..100_000)
            .map(|i| file(&format!("file{i}.rs"), 4096.0))
            .collect();
        for depth in [5, 30, 100, 300] {
            let mut scan = Scan::new("/r", false);
            let mut path = String::from("/r");
            for _ in 0..depth {
                scan.apply(&path, &[dir("a")]);
                path.push_str("/a");
            }
            let start = std::time::Instant::now();
            scan.apply(&path, &files);
            println!("100k files, depth={depth}: {:?}", start.elapsed());
            assert_eq!(scan.root().bytes, 409600000.0);
            assert_eq!(scan.root().files, 100000);
            assert_eq!(scan.root().kinds[kind("code + deps")], scan.root().bytes);
        }
    }

    #[test]
    fn files_are_sorted_into_kinds_by_extension_then_by_folder() {
        let named = |name: &str, tag| KINDS[kind_of(name, tag)];
        assert_eq!(named("Docker.raw", None), "vm images");
        assert_eq!(named("Screen Recording.mov", None), "video");
        assert_eq!(named("IMG_0001.HEIC", None), "photos");
        assert_eq!(named("index.ts", None), "code + deps");
        assert_eq!(named("README", Some(Tag::Code)), "code + deps");
        assert_eq!(named("blob", Some(Tag::Cache)), "caches");
        assert_eq!(named("taxes.pdf", None), "other");
    }

    #[test]
    fn a_scan_adds_every_file_to_each_folder_above_it_and_keeps_the_largest_by_name() {
        let tree = Tree(HashMap::from([
            (
                "/h",
                vec![dir("app"), dir("Movies"), file("notes.txt", 10.0)],
            ),
            (
                "/h/app",
                vec![
                    dir("node_modules"),
                    file("index.ts", 100.0),
                    file("Cargo.toml", 1.0),
                ],
            ),
            (
                "/h/app/node_modules",
                vec![dir("left-pad"), file("a.js", 1000.0)],
            ),
            (
                "/h/app/node_modules/left-pad",
                vec![dir("node_modules"), file("index.js", 500.0)],
            ),
            (
                "/h/app/node_modules/left-pad/node_modules",
                vec![file("b.js", 5.0)],
            ),
            (
                "/h/Movies",
                vec![
                    file("trip.mov", 9000.0),
                    Entry {
                        count: 30,
                        ..file("clips.mov", 3000.0)
                    },
                ],
            ),
        ]));
        let mut scan = Scan::new("/h", true);
        assert_eq!(scan.progress(), 0.0);
        scan.step(&tree, 2);
        assert!(!scan.done);
        assert_eq!(scan.at, "/h/Movies");
        scan.step(&tree, usize::MAX);
        assert!(scan.done);
        assert_eq!(scan.progress(), 1.0);

        assert_eq!(
            scan.root().bytes,
            10.0 + 101.0 + 1000.0 + 500.0 + 5.0 + 9000.0 + 3000.0
        );
        assert_eq!(scan.files, 7 + 30);
        let app = scan.folder(child(&scan, "app"));
        assert_eq!(app.bytes, 1606.0);
        assert!(app.done);
        // Bulk entries are counted but never listed by name.
        let top: Vec<(&str, &str)> = scan.largest()[..3]
            .iter()
            .map(|item| (item.name.as_str(), item.top.as_str()))
            .collect();
        assert_eq!(
            top,
            [("trip.mov", "Movies"), ("a.js", "app"), ("index.js", "app")]
        );
        // Only the outermost node_modules counts, and everything in it is code.
        let reclaimable: Vec<&str> = scan
            .reclaimable
            .iter()
            .map(|&id| scan.folder(id).path.as_str())
            .collect();
        assert_eq!(reclaimable, ["/h/app/node_modules"]);
        assert_eq!(scan.root().kinds[kind("code + deps")], 1606.0);
        assert_eq!(scan.root().kinds[kind("video")], 12000.0);
    }

    #[test]
    fn a_folder_that_cant_be_read_counts_as_empty() {
        let tree = Tree(HashMap::from([("/h", vec![dir("locked"), file("a", 1.0)])]));
        let mut scan = Scan::new("/h", true);
        scan.step(&tree, usize::MAX);
        assert!(scan.done);
        assert_eq!(scan.root().bytes, 1.0);
    }

    #[test]
    fn deleting_a_subtree_refills_the_largest_files_from_entries_outside_the_reserve() {
        let mut scan = Scan::new("/h", false);
        scan.apply("/h", &[dir("remove"), dir("keep")]);
        let remove: Vec<Entry> = (0..450)
            .map(|i| file(&format!("{i}.bin"), 1000.0 + i as f64))
            .collect();
        scan.apply("/h/remove", &remove);
        let keep: Vec<Entry> = (0..240)
            .map(|i| file(&format!("{i}.mov"), 1.0 + i as f64))
            .collect();
        scan.apply("/h/keep", &keep);
        scan.remove_folder(child(&scan, "remove"));
        assert_eq!(scan.files, 240);
        assert_eq!(scan.root().bytes, (240.0 * 241.0) / 2.0);
        assert_eq!(scan.root().kinds[kind("video")], scan.root().bytes);
        assert_eq!(scan.largest().len(), 200);
        assert_eq!(scan.largest()[0].path, "/h/keep/239.mov");
        assert_eq!(scan.largest()[199].path, "/h/keep/40.mov");

        let first = scan.largest()[0].clone();
        scan.remove_file(&first);
        assert_eq!(scan.files, 239);
        assert_eq!(scan.root().bytes, (239.0 * 240.0) / 2.0);
        assert_eq!(
            scan.folder(scan.root().children[0]).bytes,
            scan.root().bytes
        );
        assert_eq!(scan.largest().len(), 200);
        assert_eq!(scan.largest()[199].path, "/h/keep/39.mov");
        assert_eq!(scan.lists, 3);
    }

    #[test]
    fn deletion_transfers_hard_link_totals_and_ignores_late_listings_from_a_removed_subtree() {
        let mut scan = Scan::new("/h", false);
        let linked = |name: &str| Entry {
            link: Some((1, 2)),
            ..file(name, 100.0)
        };
        scan.apply("/h", &[dir("node_modules"), dir("keep")]);
        scan.apply(
            "/h/node_modules",
            &[linked("asset.js"), file("remove.js", 40.0), dir("pending")],
        );
        scan.apply("/h/keep", &[linked("asset.mov"), linked("asset.heic")]);
        let folder = child(&scan, "node_modules");
        assert!(!scan.done);
        assert_eq!(scan.files, 2);
        assert_eq!(scan.reclaimable.len(), 1);

        scan.remove_folder(folder);
        assert!(!scan.apply("/h/node_modules/pending", &[file("late.js", 50.0)]));
        assert!(scan.done);
        assert_eq!(scan.files, 1);
        assert_eq!(scan.root().bytes, 100.0);
        assert!(scan.reclaimable.is_empty());
        let paths = |scan: &Scan| -> Vec<String> {
            scan.largest()
                .iter()
                .map(|item| item.path.clone())
                .collect()
        };
        assert_eq!(paths(&scan), ["/h/keep/asset.mov"]);
        assert_eq!(scan.root().kinds[kind("video")], 100.0);
        assert_eq!(scan.root().kinds[kind("code + deps")], 0.0);

        let first = scan.largest()[0].clone();
        scan.remove_file(&first);
        assert_eq!(scan.files, 1);
        assert_eq!(paths(&scan), ["/h/keep/asset.heic"]);
        assert_eq!(scan.root().kinds[kind("video")], 0.0);
        assert_eq!(scan.root().kinds[kind("photos")], 100.0);

        let first = scan.largest()[0].clone();
        scan.remove_file(&first);
        assert_eq!(scan.files, 0);
        assert_eq!(scan.root().bytes, 0.0);
        assert!(scan.largest().is_empty());
    }

    #[test]
    fn deleting_a_cargo_manifest_updates_reclaimable_folders_and_file_kinds_in_place() {
        let mut scan = Scan::new("/h", false);
        scan.apply("/h", &[file("Cargo.toml", 1.0), dir("target")]);
        scan.apply("/h/target", &[file("artifact", 100.0), dir("node_modules")]);
        scan.apply("/h/target/node_modules", &[file("package", 50.0)]);
        let names = |scan: &Scan| -> Vec<String> {
            scan.reclaimable
                .iter()
                .map(|&id| scan.folder(id).name.clone())
                .collect()
        };
        assert_eq!(names(&scan), ["target"]);
        assert_eq!(scan.root().kinds[kind("code + deps")], 151.0);

        let manifest = scan
            .largest()
            .iter()
            .find(|file| file.name == "Cargo.toml")
            .unwrap()
            .clone();
        scan.remove_file(&manifest);
        assert_eq!(names(&scan), ["node_modules"]);
        assert_eq!(scan.root().kinds[kind("code + deps")], 50.0);
        assert_eq!(scan.root().kinds[kind("other")], 100.0);
        assert_eq!(scan.lists, 3);
    }
}
