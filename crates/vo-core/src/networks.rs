//! The Virtual Network Editor's logic: the table summary of each network,
//! checks before saving, defaults for a new network, and the plan of libvirt
//! calls that saving takes. Reservation changes go in live; anything else
//! on a running network needs a restart, which the editor warns about.

use std::net::Ipv4Addr;

use vo_libvirt::NetworkDef;
use vo_model::network::{Ipv4Subnet, Network, NetworkMode, dhcp_host_xml};

/// One row of the editor's table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    /// "NAT", "Host-only", "Bridged"...
    pub kind: String,
    /// What it reaches outside the host: "NAT", a host NIC or bridge, "—".
    pub external: String,
    /// The libvirt bridge the host itself is on, or "—".
    pub host: String,
    pub dhcp: bool,
    /// "192.168.122.0/24" or "—".
    pub subnet: String,
}

const NONE: &str = "—";

pub fn summary(n: &Network) -> Summary {
    let mode = n.mode();
    let external = match &mode {
        NetworkMode::Nat { dev: None } => "NAT".into(),
        NetworkMode::Nat { dev: Some(d) } => format!("NAT via {d}"),
        NetworkMode::Routed { dev: None } => "Routed".into(),
        NetworkMode::Routed { dev: Some(d) } => format!("Routed via {d}"),
        NetworkMode::Open => "Routed".into(),
        NetworkMode::Bridge(b) | NetworkMode::Macvtap(b) => b.clone(),
        NetworkMode::Isolated | NetworkMode::Other(_) => NONE.into(),
    };
    Summary {
        kind: mode.label().to_owned(),
        external,
        host: n.bridge().unwrap_or(NONE).to_owned(),
        dhcp: n.dhcp_range().is_some(),
        subnet: n.ipv4().map_or_else(|| NONE.into(), |s| s.to_string()),
    }
}

/// Checks `n` against the host's networks. When editing (`is_new` false),
/// the network in `all` with `n`'s name is `n` itself before the edit. The
/// error reads as a sentence for the dialog.
pub fn validate(n: &Network, all: &[Network], is_new: bool) -> Result<(), String> {
    let name = n.name().trim();
    if name.is_empty() {
        return Err("Give the network a name.".into());
    }
    if is_new && all.iter().any(|o| o.name() == name) {
        return Err(format!("There is already a network named {name}."));
    }
    let others: Vec<&Network> = all.iter().filter(|o| o.name() != name).collect();
    match n.mode() {
        NetworkMode::Bridge(b) if b.trim().is_empty() => {
            return Err("Pick the host bridge to connect to.".into());
        }
        NetworkMode::Macvtap(d) if d.trim().is_empty() => {
            return Err("Pick the host network card to use.".into());
        }
        _ => {}
    }
    if let Some(b) = n.bridge()
        && let Some(o) = others.iter().find(|o| o.bridge() == Some(b))
    {
        return Err(format!("{} already uses the bridge {b}.", o.name()));
    }
    let Some(subnet) = n.ipv4() else {
        return Ok(());
    };
    for o in &others {
        if let Some(theirs) = o.ipv4().filter(|t| t.overlaps(&subnet)) {
            return Err(format!("{subnet} overlaps {} ({theirs}).", o.name()));
        }
    }
    if let Some((start, end)) = n.dhcp_range()
        && (!subnet.contains(start) || !subnet.contains(end) || start > end)
    {
        return Err(format!(
            "The DHCP range {start} – {end} must be inside {subnet}."
        ));
    }
    let hosts = n.dhcp_hosts();
    for (i, h) in hosts.iter().enumerate() {
        if !subnet.contains(h.ip) {
            return Err(format!("The reservation {} is outside {subnet}.", h.ip));
        }
        if h.ip == subnet.address() {
            return Err(format!("{} is the host's own address.", h.ip));
        }
        if hosts[..i].iter().any(|o| o.ip == h.ip) {
            return Err(format!("{} is reserved twice.", h.ip));
        }
    }
    Ok(())
}

