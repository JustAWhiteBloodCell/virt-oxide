//! A typed, lossless view over libvirt network XML, for the Virtual Network
//! Editor. Like [`crate::Domain`], it keeps the whole tree: NAT port
//! ranges, IPv6 addresses, DNS settings and anything else virt-oxide doesn't
//! edit survive a parse/serialise round trip.

use std::fmt;
use std::net::Ipv4Addr;
use std::str::FromStr;

use xmltree::{Element, EmitterConfig, ParserConfig, XMLNode};

use crate::{ModelError, child_or_insert, remove_children};

/// How a network reaches the outside world, in VMware's terms where they
/// exist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkMode {
    /// VMware's NAT: guests share the host's address. `dev` limits it to
    /// one host interface.
    Nat { dev: Option<String> },
    /// Guests have their own subnet, routed (not translated) by the host.
    Routed { dev: Option<String> },
    /// VMware's host-only: guests and the host, nothing else.
    Isolated,
    /// Routed with no firewall rules from libvirt.
    Open,
    /// VMware's bridged: guests join a bridge the host already has.
    Bridge(String),
    /// Guests attach straight to a host NIC with macvtap. The host itself
    /// can't reach them this way.
    Macvtap(String),
    /// Any other `<forward mode>` (vepa, passthrough, hostdev…), left alone.
    Other(String),
}

impl NetworkMode {
    /// Whether libvirt runs the network itself (own bridge, addresses, DHCP)
    /// rather than handing guests to something on the host.
    pub fn has_subnet(&self) -> bool {
        matches!(
            self,
            Self::Nat { .. } | Self::Routed { .. } | Self::Isolated | Self::Open
        )
    }

    /// Short label for tables: "NAT", "Host-only"...
    pub fn label(&self) -> &str {
        match self {
            Self::Nat { .. } => "NAT",
            Self::Routed { .. } => "Routed",
            Self::Isolated => "Host-only",
            Self::Open => "Open",
            Self::Bridge(_) => "Bridged",
            Self::Macvtap(_) => "Macvtap",
            Self::Other(m) => m,
        }
    }
}

/// An IPv4 subnet with the host's own address in it, as libvirt stores it
/// (`<ip address='192.168.122.1' netmask='255.255.255.0'>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ipv4Subnet {
    address: Ipv4Addr,
    prefix: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SubnetError {
    #[error("Write the subnet as an address and a prefix, like 192.168.100.0/24")]
    Format,
    #[error("A subnet needs a prefix from 8 to 30, so it has room for the host and guests")]
    Prefix,
}

impl Ipv4Subnet {
    pub fn new(address: Ipv4Addr, prefix: u8) -> Self {
        Self { address, prefix }
    }

    /// The host's address on the network.
    pub fn address(&self) -> Ipv4Addr {
        self.address
    }

    pub fn prefix(&self) -> u8 {
        self.prefix
    }

    pub fn netmask(&self) -> Ipv4Addr {
        Ipv4Addr::from(mask(self.prefix))
    }

    pub fn network(&self) -> Ipv4Addr {
        Ipv4Addr::from(u32::from(self.address) & mask(self.prefix))
    }

    fn broadcast(&self) -> u32 {
        u32::from(self.network()) | !mask(self.prefix)
    }

    pub fn contains(&self, ip: Ipv4Addr) -> bool {
        u32::from(ip) & mask(self.prefix) == u32::from(self.network())
    }

    pub fn overlaps(&self, other: &Self) -> bool {
        let p = self.prefix.min(other.prefix);
        u32::from(self.address) & mask(p) == u32::from(other.address) & mask(p)
    }

    /// Every address guests can get: all of the subnet but the network,
    /// broadcast and host addresses' end of it.
    pub fn default_dhcp_range(&self) -> (Ipv4Addr, Ipv4Addr) {
        let net = u32::from(self.network());
        let host = u32::from(self.address);
        let start = if host == net + 1 { net + 2 } else { net + 1 };
        let end = if host == self.broadcast() - 1 {
            self.broadcast() - 2
        } else {
            self.broadcast() - 1
        };
        (Ipv4Addr::from(start), Ipv4Addr::from(end))
    }

    /// `ip`, moved from `from` to the same place in this subnet. `None` if
    /// that place is outside this (smaller) subnet.
    fn translate(&self, from: &Self, ip: Ipv4Addr) -> Option<Ipv4Addr> {
        let offset = u32::from(ip).wrapping_sub(u32::from(from.network()));
        let moved = u32::from(self.network()).wrapping_add(offset);
        (offset < !mask(self.prefix)).then_some(Ipv4Addr::from(moved))
    }
}

fn mask(prefix: u8) -> u32 {
    if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - u32::from(prefix))
    }
}

