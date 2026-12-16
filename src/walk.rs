// Stay on one device and count allocated blocks, not apparent sizes. DirEntry::metadata
// doesn't follow symlinks. Hard links are deduplicated in Scan, across all batches.
use crate::scan::Entry;
use rayon::prelude::*;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// A compact fingerprint of the observed object, including ctime to catch inode reuse.
pub fn stamp(stat: &fs::Metadata) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hash = DefaultHasher::new();
    (stat.dev(), stat.ino(), stat.ctime(), stat.ctime_nsec()).hash(&mut hash);
    hash.finish()
}

fn entry(item: fs::DirEntry, device: u64) -> Option<Entry> {
    let stat = item.metadata().ok()?;
    if stat.is_symlink() || (stat.is_dir() && stat.dev() != device) {
        return None;
    }
    let name = item.file_name().to_string_lossy().into_owned();
    let mtime = stat.mtime() as f64 * 1000.0 + stat.mtime_nsec() as f64 / 1e6;
    Some(Entry {
        stamp: stamp(&stat),
        name,
        dir: stat.is_dir(),
        bytes: if stat.is_dir() {
            0.0
        } else {
            (stat.blocks() * 512) as f64
        },
        mtime,
        count: 1,
        link: (!stat.is_dir() && stat.nlink() > 1).then(|| (stat.dev(), stat.ino())),
    })
}

pub fn list(path: &str, device: u64, stopped: &AtomicBool) -> Option<Vec<Entry>> {
    let items = fs::read_dir(path).ok()?.flatten();
    Some(collect(items, stopped, |item| entry(item, device)))
}

fn collect<T: Send>(
    mut items: impl Iterator<Item = T>,
    stopped: &AtomicBool,
    stat: impl Fn(T) -> Option<Entry> + Sync,
) -> Vec<Entry> {
    let mut entries = Vec::new();
    let read = |item| {
        if stopped.load(Ordering::Relaxed) {
            None
        } else {
            stat(item)
        }
    };
    // Only split slow listings. Scheduling individual local stats costs more than it saves.
    let start = Instant::now();
    entries.extend(items.by_ref().take(8).filter_map(&read));
    if start.elapsed() < Duration::from_millis(1) {
        entries.extend(
            items
                .take_while(|_| !stopped.load(Ordering::Relaxed))
                .filter_map(read),
        );
    } else {
        // Limit outstanding DirEntries; preserve listing order even when stats finish out of order.
        while !stopped.load(Ordering::Relaxed) {
            let batch: Vec<_> = items.by_ref().take(4096).collect();
            if batch.is_empty() {
                break;
            }
            entries.par_extend(batch.into_par_iter().with_min_len(8).filter_map(&read));
        }
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_batches_keep_order_across_skipped_entries_and_stop_on_cancel() {
        let stopped = AtomicBool::new(false);
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(4)
            .build()
            .unwrap();
        let entries = pool.install(|| {
            collect(0..8200, &stopped, |i| {
                if i == 0 {
                    std::thread::sleep(Duration::from_millis(2));
                }
                (i % 7 != 0).then(|| Entry::file(&i.to_string(), i as f64, 0.0))
            })
        });
        assert!(
            entries
                .iter()
                .map(|e| e.bytes as i32)
                .eq((0..8200).filter(|i| i % 7 != 0))
        );
        stopped.store(true, Ordering::Relaxed);
        assert!(collect(0..10, &stopped, |_| panic!("cancelled")).is_empty());
    }

    #[test]
    #[ignore = "run with make bench"]
    fn bench_slow_metadata() {
        for workers in [1, 32] {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(workers)
                .build()
                .unwrap();
            let start = Instant::now();
            let entries = pool.install(|| {
                collect(0..1024, &AtomicBool::new(false), |i| {
                    std::thread::sleep(Duration::from_millis(1));
                    Some(Entry::file(&i.to_string(), 4096.0, 0.0))
                })
            });
            println!(
                "1024 simulated 1 ms stats, {workers} workers: {:?}",
                start.elapsed()
            );
            assert_eq!(entries.len(), 1024);
        }
    }
}
