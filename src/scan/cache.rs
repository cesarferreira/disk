//! Compact previews: folder totals and the largest files, not the per-file deletion index.
use super::{FileInfo, Id, ROOT, Scan, join, new_folder, reclaim_of};
use bincode::Options;
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

const LIMIT: u64 = 64 << 20;

fn hash(value: impl Hash) -> u64 {
    let mut hash = DefaultHasher::new();
    value.hash(&mut hash);
    hash.finish()
}

pub fn path(root: &str) -> Option<PathBuf> {
    Some(crate::update::cache_dir()?.join(format!("scan-v2-{:016x}", hash(root))))
}

#[derive(Serialize, Deserialize)]
struct Totals {
    stamp: u64,
    parent: Option<Id>,
    name: String,
    bytes: f64,
    files: i64,
    kinds: [f64; 6],
    reclaim: bool,
}

#[derive(Serialize, Deserialize)]
pub struct Preview {
    folders: Vec<Totals>,
    largest: Vec<FileInfo>,
}

impl Preview {
    pub fn new(scan: &Scan) -> Self {
        Self {
            folders: scan
                .folders
                .iter()
                .map(|f| Totals {
                    stamp: f.stamp,
                    parent: f.parent,
                    name: f.name.clone(),
                    bytes: f.bytes,
                    files: f.files,
                    kinds: f.kinds,
                    reclaim: f.reclaim.is_some(),
                })
                .collect(),
            largest: scan.largest().to_vec(),
        }
    }

    pub fn save(self, path: &Path) -> anyhow::Result<()> {
        let bytes = bincode::options().with_limit(LIMIT).serialize(&self)?;
        fs::create_dir_all(path.parent().unwrap())?;
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)?;
        let result = file
            .write_all(&hash(&bytes).to_le_bytes())
            .and_then(|_| file.write_all(&bytes))
            .and_then(|_| fs::rename(&tmp, path));
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        Ok(result?)
    }

    pub fn load(path: &Path, root: &str) -> Option<Scan> {
        let mut file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .ok()?;
        if !file.metadata().ok()?.is_file() {
            return None;
        }
        let mut checksum = [0; 8];
        file.read_exact(&mut checksum).ok()?;
        let mut bytes = Vec::new();
        file.take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
        if checksum != hash(&bytes).to_le_bytes() {
            return None;
        }
        let preview: Self = bincode::options()
            .with_limit(LIMIT)
            .deserialize(&bytes)
            .ok()?;
        if preview.folders.first()?.name != root {
            return None;
        }
        let mut scan = Scan::new(root, false);
        // Parents precede children. Rebuild edges rather than trusting cached child indices.
        for (id, row) in preview.folders.into_iter().enumerate() {
            if id != ROOT {
                let parent = row.parent?;
                let folder = scan.folders.get_mut(parent)?;
                let path = join(&folder.path, &row.name);
                if path.len() > libc::PATH_MAX as usize || row.name.contains('/') {
                    return None;
                }
                folder.children.push(id);
                scan.folders
                    .push(new_folder(&row.name, path, Some(parent), None, None));
                if row.reclaim {
                    scan.folders[id].reclaim = reclaim_of(&scan.rel_of(id), &row.name, true);
                    scan.reclaimable.push(id);
                }
            }
            let inherited = scan.folders[id]
                .parent
                .and_then(|parent| scan.folders[parent].tag);
            let folder = &mut scan.folders[id];
            folder.stamp = row.stamp;
            if id != ROOT {
                folder.tag = super::tag_of(&folder.name, folder.reclaim, inherited);
            }
            folder.bytes = row.bytes;
            folder.files = row.files;
            folder.kinds = row.kinds;
            folder.listed = true;
            folder.done = true;
        }
        for file in &preview.largest {
            scan.folders.get(file.folder)?;
        }
        scan.candidates = preview.largest;
        scan.files = scan.root().files;
        scan.done = true;
        scan.summary_only = true;
        Some(scan)
    }
}
