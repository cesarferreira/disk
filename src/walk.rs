// Listing one folder of the real filesystem, the way `du -x` counts it: it stays on the root's
// filesystem, skips symbolic links, and uses the blocks a file takes on disk, so sparse files such as
// Docker.raw count for what they hold. Files with more than one hard link carry a `link` key, so the
// scan counts them once.

use crate::scan::Entry;
use std::fs;
use std::os::unix::fs::MetadataExt;

/// The entries in `path` on the filesystem `device`, or None when it can't be read.
pub fn list(path: &str, device: u64) -> Option<Vec<Entry>> {
    let mut entries = Vec::new();
    for item in fs::read_dir(path).ok()? {
        // Gone or unreadable since it was listed.
        let Ok(item) = item else {
            continue;
        };
        let name = item.file_name().to_string_lossy().into_owned();
        // An lstat: links are not followed.
        let Ok(stat) = item.metadata() else {
            continue;
        };
        let kind = stat.file_type();
        if kind.is_symlink() {
            continue;
        }
        let mtime = stat.mtime() as f64 * 1000.0 + stat.mtime_nsec() as f64 / 1e6;
        if kind.is_dir() {
            if stat.dev() == device {
                entries.push(Entry::dir(&name, mtime));
            }
            continue;
        }
        let mut entry = Entry::file(&name, (stat.blocks() * 512) as f64, mtime);
        if stat.nlink() > 1 {
            entry.link = Some((stat.dev(), stat.ino()));
        }
        entries.push(entry);
    }
    Some(entries)
}