/// A new NAT network that clashes with nothing in `existing`:
/// `networkN`, the next free `virbrN`, and the first free
/// 192.168.100+.0/24.
pub fn suggest_new(existing: &[Network]) -> Network {
    let name = (1..)
        .map(|i| format!("network{i}"))
        .find(|n| existing.iter().all(|e| e.name() != n))
        .expect("a free name");
    let bridge = (0..)
        .map(|i| format!("virbr{i}"))
        .find(|b| existing.iter().all(|e| e.bridge() != Some(b.as_str())))
        .expect("a free bridge");
    let subnet = (100..=254)
        .chain(0..100)
        .map(|third| Ipv4Subnet::new(Ipv4Addr::new(192, 168, third, 1), 24))
        .find(|s| {
            existing
                .iter()
                .filter_map(Network::ipv4)
                .all(|o| !o.overlaps(s))
        })
        .unwrap_or_else(|| Ipv4Subnet::new(Ipv4Addr::new(10, 200, 0, 1), 24));
    Network::new_nat(&name, &bridge, subnet)
}

/// The libvirt calls that saving one network takes, in order: define,
/// stop and start again (`restart`), `start` or `stop`, autostart, then
/// live DHCP reservation updates.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NetworkPlan {
    pub name: String,
    pub define: Option<String>,
    pub restart: bool,
    pub start: bool,
    pub stop: bool,
    pub autostart: Option<bool>,
    /// `<host>` elements to add and remove without a restart.
    pub add_hosts: Vec<String>,
    pub remove_hosts: Vec<String>,
}

impl NetworkPlan {
    pub fn is_empty(&self) -> bool {
        self.define.is_none()
            && !self.restart
            && !self.start
            && !self.stop
            && self.autostart.is_none()
            && self.add_hosts.is_empty()
            && self.remove_hosts.is_empty()
    }

    /// Whether VMs on the network lose their connection.
    pub fn changes_anything_running(&self) -> bool {
        self.restart || self.stop
    }
}

/// How the network should be left: running now, and started with the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wanted {
    pub running: bool,
    pub autostart: bool,
}

/// What saving `after` takes, given the host's current `before` (`None` for
/// a new network).
pub fn plan(before: Option<&NetworkDef>, after: &Network, want: Wanted) -> NetworkPlan {
    let name = after.name().to_owned();
    let Some(before) = before else {
        return NetworkPlan {
            name,
            define: Some(after.to_xml()),
            start: want.running,
            autostart: want.autostart.then_some(true),
            ..Default::default()
        };
    };
    let mut p = NetworkPlan {
        name,
        autostart: (before.autostart != want.autostart).then_some(want.autostart),
        start: want.running && !before.active,
        stop: !want.running && before.active,
        ..Default::default()
    };
    // A running network that stays running restarts to pick up a new definition.
    let restart = before.active && want.running;
    let Ok(old) = Network::parse(&before.xml) else {
        p.define = Some(after.to_xml());
        p.restart = restart;
        return p;
    };
    // Compare with the reservations taken out: if that is all that
    // changed, libvirt can apply it live.
    let strip = |n: &Network| {
        let mut n = n.clone();
        for h in n.dhcp_hosts() {
            n.remove_dhcp_host(h.ip);
        }
        n.to_xml()
    };
    if strip(&old) == strip(after) {
        let (was, now) = (old.dhcp_hosts(), after.dhcp_hosts());
        p.remove_hosts = was
            .iter()
            .filter(|h| !now.contains(h))
            .map(dhcp_host_xml)
            .collect();
        p.add_hosts = now
            .iter()
            .filter(|h| !was.contains(h))
            .map(dhcp_host_xml)
            .collect();
    } else {
        p.define = Some(after.to_xml());
        p.restart = restart;
    }
    p
}
