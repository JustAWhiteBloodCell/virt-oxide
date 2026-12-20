//! Live usage of a running VM: CPU, memory, disk and network, over the
//! last minute, worked out from libvirt's counters.

use std::collections::VecDeque;

use vo_libvirt::DomainStats;

/// A VM's recent samples, oldest first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UsageHistory {
    samples: VecDeque<DomainStats>,
}

impl UsageHistory {
    /// Rates kept: a minute of one-second samples.
    pub const POINTS: usize = 60;

    pub fn push(&mut self, s: DomainStats) {
        self.samples.push_back(s);
        while self.samples.len() > Self::POINTS + 1 {
            self.samples.pop_front();
        }
    }

    pub fn latest(&self) -> Option<&DomainStats> {
        self.samples.back()
    }

    /// Each pair of neighbouring samples, with the seconds between them.
    fn pairs(&self) -> impl Iterator<Item = (&DomainStats, &DomainStats, f64)> {
        self.samples
            .iter()
            .zip(self.samples.iter().skip(1))
            .filter_map(|(a, b)| {
                let secs = b.at_ns.checked_sub(a.at_ns)? as f64 / 1e9;
                (secs > 0.).then_some((a, b, secs))
            })
    }

    /// Guest CPU use, 0–100 % of all its vCPUs.
    pub fn cpu_percent(&self) -> Vec<f32> {
        self.pairs()
            .map(|(a, b, secs)| {
                let used = b.cpu_ns.saturating_sub(a.cpu_ns) as f64 / 1e9;
                let pct = used / (secs * f64::from(b.vcpus.max(1))) * 100.;
                pct.clamp(0., 100.) as f32
            })
            .collect()
    }

    /// Memory the guest uses (or has, without a balloon driver), as a
    /// percentage of what it has.
    pub fn memory_percent(&self) -> Vec<f32> {
        self.samples
            .iter()
            .skip(self.samples.len().saturating_sub(Self::POINTS))
            .map(|s| {
                let used = s.memory_used_kib.unwrap_or(s.memory_kib) as f64;
                (used / s.memory_kib.max(1) as f64 * 100.).clamp(0., 100.) as f32
            })
            .collect()
    }

    /// Bytes read plus written per second.
    pub fn disk_bytes_per_sec(&self) -> Vec<f64> {
        self.rate(|s| s.disk_read + s.disk_write)
    }

    /// Bytes received plus sent per second.
    pub fn net_bytes_per_sec(&self) -> Vec<f64> {
        self.rate(|s| s.net_rx + s.net_tx)
    }

    fn rate(&self, f: impl Fn(&DomainStats) -> u64) -> Vec<f64> {
        self.pairs()
            .map(|(a, b, secs)| f(b).saturating_sub(f(a)) as f64 / secs)
            .collect()
    }
}

/// A byte rate as a system monitor writes it: `0 B/s`, `1.5 KiB/s`.
pub fn fmt_rate(bytes_per_sec: f64) -> String {
    const UNITS: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];
    if bytes_per_sec < 1024. {
        return format!("{} B/s", bytes_per_sec.round() as u64);
    }
    let mut v = bytes_per_sec / 1024.;
    let mut unit = 0;
    while v >= 1024. && unit + 1 < UNITS.len() {
        v /= 1024.;
        unit += 1;
    }
    format!("{v:.1} {}/s", UNITS[unit])
}
