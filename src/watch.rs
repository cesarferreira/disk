//! Only reuse listings observed continuously since before they were read. A new process,
//! missed events or a moved tree always requires a fresh walk, never a directory mtime guess.
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

pub use platform::Watch;

fn own_write(path: &Path, cache: Option<&Path>) -> bool {
    cache.is_some_and(|cache| {
        path == cache || path == cache.with_extension(format!("{}.tmp", std::process::id()))
    })
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use inotify::{EventMask, Inotify, WatchDescriptor, WatchMask, Watches};
    use std::collections::HashMap;
    use std::sync::Mutex;

    pub struct Watch {
        events: Mutex<Inotify>,
        watches: Watches,
        paths: Mutex<HashMap<WatchDescriptor, String>>,
    }

    impl Watch {
        pub fn new(root: &str) -> Option<Arc<Self>> {
            // Inotify doesn't observe writes from other clients on network filesystems.
            let path = std::ffi::CString::new(root).ok()?;
            let mut stats: libc::statfs = unsafe { std::mem::zeroed() };
            if unsafe { libc::statfs(path.as_ptr(), &mut stats) } != 0
                || !matches!(
                    stats.f_type,
                    libc::EXT4_SUPER_MAGIC
                        | libc::XFS_SUPER_MAGIC
                        | libc::BTRFS_SUPER_MAGIC
                        | libc::TMPFS_MAGIC
                        | libc::OVERLAYFS_SUPER_MAGIC
                )
            {
                return None;
            }
            let events = Inotify::init().ok()?;
            Some(Arc::new(Self {
                watches: events.watches(),
                events: Mutex::new(events),
                paths: Mutex::default(),
            }))
        }

        pub fn add(&self, path: &str) -> bool {
            let mask = WatchMask::CREATE
                | WatchMask::DELETE
                | WatchMask::MOVE
                | WatchMask::MODIFY
                | WatchMask::ATTRIB
                | WatchMask::CLOSE_WRITE
                | WatchMask::MOVE_SELF
                | WatchMask::DELETE_SELF
                | WatchMask::ONLYDIR
                | WatchMask::DONT_FOLLOW;
            let Ok(wd) = self.watches.clone().add(path, mask) else {
                return false;
            };
            let old = self.paths.lock().unwrap().insert(wd, path.to_owned());
            old.is_none_or(|previous| previous == path)
        }

        pub fn changes(&self, cache: Option<&Path>) -> Option<HashSet<String>> {
            let mut dirty = HashSet::new();
            let mut events = self.events.lock().ok()?;
            let paths = self.paths.lock().ok()?;
            let mut buf = [0u8; 16384];
            // Bound work on the render thread even under a continuous event flood.
            for _ in 0..32 {
                let batch = match events.read_events(&mut buf) {
                    Ok(batch) => batch,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Some(dirty),
                    Err(_) => return None,
                };
                for event in batch {
                    if event.mask.intersects(
                        EventMask::Q_OVERFLOW
                            | EventMask::UNMOUNT
                            | EventMask::MOVE_SELF
                            | EventMask::DELETE_SELF
                            | EventMask::IGNORED,
                    ) {
                        return None;
                    }
                    let parent = paths.get(&event.wd)?;
                    if event
                        .name
                        .is_some_and(|name| own_write(&Path::new(parent).join(name), cache))
                    {
                        continue;
                    }
                    dirty.insert(parent.clone());
                }
            }
            None
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use notify::{RecommendedWatcher, RecursiveMode, Watcher};
    use std::sync::Mutex;

    pub struct Watch {
        _stream: Mutex<RecommendedWatcher>,
        dirty: Arc<Mutex<Option<Vec<notify::Event>>>>,
    }

    impl Watch {
        pub fn new(root: &str) -> Option<Arc<Self>> {
            let path = std::ffi::CString::new(root).ok()?;
            let mut stats: libc::statfs = unsafe { std::mem::zeroed() };
            let root = Path::new(root);
            if unsafe { libc::statfs(path.as_ptr(), &mut stats) } != 0
                || stats.f_flags & libc::MNT_LOCAL as u32 == 0
                || root.canonicalize().ok()? != root
            {
                return None;
            }
            let dirty = Arc::new(Mutex::new(Some(Vec::new())));
            let queue = dirty.clone();
            let mut stream =
                notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                    let mut queue = queue.lock().unwrap();
                    if let Some(events) = queue.as_mut() {
                        match event {
                            Ok(event)
                                if events.len() < 16384
                                    && !event.need_rescan()
                                    && !event.paths.is_empty() =>
                            {
                                events.push(event)
                            }
                            _ => *queue = None,
                        }
                    }
                })
                .ok()?;
            stream.watch(root, RecursiveMode::Recursive).ok()?;
            Some(Arc::new(Self {
                _stream: Mutex::new(stream),
                dirty,
            }))
        }

        pub fn add(&self, _: &str) -> bool {
            true
        }

        pub fn changes(&self, cache: Option<&Path>) -> Option<HashSet<String>> {
            let mut dirty = HashSet::new();
            let events = std::mem::take(self.dirty.lock().ok()?.as_mut()?);
            for event in events {
                for path in event.paths {
                    if own_write(&path, cache) {
                        continue;
                    }
                    // FSEvents cannot always pair the two sides of a rename.
                    if matches!(
                        event.kind,
                        notify::EventKind::Modify(notify::event::ModifyKind::Name(_))
                            | notify::EventKind::Remove(notify::event::RemoveKind::Folder)
                    ) {
                        return None;
                    }
                    dirty.insert(path.parent()?.to_str()?.to_owned());
                    dirty.insert(path.to_str()?.to_owned());
                }
            }
            Some(dirty)
        }
    }
}
