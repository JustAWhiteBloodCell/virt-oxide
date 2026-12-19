//! Virtual networks: typed edits over libvirt network XML that keep what
//! virt-oxide doesn't understand (NAT port ranges, IPv6, DNS).

use std::net::Ipv4Addr;

use vo_model::network::{DhcpHost, Ipv4Subnet, Network, NetworkMode};

const DEFAULT: &str = include_str!("fixtures/networks/default.xml");
const ISOLATED: &str = include_str!("fixtures/networks/isolated.xml");
const HOST_BRIDGE: &str = include_str!("fixtures/networks/host-bridge.xml");
const MACVTAP: &str = include_str!("fixtures/networks/macvtap.xml");

fn ip(s: &str) -> Ipv4Addr {
    s.parse().unwrap()
}

#[test]
fn reads_the_default_nat_network() {
    let n = Network::parse(DEFAULT).unwrap();
    assert_eq!(n.name(), "default");
    assert_eq!(n.mode(), NetworkMode::Nat { dev: None });
    assert_eq!(n.bridge(), Some("virbr0"));
    let subnet = n.ipv4().unwrap();
    assert_eq!(subnet, Ipv4Subnet::new(ip("192.168.122.1"), 24));
    assert_eq!(subnet.to_string(), "192.168.122.0/24");
    assert_eq!(subnet.netmask(), ip("255.255.255.0"));
    assert_eq!(
        n.dhcp_range(),
        Some((ip("192.168.122.2"), ip("192.168.122.254")))
    );
    assert_eq!(
        n.dhcp_hosts(),
        [DhcpHost {
            mac: Some("52:54:00:6c:3c:01".into()),
            name: Some("win11-dev".into()),
            ip: ip("192.168.122.10"),
        }]
    );
}

#[test]
fn reads_the_other_modes() {
    let iso = Network::parse(ISOLATED).unwrap();
    assert_eq!(iso.mode(), NetworkMode::Isolated);
    assert_eq!(iso.ipv4(), Some(Ipv4Subnet::new(ip("10.10.0.1"), 24)));
    assert_eq!(iso.dhcp_range(), None);
    let br = Network::parse(HOST_BRIDGE).unwrap();
    assert_eq!(br.mode(), NetworkMode::Bridge("br0".into()));
    assert_eq!(br.bridge(), None, "br0 belongs to the host, not libvirt");
    assert_eq!(br.ipv4(), None);
    let mv = Network::parse(MACVTAP).unwrap();
    assert_eq!(mv.mode(), NetworkMode::Macvtap("enp5s0".into()));
}

#[test]
fn unchanged_networks_round_trip() {
    for xml in [DEFAULT, ISOLATED, HOST_BRIDGE, MACVTAP] {
        let n = Network::parse(xml).unwrap();
        assert_eq!(Network::parse(&n.to_xml()).unwrap(), n);
    }
}

#[test]
fn moving_the_subnet_moves_dhcp_and_reservations_with_it() {
    let mut n = Network::parse(DEFAULT).unwrap();
    n.set_ipv4(Some(Ipv4Subnet::new(ip("10.0.8.1"), 24)));
    assert_eq!(n.ipv4(), Some(Ipv4Subnet::new(ip("10.0.8.1"), 24)));
    assert_eq!(n.dhcp_range(), Some((ip("10.0.8.2"), ip("10.0.8.254"))));
    assert_eq!(n.dhcp_hosts()[0].ip, ip("10.0.8.10"));
    let xml = n.to_xml();
    assert!(xml.contains("netmask=\"255.255.255.0\""), "{xml}");
    // What we don't edit stays.
    assert!(xml.contains("<port start=\"1024\" end=\"65535\""), "{xml}");
    assert!(xml.contains("fd00:122::1"), "{xml}");
}