impl fmt::Display for Ipv4Subnet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.network(), self.prefix)
    }
}

impl FromStr for Ipv4Subnet {
    type Err = SubnetError;

    /// "192.168.100.0/24": the host gets the first address (.1) unless a
    /// host address is given ("192.168.100.254/24").
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (addr, prefix) = s.trim().split_once('/').ok_or(SubnetError::Format)?;
        let addr: Ipv4Addr = addr.trim().parse().map_err(|_| SubnetError::Format)?;
        let prefix: u8 = prefix.trim().parse().map_err(|_| SubnetError::Format)?;
        if !(8..=30).contains(&prefix) {
            return Err(SubnetError::Prefix);
        }
        let net = u32::from(addr) & mask(prefix);
        let host = if u32::from(addr) == net {
            net + 1
        } else {
            u32::from(addr)
        };
        Ok(Self::new(Ipv4Addr::from(host), prefix))
    }
}

/// A DHCP reservation: this MAC (or host name) always gets this address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DhcpHost {
    pub mac: Option<String>,
    pub name: Option<String>,
    pub ip: Ipv4Addr,
}

pub struct Network {
    root: Element,
}

impl PartialEq for Network {
    fn eq(&self, other: &Self) -> bool {
        self.to_xml() == other.to_xml()
    }
}

impl fmt::Debug for Network {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_xml())
    }
}

impl Clone for Network {
    fn clone(&self) -> Self {
        Self {
            root: self.root.clone(),
        }
    }
}

impl Network {
    /// Parses `virNetworkGetXMLDesc` output.
    pub fn parse(xml: &str) -> Result<Self, ModelError> {
        let config = ParserConfig::new()
            .trim_whitespace(true)
            .whitespace_to_characters(true);
        let root = Element::parse_with_config(xml.as_bytes(), config)
            .map_err(|e| ModelError::Xml(e.to_string()))?;
        if root.name != "network" {
            return Err(ModelError::NotANetwork(root.name));
        }
        if root.get_child("name").is_none() {
            return Err(ModelError::Missing("name"));
        }
        Ok(Self { root })
    }

    /// A NAT network like libvirt's own `default`, with DHCP over the
    /// whole subnet.
    pub fn new_nat(name: &str, bridge: &str, subnet: Ipv4Subnet) -> Self {
        let mut n = Self::parse("<network><name>x</name></network>").expect("valid");
        crate::set_text(child_or_insert(&mut n.root, "name"), name);
        n.set_mode(&NetworkMode::Nat { dev: None });
        n.set_bridge(bridge);
        n.set_ipv4(Some(subnet));
        n.set_dhcp(true);
        n
    }

    pub fn to_xml(&self) -> String {
        let mut out = Vec::new();
        let config = EmitterConfig::new()
            .perform_indent(true)
            .indent_string("  ")
            .write_document_declaration(false);
        self.root
            .write_with_config(&mut out, config)
            .expect("writing XML to a Vec cannot fail");
        String::from_utf8(out).expect("xmltree writes UTF-8")
    }

    pub fn name(&self) -> &str {
        self.root
            .get_child("name")
            .and_then(crate::text_of)
            .unwrap_or_default()
    }

    pub fn set_name(&mut self, name: &str) {
        crate::set_text(child_or_insert(&mut self.root, "name"), name);
        // A new name is a new network to libvirt.
        remove_children(&mut self.root, "uuid");
    }

    pub fn mode(&self) -> NetworkMode {
        let Some(fwd) = self.root.get_child("forward") else {
            return NetworkMode::Isolated;
        };
        let dev = fwd.attributes.get("dev").cloned();
        match fwd.attributes.get("mode").map(String::as_str) {
            None | Some("nat") => NetworkMode::Nat { dev },
            Some("route") => NetworkMode::Routed { dev },
            Some("open") => NetworkMode::Open,
            Some("bridge") => {
                if let Some(b) = self.root.get_child("bridge")
                    && let Some(name) = b.attributes.get("name")
                {
                    NetworkMode::Bridge(name.clone())
                } else if let Some(dev) = fwd
                    .get_child("interface")
                    .and_then(|i| i.attributes.get("dev"))
                {
                    NetworkMode::Macvtap(dev.clone())
                } else {
                    NetworkMode::Other("bridge".into())
                }
            }
            Some(other) => NetworkMode::Other(other.to_owned()),
        }
    }

