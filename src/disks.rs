// The disks the picker offers: your home folder first, then every mounted filesystem that holds
// files, without the kernel's own (proc, sysfs, tmpfs…) and the system's small boot partitions.

use std::ffi::CString;
use std::process::Command;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mount {
    pub device: String,
    pub path: String,
    pub kind: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiskInfo {
    pub label: String,
    pub path: String,
    pub kind: String,
    // Bytes.
    pub total: f64,
    pub used: f64,
    pub free: f64,
}

const PSEUDO: &[&str] = &[
    "proc",
    "sysfs",
    "tmpfs",
    "devtmpfs",
    "devpts",
    "overlay",
    "squashfs",
    "cgroup",
    "cgroup2",
    "mqueue",
    "securityfs",
    "debugfs",
    "tracefs",
    "pstore",
    "bpf",
    "autofs",
    "hugetlbfs",
    "configfs",
    "fusectl",
    "efivarfs",
    "binfmt_misc",
    "nsfs",
    "ramfs",
    "rpc_pipefs",
    "devfs",
    "nullfs",
    "fdesc",
    "selinuxfs",
    "vfat",
    "msdos",
];
// Where the system keeps what isn't yours: boot partitions, snaps, containers, and on macOS the
// volumes behind the root one (your home folder is listed on its own).
const SYSTEM: &[&str] = &[
    "/boot",
    "/snap",
    "/run",
    "/sys",
    "/proc",
    "/dev",
    "/var/lib/docker",
    "/var/snap",
    "/System/Volumes",
    "/private/var/vm",
];

/// `/proc/self/mounts` lines: device, mount point, type; spaces in paths are written as \040.
pub fn parse_proc_mounts(text: &str) -> Vec<Mount> {
    fn unescape(value: &str) -> String {
        let bytes = value.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut index = 0;
        while index < bytes.len() {
            if bytes[index] == b'\\'
                && index + 3 < bytes.len()
                && bytes[index + 1..index + 4].iter().all(u8::is_ascii_digit)
                && let Ok(code) = u8::from_str_radix(&value[index + 1..index + 4], 8)
            {
                out.push(code);
                index += 4;
                continue;
            }
            out.push(bytes[index]);
            index += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split(' ');
            let (device, path, kind) = (fields.next()?, fields.next()?, fields.next()?);
            if device.is_empty() || path.is_empty() || kind.is_empty() {
                return None;
            }
            Some(Mount {
                device: unescape(device),
                path: unescape(path),
                kind: kind.to_string(),
            })
        })
        .collect()
}

/// macOS `mount` lines: "/dev/disk3s1 on /Volumes/Backup (apfs, local, journaled)".
pub fn parse_bsd_mounts(text: &str) -> Vec<Mount> {
    text.lines()
        .filter_map(|line| {
            let (device, rest) = line.split_once(" on ")?;
            let (path, options) = rest.rsplit_once(" (")?;
            let kind: String = options
                .chars()
                .take_while(|&c| c != ',' && c != ')')
                .collect();
            if device.is_empty() || path.is_empty() || kind.is_empty() {
                return None;
            }
            Some(Mount {
                device: device.to_string(),
                path: path.to_string(),
                kind,
            })
        })
        .collect()
}

/// The mounts worth scanning: real filesystems outside the system's own places, each once.
pub fn worth_scanning(mounts: &[Mount]) -> Vec<Mount> {
    let mut seen = std::collections::HashSet::new();
    mounts
        .iter()
        .filter(|mount| {
            let system = SYSTEM
                .iter()
                .any(|place| mount.path == *place || mount.path.starts_with(&format!("{place}/")));
            !PSEUDO.contains(&mount.kind.as_str()) && !system && seen.insert(mount.path.clone())
        })
        .cloned()
        .collect()
}

/// Every mount, or None when they can't be read.
pub fn read_mounts() -> Option<Vec<Mount>> {
    if cfg!(target_os = "linux") {
        let text = std::fs::read_to_string("/proc/self/mounts").ok()?;
        return Some(parse_proc_mounts(&text));
    }
    let output = Command::new("mount").output().ok()?;
    output
        .status
        .success()
        .then(|| parse_bsd_mounts(&String::from_utf8_lossy(&output.stdout)))
}

/// The size of the filesystem `path` is on, in bytes: total, used, and free to you.
pub fn space(path: &str) -> Option<(f64, f64, f64)> {
    let path = CString::new(path).ok()?;
    #[cfg(target_os = "macos")]
    {
        // statvfs counts in 32 bits on macOS; statfs doesn't.
        let mut stats: libc::statfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statfs(path.as_ptr(), &mut stats) } != 0 {
            return None;
        }
        let unit = stats.f_bsize as f64;
        let total = stats.f_blocks as f64 * unit;
        Some((
            total,
            total - stats.f_bfree as f64 * unit,
            stats.f_bavail as f64 * unit,
        ))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(path.as_ptr(), &mut stats) } != 0 {
            return None;
        }
        let unit = stats.f_frsize as f64;
        let total = stats.f_blocks as f64 * unit;
        Some((
            total,
            total - stats.f_bfree as f64 * unit,
            stats.f_bavail as f64 * unit,
        ))
    }
}