#[test]
fn dhcp_turns_off_and_back_on_with_the_whole_subnet() {
    let mut n = Network::parse(ISOLATED).unwrap();
    n.set_dhcp(true);
    assert_eq!(n.dhcp_range(), Some((ip("10.10.0.2"), ip("10.10.0.254"))));
    n.set_dhcp(false);
    assert_eq!(n.dhcp_range(), None);
    assert!(!n.to_xml().contains("dhcp"));
}

#[test]
fn reservations_are_added_and_removed() {
    let mut n = Network::parse(DEFAULT).unwrap();
    n.add_dhcp_host(&DhcpHost {
        mac: Some("52:54:00:aa:bb:cc".into()),
        name: Some("arch-gpu".into()),
        ip: ip("192.168.122.11"),
    });
    assert_eq!(n.dhcp_hosts().len(), 2);
    n.remove_dhcp_host(ip("192.168.122.10"));
    assert_eq!(n.dhcp_hosts()[0].name.as_deref(), Some("arch-gpu"));
}

#[test]
fn switching_nat_to_a_host_bridge_drops_libvirts_own_addressing() {
    let mut n = Network::parse(DEFAULT).unwrap();
    n.set_mode(&NetworkMode::Bridge("br0".into()));
    assert_eq!(n.mode(), NetworkMode::Bridge("br0".into()));
    assert_eq!(n.ipv4(), None);
    let xml = n.to_xml();
    assert!(!xml.contains("<ip"), "{xml}");
    assert!(!xml.contains("<mac"), "{xml}");
    assert!(!xml.contains("<nat"), "{xml}");
    assert!(!xml.contains("stp="), "{xml}");
}

#[test]
fn switching_a_bridge_to_nat_needs_a_libvirt_bridge_and_subnet() {
    let mut n = Network::parse(HOST_BRIDGE).unwrap();
    n.set_mode(&NetworkMode::Nat { dev: None });
    n.set_bridge("virbr3");
    n.set_ipv4(Some(Ipv4Subnet::new(ip("192.168.50.1"), 24)));
    n.set_dhcp(true);
    assert_eq!(n.mode(), NetworkMode::Nat { dev: None });
    assert_eq!(n.bridge(), Some("virbr3"));
    assert_eq!(
        n.dhcp_range(),
        Some((ip("192.168.50.2"), ip("192.168.50.254")))
    );
    // Routed through one host NIC, then isolated.
    n.set_mode(&NetworkMode::Routed {
        dev: Some("eno1".into()),
    });
    assert_eq!(
        n.mode(),
        NetworkMode::Routed {
            dev: Some("eno1".into())
        }
    );
    n.set_mode(&NetworkMode::Isolated);
    assert_eq!(n.mode(), NetworkMode::Isolated);
    assert!(!n.to_xml().contains("<forward"));
    assert_eq!(n.ipv4(), Some(Ipv4Subnet::new(ip("192.168.50.1"), 24)));
}

#[test]
fn new_nat_network_is_what_libvirt_would_make() {
    let n = Network::new_nat("lab", "virbr2", Ipv4Subnet::new(ip("192.168.200.1"), 24));
    assert_eq!(n.name(), "lab");
    assert_eq!(n.mode(), NetworkMode::Nat { dev: None });
    assert_eq!(
        n.dhcp_range(),
        Some((ip("192.168.200.2"), ip("192.168.200.254")))
    );
}

#[test]
fn subnets_parse_and_overlap() {
    let a: Ipv4Subnet = "192.168.122.0/24".parse().unwrap();
    assert_eq!(a.address(), ip("192.168.122.1"), "the host takes .1");
    assert!(a.overlaps(&"192.168.0.0/16".parse().unwrap()));
    assert!(!a.overlaps(&"192.168.123.0/24".parse().unwrap()));
    assert!("192.168.1.0/33".parse::<Ipv4Subnet>().is_err());
    assert!("192.168.1.0".parse::<Ipv4Subnet>().is_err());
    assert!(
        "10.0.0.0/31".parse::<Ipv4Subnet>().is_err(),
        "no room for DHCP"
    );
    assert!(a.contains(ip("192.168.122.77")));
}