    pub fn set_mode(&mut self, mode: &NetworkMode) {
        let forward = |mode: &str, dev: &Option<String>, keep: &[&str], root: &mut Element| {
            let fwd = child_or_insert(root, "forward");
            fwd.attributes.clear();
            fwd.attributes.insert("mode".into(), mode.into());
            if let Some(d) = dev {
                fwd.attributes.insert("dev".into(), d.clone());
            }
            fwd.children.retain(|c| {
                c.as_element()
                    .is_some_and(|e| keep.contains(&e.name.as_str()))
            });
        };
        let drop_addressing = |root: &mut Element| {
            for name in ["ip", "mac", "dns", "domain"] {
                remove_children(root, name);
            }
        };
        match mode {
            NetworkMode::Nat { dev } => forward("nat", dev, &["nat"], &mut self.root),
            NetworkMode::Routed { dev } => forward("route", dev, &[], &mut self.root),
            NetworkMode::Open => forward("open", &None, &[], &mut self.root),
            NetworkMode::Isolated => remove_children(&mut self.root, "forward"),
            NetworkMode::Bridge(br) => {
                forward("bridge", &None, &[], &mut self.root);
                let b = child_or_insert(&mut self.root, "bridge");
                b.attributes.clear();
                b.attributes.insert("name".into(), br.clone());
                drop_addressing(&mut self.root);
            }
            NetworkMode::Macvtap(dev) => {
                forward("bridge", &None, &[], &mut self.root);
                let mut iface = Element::new("interface");
                iface.attributes.insert("dev".into(), dev.clone());
                child_or_insert(&mut self.root, "forward")
                    .children
                    .push(XMLNode::Element(iface));
                remove_children(&mut self.root, "bridge");
                drop_addressing(&mut self.root);
            }
            NetworkMode::Other(_) => {}
        }
    }

    /// The bridge libvirt creates for the network (`virbr0`); `None` when
    /// guests join a host bridge or NIC instead.
    pub fn bridge(&self) -> Option<&str> {
        if !self.mode().has_subnet() {
            return None;
        }
        self.root
            .get_child("bridge")
            .and_then(|b| b.attributes.get("name"))
            .map(String::as_str)
    }

    pub fn set_bridge(&mut self, name: &str) {
        let b = child_or_insert(&mut self.root, "bridge");
        b.attributes.insert("name".into(), name.into());
        b.attributes.entry("stp".into()).or_insert("on".into());
        b.attributes.entry("delay".into()).or_insert("0".into());
    }

    fn ipv4_el(&self) -> Option<&Element> {
        self.root
            .children
            .iter()
            .find_map(|c| c.as_element().filter(|e| e.name == "ip" && is_ipv4(e)))
    }

    fn ipv4_el_mut(&mut self) -> Option<&mut Element> {
        self.root.children.iter_mut().find_map(|c| match c {
            XMLNode::Element(e) if e.name == "ip" && is_ipv4(e) => Some(e),
            _ => None,
        })
    }

    pub fn ipv4(&self) -> Option<Ipv4Subnet> {
        let ip = self.ipv4_el()?;
        let address: Ipv4Addr = ip.attributes.get("address")?.parse().ok()?;
        let prefix = match (ip.attributes.get("prefix"), ip.attributes.get("netmask")) {
            (Some(p), _) => p.parse().ok()?,
            (None, Some(m)) => u32::from(m.parse::<Ipv4Addr>().ok()?).count_ones() as u8,
            (None, None) => 24,
        };
        Some(Ipv4Subnet::new(address, prefix))
    }

    /// Sets or removes the IPv4 subnet. DHCP ranges and reservations move
    /// with it, keeping their place in the subnet.
    pub fn set_ipv4(&mut self, subnet: Option<Ipv4Subnet>) {
        let Some(new) = subnet else {
            self.root
                .children
                .retain(|c| c.as_element().is_none_or(|e| e.name != "ip" || !is_ipv4(e)));
            return;
        };
        let old = self.ipv4();
        if self.ipv4_el().is_none() {
            let mut ip = Element::new("ip");
            ip.attributes.insert("address".into(), String::new());
            ip.attributes.insert("netmask".into(), String::new());
            // libvirt keeps <ip> after <bridge>, <mac> and <dns>.
            let at = self
                .root
                .children
                .iter()
                .position(|c| c.as_element().is_some_and(|e| e.name == "ip"))
                .unwrap_or(self.root.children.len());
            self.root.children.insert(at, XMLNode::Element(ip));
        }
        let ip = self.ipv4_el_mut().expect("just ensured");
        ip.attributes
            .insert("address".into(), new.address().to_string());
        if ip.attributes.contains_key("prefix") {
            ip.attributes
                .insert("prefix".into(), new.prefix().to_string());
        } else {
            ip.attributes
                .insert("netmask".into(), new.netmask().to_string());
        }
        let Some(old) = old else { return };
        let Some(dhcp) = ip.get_mut_child("dhcp") else {
            return;
        };
        let mut drop_range = false;
        for child in dhcp.children.iter_mut() {
            let XMLNode::Element(e) = child else { continue };
            for attr in ["start", "end", "ip"] {
                if let Some(v) = e.attributes.get(attr).and_then(|v| v.parse().ok()) {
                    match new.translate(&old, v) {
                        Some(moved) => {
                            e.attributes.insert(attr.into(), moved.to_string());
                        }
                        None if e.name == "range" => drop_range = true,
                        None => {}
                    }
                }
            }
        }
        if drop_range {
            remove_children(dhcp, "range");
            let (s, e) = new.default_dhcp_range();
            dhcp.children.insert(0, XMLNode::Element(range(s, e)));
        }
        // Reservations that no longer fit are dropped.
        dhcp.children.retain(|c| {
            c.as_element()
                .filter(|e| e.name == "host")
                .and_then(|e| e.attributes.get("ip"))
                .and_then(|v| v.parse().ok())
                .is_none_or(|ip| new.contains(ip))
        });
    }

