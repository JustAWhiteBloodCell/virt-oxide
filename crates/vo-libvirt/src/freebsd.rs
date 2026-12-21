//! FreeBSD hosts. libvirt's bhyve driver has no node-device or interface
//! API, so what libvirt can't tell us comes from the host's own tools, run
//! over the same ssh connection as libvirt (or locally for `bhyve:///`).

use std::io;
use std::process::Command;

use crate::HostNic;
use crate::tunnel::{SshTarget, exec_args};

/// Interface groups that are plumbing, not something to bridge a VM onto:
/// VM taps, loopback, jails' epairs, tunnels, VLANs, pf's log.
const SKIP_GROUPS: &[&str] = &[
    "tap", "lo", "epair", "tun", "wg", "vlan", "pflog", "pfsync", "enc", "gif", "gre",
];

/// The network cards and bridges in `ifconfig`'s output, by name. Bridges
/// (libvirt's `virbrN` too) are not physical.
pub fn parse_ifconfig(text: &str) -> Vec<HostNic> {
    struct Iface {
        name: String,
        mac: Option<String>,
        groups: Vec<String>,
        media: bool,
    }
    let mut ifaces: Vec<Iface> = Vec::new();
    for line in text.lines() {
        if !line.starts_with(char::is_whitespace) {
            if let Some((name, _)) = line.split_once(": flags=") {
                ifaces.push(Iface {
                    name: name.to_owned(),
                    mac: None,
                    groups: Vec::new(),
                    media: false,
                });
            }
            continue;
        }
        let Some(cur) = ifaces.last_mut() else {
            continue;
        };
        let line = line.trim();
        if let Some(mac) = line.strip_prefix("ether ") {
            cur.mac = mac.split_whitespace().next().map(str::to_owned);
        } else if let Some(g) = line.strip_prefix("groups:") {
            cur.groups = g.split_whitespace().map(str::to_owned).collect();
        } else if line.starts_with("media:") {
            cur.media = true;
        }
    }
    let mut out: Vec<HostNic> = ifaces
        .into_iter()
        .filter_map(|i| {
            let bridge = i.groups.iter().any(|g| g == "bridge");
            let skip = i.groups.iter().any(|g| SKIP_GROUPS.contains(&g.as_str()));
            (bridge || (i.media && !skip)).then_some(HostNic {
                name: i.name,
                mac: i.mac,
                physical: !bridge,
            })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Runs `command` on the host behind libvirt URI `uri`: over libvirt's
/// own ssh connection, or here for a local URI. Its output, or why not.
pub fn run_on_host(uri: &str, command: &str) -> io::Result<String> {
    let out = match SshTarget::from_uri(uri) {
        Some(t) => Command::new("ssh").args(exec_args(&t, command)).output()?,
        None => Command::new("sh").args(["-c", command]).output()?,
    };
    if !out.status.success() {
        return Err(io::Error::other(format!(
            "`{command}` failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Asks pf for its state (only root may), then rc.conf, then pf.conf, for
/// [`pf_issue`]. In `sh`, since the login shell may be csh.
pub const PF_CHECK: &str = "sh -c 'pfctl -s info 2>/dev/null | head -1; echo @@; \
sysrc -n pf_enable 2>/dev/null; echo @@; cat /etc/pf.conf 2>/dev/null'";

/// Why libvirt's NAT networks can't reach out on a FreeBSD host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PfIssue {
    #[error(
        "NAT networks on this host can't reach the internet: pf is off, and libvirt's NAT is pf rules. As root, put nat-anchor \"libvirt/*\" and anchor \"libvirt/*\" in /etc/pf.conf (with pass all if it has no other rules), then run sysrc pf_enable=YES and service pf start."
    )]
    Off,
    #[error(
        "NAT networks on this host can't reach the internet: /etc/pf.conf doesn't load libvirt's rules. As root, add nat-anchor \"libvirt/*\" and anchor \"libvirt/*\" to it, then run service pf reload."
    )]
    NoAnchors,
}

/// What's wrong with pf for libvirt, from [`PF_CHECK`]'s output. `None`
/// when it's fine or the check didn't run.
pub fn pf_issue(output: &str) -> Option<PfIssue> {
    let mut parts = output.split("@@");
    let (status, rc, conf) = (parts.next()?, parts.next()?, parts.next()?);
    let on = match status.trim() {
        s if s.starts_with("Status: Enabled") => true,
        s if s.starts_with("Status: Disabled") => false,
        _ => rc.trim().eq_ignore_ascii_case("YES"),
    };
    if !on {
        return Some(PfIssue::Off);
    }
    let includes = |kw: &str| {
        conf.lines().any(|l| {
            let mut w = l.split_whitespace();
            w.next() == Some(kw) && w.next().is_some_and(|a| a.trim_matches('"') == "libvirt/*")
        })
    };
    (!(includes("nat-anchor") && includes("anchor"))).then_some(PfIssue::NoAnchors)
}
