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
