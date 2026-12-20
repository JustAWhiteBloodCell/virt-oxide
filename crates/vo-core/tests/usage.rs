//! Live usage: rates worked out from a VM's counters between samples.

use vo_core::usage::{UsageHistory, fmt_rate};
use vo_libvirt::DomainStats;

fn sample(sec: u64, cpu_ns: u64, disk: u64, net: u64) -> DomainStats {
    DomainStats {
        at_ns: sec * 1_000_000_000,
        cpu_ns,
        vcpus: 2,
        memory_kib: 4 << 20,
        memory_used_kib: Some(1 << 20),
        disk_read: disk,
        disk_write: disk / 2,
        net_rx: net,
        net_tx: net / 4,
    }
}

#[test]
fn one_sample_has_no_rates_yet() {
    let mut h = UsageHistory::default();
    h.push(sample(0, 0, 0, 0));
    assert!(h.cpu_percent().is_empty());
    assert_eq!(h.memory_percent(), vec![25.0]);
}

#[test]
fn rates_come_from_the_change_between_samples() {
    let mut h = UsageHistory::default();
    h.push(sample(10, 0, 0, 0));
    // One second later: one of two vCPUs busy, 2 MiB read, 1 MiB written,
    // 400 KiB received and 100 KiB sent.
    h.push(sample(11, 1_000_000_000, 2 << 20, 400 << 10));
    assert_eq!(h.cpu_percent(), vec![50.0]);
    assert_eq!(h.disk_bytes_per_sec(), vec![(3 << 20) as f64]);
    assert_eq!(h.net_bytes_per_sec(), vec![(500 << 10) as f64]);
}

#[test]
fn counters_that_go_backwards_mean_a_restart_not_a_negative_rate() {
    let mut h = UsageHistory::default();
    h.push(sample(10, 5_000_000_000, 9 << 20, 9 << 20));
    h.push(sample(11, 0, 0, 0));
    assert_eq!(h.cpu_percent(), vec![0.0]);
    assert_eq!(h.disk_bytes_per_sec(), vec![0.0]);
}

#[test]
fn only_the_last_minute_is_kept() {
    let mut h = UsageHistory::default();
    for s in 0..200 {
        h.push(sample(s, s * 100_000_000, 0, 0));
    }
    assert_eq!(h.cpu_percent().len(), UsageHistory::POINTS);
    assert!(h.cpu_percent().iter().all(|&p| (p - 5.0).abs() < 1e-3));
}

#[test]
fn rates_read_like_a_system_monitor() {
    assert_eq!(fmt_rate(0.0), "0 B/s");
    assert_eq!(fmt_rate(1536.0), "1.5 KiB/s");
    assert_eq!(fmt_rate((3 << 20) as f64), "3.0 MiB/s");
}