    pub fn dhcp_range(&self) -> Option<(Ipv4Addr, Ipv4Addr)> {
        let r = self.ipv4_el()?.get_child("dhcp")?.get_child("range")?;
        Some((
            r.attributes.get("start")?.parse().ok()?,
            r.attributes.get("end")?.parse().ok()?,
        ))
    }

    /// Turns DHCP on (over the whole subnet) or off.
    pub fn set_dhcp(&mut self, on: bool) {
        let Some(subnet) = self.ipv4() else { return };
        let ip = self.ipv4_el_mut().expect("has ipv4");
        if !on {
            remove_children(ip, "dhcp");
            return;
        }
        let dhcp = child_or_insert(ip, "dhcp");
        if dhcp.get_child("range").is_none() {
            let (s, e) = subnet.default_dhcp_range();
            dhcp.children.insert(0, XMLNode::Element(range(s, e)));
        }
    }

    pub fn set_dhcp_range(&mut self, start: Ipv4Addr, end: Ipv4Addr) {
        if self.ipv4().is_none() {
            return;
        }
        let ip = self.ipv4_el_mut().expect("has ipv4");
        let dhcp = child_or_insert(ip, "dhcp");
        remove_children(dhcp, "range");
        dhcp.children.insert(0, XMLNode::Element(range(start, end)));
    }

    pub fn dhcp_hosts(&self) -> Vec<DhcpHost> {
        let Some(dhcp) = self.ipv4_el().and_then(|ip| ip.get_child("dhcp")) else {
            return Vec::new();
        };
        dhcp.children
            .iter()
            .filter_map(XMLNode::as_element)
            .filter(|e| e.name == "host")
            .filter_map(|e| {
                Some(DhcpHost {
                    mac: e.attributes.get("mac").cloned(),
                    name: e.attributes.get("name").cloned(),
                    ip: e.attributes.get("ip")?.parse().ok()?,
                })
            })
            .collect()
    }

    pub fn add_dhcp_host(&mut self, host: &DhcpHost) {
        if self.ipv4().is_none() {
            return;
        }
        let dhcp = child_or_insert(self.ipv4_el_mut().expect("has ipv4"), "dhcp");
        dhcp.children.push(XMLNode::Element(host_el(host)));
    }

    pub fn remove_dhcp_host(&mut self, ip: Ipv4Addr) {
        let Some(dhcp) = self.ipv4_el_mut().and_then(|e| e.get_mut_child("dhcp")) else {
            return;
        };
        let ip = ip.to_string();
        dhcp.children.retain(|c| {
            c.as_element()
                .is_none_or(|e| e.name != "host" || e.attributes.get("ip") != Some(&ip))
        });
    }
}

/// The `<host>` element libvirt's `virNetworkUpdate` takes for a
/// reservation.
pub fn dhcp_host_xml(host: &DhcpHost) -> String {
    let mut out = Vec::new();
    host_el(host)
        .write_with_config(
            &mut out,
            EmitterConfig::new().write_document_declaration(false),
        )
        .expect("writing XML to a Vec cannot fail");
    String::from_utf8(out).expect("xmltree writes UTF-8")
}

fn host_el(host: &DhcpHost) -> Element {
    let mut e = Element::new("host");
    if let Some(m) = &host.mac {
        e.attributes.insert("mac".into(), m.clone());
    }
    if let Some(n) = &host.name {
        e.attributes.insert("name".into(), n.clone());
    }
    e.attributes.insert("ip".into(), host.ip.to_string());
    e
}

fn range(start: Ipv4Addr, end: Ipv4Addr) -> Element {
    let mut r = Element::new("range");
    r.attributes.insert("start".into(), start.to_string());
    r.attributes.insert("end".into(), end.to_string());
    r
}

fn is_ipv4(e: &Element) -> bool {
    e.attributes.get("family").is_none_or(|f| f == "ipv4")
}
