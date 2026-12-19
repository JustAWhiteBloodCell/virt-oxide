//! What the Virtual Network Editor checks and does when you press OK.

use vo_core::networks::{NetworkPlan, Wanted, plan, suggest_new, summary, validate};
use vo_libvirt::NetworkDef;
use vo_model::network::{DhcpHost, Ipv4Subnet, Network, NetworkMode};

const DEFAULT: &str = include_str!("../../vo-model/tests/fixtures/networks/default.xml");
const ISOLATED: &str = include_str!("../../vo-model/tests/fixtures/networks/isolated.xml");
const BRIDGE: &str = include_str!("../../vo-model/tests/fixtures/networks/host-bridge.xml");

fn net(xml: &str) -> Network {
    Network::parse(xml).unwrap()
}

/// Keep the network as it is: running if it runs, autostarting if it does.
fn keep(d: &NetworkDef) -> Wanted {
    Wanted {
        running: d.active,
        autostart: d.autostart,
    }
}

fn def(xml: &str, active: bool) -> NetworkDef {
    NetworkDef {
        xml: xml.into(),
        active,
        autostart: active,
    }
}

#[test]
fn summary_reads_like_vmwares_table() {
    let s = summary(&net(DEFAULT));
    assert_eq!(
        (
            s.kind.as_str(),
            s.external.as_str(),
            s.host.as_str(),
            s.dhcp,
            s.subnet.as_str()
        ),
        ("NAT", "NAT", "virbr0", true, "192.168.122.0/24")
    );
    let s = summary(&net(ISOLATED));
    assert_eq!(
        (s.kind.as_str(), s.external.as_str(), s.dhcp),
        ("Host-only", "—", false)
    );
    let s = summary(&net(BRIDGE));
    assert_eq!(
        (
            s.kind.as_str(),
            s.external.as_str(),
            s.host.as_str(),
            s.subnet.as_str()
        ),
        ("Bridged", "br0", "—", "—")
    );
}

#[test]
fn overlapping_subnets_and_bridges_are_refused() {
    let others = [net(DEFAULT), net(ISOLATED)];
    let mut n = suggest_new(&others);
    assert!(validate(&n, &others, true).is_ok(), "{n:?}");

    n.set_ipv4(Some("192.168.0.0/16".parse().unwrap()));
    assert_eq!(
        validate(&n, &others, true),
        Err("192.168.0.0/16 overlaps default (192.168.122.0/24).".into())
    );
    n.set_ipv4(Some("192.168.150.0/24".parse().unwrap()));
    n.set_bridge("virbr1");
    assert_eq!(
        validate(&n, &others, true),
        Err("isolated already uses the bridge virbr1.".into())
    );
    n.set_bridge("virbr7");
    n.set_name("default");
    assert_eq!(
        validate(&n, &others, true),
        Err("There is already a network named default.".into())
    );
    n.set_name("");
    assert_eq!(
        validate(&n, &others, true),
        Err("Give the network a name.".into())
    );
    n.set_name("lab");
    n.add_dhcp_host(&DhcpHost {
        mac: Some("52:54:00:00:00:09".into()),
        name: None,
        ip: "10.1.1.5".parse().unwrap(),
    });
    assert_eq!(
        validate(&n, &others, true),
        Err("The reservation 10.1.1.5 is outside 192.168.150.0/24.".into())
    );
}

#[test]
fn a_network_is_checked_against_the_others_not_itself() {
    let all = [net(DEFAULT), net(ISOLATED)];
    assert!(validate(&net(DEFAULT), &all, false).is_ok());
}

#[test]
fn a_bridged_network_needs_a_host_bridge() {
    let mut n = net(BRIDGE);
    n.set_mode(&NetworkMode::Bridge(String::new()));
    assert_eq!(
        validate(&n, &[], false),
        Err("Pick the host bridge to connect to.".into())
    );
}

#[test]
fn suggestions_avoid_whats_taken() {
    let n = suggest_new(&[net(DEFAULT), net(ISOLATED)]);
    assert_eq!(n.name(), "network1");
    assert_eq!(n.bridge(), Some("virbr2"));
    assert_eq!(
        n.ipv4(),
        Some("192.168.100.0/24".parse::<Ipv4Subnet>().unwrap())
    );
    assert_eq!(n.mode(), NetworkMode::Nat { dev: None });
}

#[test]
fn a_new_network_is_defined_started_and_autostarted() {
    let n = suggest_new(&[]);
    assert_eq!(
        plan(
            None,
            &n,
            Wanted {
                running: true,
                autostart: true
            }
        ),
        NetworkPlan {
            name: "network1".into(),
            define: Some(n.to_xml()),
            restart: false,
            start: true,
            stop: false,
            autostart: Some(true),
            add_hosts: vec![],
            remove_hosts: vec![],
        }
    );
}

#[test]
fn reservations_alone_change_live_without_a_restart() {
    let before = def(DEFAULT, true);
    let mut n = net(DEFAULT);
    let new = DhcpHost {
        mac: Some("52:54:00:aa:bb:cc".into()),
        name: Some("arch-gpu".into()),
        ip: "192.168.122.11".parse().unwrap(),
    };
    n.add_dhcp_host(&new);
    n.remove_dhcp_host("192.168.122.10".parse().unwrap());
    let p = plan(Some(&before), &n, keep(&before));
    assert_eq!(p.define, None);
    assert!(!p.restart);
    assert_eq!(
        p.add_hosts,
        ["<host mac=\"52:54:00:aa:bb:cc\" name=\"arch-gpu\" ip=\"192.168.122.11\" />"]
    );
    assert_eq!(
        p.remove_hosts,
        ["<host mac=\"52:54:00:6c:3c:01\" name=\"win11-dev\" ip=\"192.168.122.10\" />"]
    );
    assert!(!p.changes_anything_running());
}

#[test]
fn other_changes_to_a_running_network_restart_it() {
    let before = def(DEFAULT, true);
    let mut n = net(DEFAULT);
    n.set_ipv4(Some("10.0.8.0/24".parse().unwrap()));
    let p = plan(Some(&before), &n, keep(&before));
    assert_eq!(p.define, Some(n.to_xml()));
    assert!(p.restart);
    assert!(p.changes_anything_running());
    assert_eq!(p.autostart, None, "unchanged");

    // A stopped network is only redefined.
    let stopped = def(DEFAULT, false);
    let p = plan(Some(&stopped), &n, keep(&stopped));
    assert!(!p.restart && !p.start);
}

#[test]
fn nothing_changed_means_nothing_to_do() {
    let d = def(DEFAULT, true);
    let p = plan(Some(&d), &net(DEFAULT), keep(&d));
    assert!(p.is_empty(), "{p:?}");
}

#[test]
fn a_stopped_network_can_be_started_and_a_running_one_stopped() {
    let stopped = def(DEFAULT, false);
    let p = plan(
        Some(&stopped),
        &net(DEFAULT),
        Wanted {
            running: true,
            autostart: false,
        },
    );
    assert!(
        p.start && !p.stop && !p.restart && p.define.is_none(),
        "{p:?}"
    );
    assert!(!p.changes_anything_running());

    let running = def(DEFAULT, true);
    let mut n = net(DEFAULT);
    n.set_ipv4(Some("10.0.8.0/24".parse().unwrap()));
    let p = plan(
        Some(&running),
        &n,
        Wanted {
            running: false,
            autostart: true,
        },
    );
    assert!(
        p.stop && !p.restart && !p.start,
        "stopping needs no restart: {p:?}"
    );
    assert_eq!(p.define, Some(n.to_xml()));
    assert!(p.changes_anything_running());
}