fn info_of(label: &str, path: &str, kind: &str) -> Option<DiskInfo> {
    let (total, used, free) = space(path)?;
    Some(DiskInfo {
        label: label.to_string(),
        path: path.to_string(),
        kind: kind.to_string(),
        total,
        used,
        free,
    })
}

/// Your home folder, then the other disks, largest first. A home folder that is a mount isn't
/// listed twice.
pub fn list_disks(home: &str, mounts: &[Mount]) -> Vec<DiskInfo> {
    let usable = worth_scanning(mounts);
    let kind_at = |path: &str| {
        usable
            .iter()
            .find(|mount| mount.path == path)
            .map(|mount| mount.kind.clone())
    };
    let kind = kind_at(home).or_else(|| kind_at("/")).unwrap_or_default();
    let mut disks: Vec<DiskInfo> = info_of("~", home, &kind).into_iter().collect();
    let mut rest: Vec<DiskInfo> = usable
        .iter()
        .filter(|mount| mount.path != home)
        .filter_map(|mount| info_of(&mount.path, &mount.path, &mount.kind))
        .filter(|info| info.total > 0.0)
        .collect();
    rest.sort_by(|left, right| right.total.total_cmp(&left.total));
    disks.extend(rest);
    disks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mounts_are_read_from_linux_and_macos_and_only_disks_with_your_files_are_kept() {
        let linux = parse_proc_mounts(
            &[
                "/dev/root / ext4 rw,relatime 0 0",
                "proc /proc proc rw 0 0",
                "tmpfs /run tmpfs rw 0 0",
                "/dev/sda15 /boot/efi vfat rw 0 0",
                "/dev/sdc /workspace xfs rw 0 0",
                "server:/share /home/me nfs4 rw 0 0",
                "/dev/sdd /mnt/My\\040Disk ext4 rw 0 0",
                "overlay /var/lib/docker/overlay2/x/merged overlay rw 0 0",
            ]
            .join("\n"),
        );
        let paths: Vec<String> = worth_scanning(&linux).into_iter().map(|m| m.path).collect();
        assert_eq!(paths, ["/", "/workspace", "/home/me", "/mnt/My Disk"]);

        let mac = parse_bsd_mounts(
            &[
                "/dev/disk3s1s1 on / (apfs, sealed, local, read-only, journaled)",
                "devfs on /dev (devfs, local, nobrowse)",
                "/dev/disk3s5 on /System/Volumes/Data (apfs, local, journaled, nobrowse)",
                "/dev/disk5s1 on /Volumes/Backup Drive (apfs, local, nodev, nosuid, journaled)",
            ]
            .join("\n"),
        );
        let kept: Vec<(String, String)> = worth_scanning(&mac)
            .into_iter()
            .map(|m| (m.path, m.kind))
            .collect();
        assert_eq!(
            kept,
            [
                ("/".to_string(), "apfs".to_string()),
                ("/Volumes/Backup Drive".to_string(), "apfs".to_string())
            ]
        );
    }
}
