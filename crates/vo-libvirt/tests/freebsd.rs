//! FreeBSD hosts: libvirt's bhyve driver has no node-device or interface
//! API, so the host's network cards and bridges come from `ifconfig`.

use vo_libvirt::HostNic;
use vo_libvirt::freebsd::parse_ifconfig;
use vo_libvirt::tunnel::{SshTarget, exec_args};

/// vm-bhyve: one virtio NIC, libvirt's virbr0-4, a bridge5 made by hand,
/// a VM's tap and loopback.
#[test]
fn ifconfig_gives_nics_and_bridges() {
    let nics = parse_ifconfig(include_str!("fixtures/freebsd/ifconfig.txt"));
    let nic = |name: &str, mac: &str, physical| HostNic {
        name: name.into(),
        mac: Some(mac.into()),
        physical,
    };
    assert_eq!(
        nics,
        [
            nic("bridge5", "58:9c:fc:10:c5:ce", false),
            nic("virbr0", "52:54:00:01:87:1e", false),
            nic("virbr1", "52:54:00:f4:0d:d9", false),
            nic("virbr2", "52:54:00:80:ce:21", false),
            nic("virbr3", "52:54:00:10:3d:03", false),
            nic("virbr4", "52:54:00:b0:e4:94", false),
            nic("vtnet0", "52:54:00:44:e5:f5", true),
        ],
        "no loopback, no VM taps"
    );
}

#[test]
fn ifconfig_skips_tunnels_and_jails_plumbing() {
    let text = "\
em0: flags=1008843<UP,BROADCAST,RUNNING,SIMPLEX,MULTICAST,LOWER_UP> metric 0 mtu 1500
\tether 00:1b:21:aa:bb:cc
\tmedia: Ethernet autoselect (1000baseT <full-duplex>)
\tstatus: active
epair0a: flags=8863<UP,BROADCAST,RUNNING,SIMPLEX,MULTICAST> metric 0 mtu 1500
\tether 02:a0:98:00:00:0a
\tgroups: epair
\tmedia: Ethernet 10Gbase-T (10Gbase-T <full-duplex>)
wg0: flags=10080c1<UP,RUNNING,NOARP,MULTICAST,LOWER_UP> metric 0 mtu 1420
\tgroups: wg
pflog0: flags=0 metric 0 mtu 33152
\tgroups: pflog
";
    let names: Vec<_> = parse_ifconfig(text).into_iter().map(|n| n.name).collect();
    assert_eq!(names, ["em0"]);
}

#[test]
fn commands_run_over_libvirts_ssh() {
    let t = SshTarget::from_uri("bhyve+ssh://will@freebsd.lan:2222/system?keyfile=/k/id").unwrap();
    assert_eq!(
        exec_args(&t, "ifconfig"),
        [
            "-o",
            "BatchMode=yes",
            "-p",
            "2222",
            "-i",
            "/k/id",
            "will@freebsd.lan",
            "ifconfig"
        ]
    );
}

/// libvirt's NAT on FreeBSD is pf rules in `libvirt/<network>` anchors,
/// which do nothing unless pf is on and pf.conf includes them.
#[test]
fn pf_must_be_on_with_libvirts_anchors() {
    use vo_libvirt::freebsd::{PfIssue, pf_issue};
    let good = "nat-anchor \"libvirt/*\"\nanchor \"libvirt/*\"\npass all\n";
    let out = |status: &str, rc: &str, conf: &str| format!("{status}\n@@\n{rc}\n@@\n{conf}");
    // Root can ask pf itself.
    assert_eq!(
        pf_issue(&out(
            "Status: Enabled for 0 days 00:01:02  Debug: Urgent",
            "YES",
            good
        )),
        None
    );
    assert_eq!(
        pf_issue(&out(
            "Status: Disabled for 1 days 04:48:15  Debug: Urgent",
            "YES",
            good
        )),
        Some(PfIssue::Off)
    );
    // Others go by rc.conf.
    assert_eq!(pf_issue(&out("", "YES", good)), None);
    assert_eq!(pf_issue(&out("", "NO", good)), Some(PfIssue::Off));
    assert_eq!(pf_issue(&out("", "", "")), Some(PfIssue::Off));
    // On, but nothing points at libvirt's anchors.
    assert_eq!(
        pf_issue(&out("", "YES", "pass all\n")),
        Some(PfIssue::NoAnchors)
    );
    assert_eq!(
        pf_issue(&out("", "YES", "# nat-anchor \"libvirt/*\"\npass all\n")),
        Some(PfIssue::NoAnchors),
        "commented out"
    );
    // libvirt's docs write libvirt\*, which pf takes as one literal name.
    assert_eq!(
        pf_issue(&out(
            "",
            "YES",
            "nat-anchor \"libvirt\\*\"\nanchor \"libvirt\\*\"\n"
        )),
        Some(PfIssue::NoAnchors)
    );
    // Couldn't run the check at all: say nothing.
    assert_eq!(pf_issue(""), None);
    assert!(PfIssue::Off.to_string().contains("pf_enable=YES"));
    assert!(
        PfIssue::NoAnchors
            .to_string()
            .contains("nat-anchor \"libvirt/*\"")
    );
}
