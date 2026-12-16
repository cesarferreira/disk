// What the dashboard reads: a scan, the disk it is on, and how to start it over.

use crate::scan::Scan;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DiskSpace {
    // Bytes.
    pub total: f64,
    pub free: f64,
}

pub trait Source {
    /// Whether it reads the real filesystem: only then can things be deleted.
    fn live(&self) -> bool;
    /// How the scan root is shown, such as "~".
    fn label(&self) -> &str;
    fn scan(&self) -> &Scan;
    /// The refresh in progress when scan() is a read-only preview.
    fn refresh(&self) -> Option<&Scan> {
        None
    }
    fn scan_mut(&mut self) -> &mut Scan;
    fn disk(&self) -> DiskSpace;
    /// The wall clock, in milliseconds: file ages are counted from it.
    fn now(&self) -> f64;
    /// Called every frame with seconds since the dashboard started: the demo scans here, and the
    /// live source adds what its workers found.
    fn tick(&mut self, time: f64);
    /// Starts a new scan of the same root.
    fn restart(&mut self);
    /// Stops scanning for good: the dashboard is leaving this source.
    fn stop(&mut self);
}

/// Milliseconds since the epoch.
pub fn wall_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |since| since.as_secs_f64() * 1000.0)
}
