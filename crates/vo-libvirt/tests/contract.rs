//! The same contract runs against the in-memory fake and against libvirt's
//! built-in test driver, so the fake can't drift from the real thing.

use vo_libvirt::{FakeHypervisor, Graphics, Hypervisor, HypervisorError};
use vo_model::PowerState;

const MINIMAL: &str = "<domain type='test'><name>NAME</name><memory>1048576</memory><vcpu>1</vcpu><os><type arch='x86_64'>hvm</type></os></domain>";

fn minimal(name: &str) -> String {
    MINIMAL.replace("NAME", name)
}

fn contract(h: &mut dyn Hypervisor, prefix: &str) {
    let name = format!("{prefix}-contract");
    h.define_xml(&minimal(&name)).unwrap();

    let listed = h.list_domains().unwrap();
    let info = listed
        .iter()
        .find(|d| d.name == name)
        .expect("defined domain is listed");
    assert_eq!(info.state, PowerState::ShutOff);

    let xml = h.domain_xml(&name).unwrap();
    let parsed = vo_model::Domain::parse(&xml).unwrap();
    assert_eq!(parsed.name(), name);
    assert_eq!(parsed.memory_kib(), 1024 * 1024);

    assert!(h.screenshot(&name).is_err(), "no screen while powered off");
    assert!(
        h.open_graphics(&name).is_err(),
        "no console while powered off"
    );
    h.start(&name).unwrap();
    assert_eq!(h.state(&name).unwrap(), PowerState::Running);
    let shot = h.screenshot(&name).unwrap();
    assert!(shot.mime.starts_with("image/"), "{}", shot.mime);
    assert!(!shot.data.is_empty());
    h.pause(&name).unwrap();
    assert_eq!(h.state(&name).unwrap(), PowerState::Paused);
    h.resume(&name).unwrap();
    assert_eq!(h.state(&name).unwrap(), PowerState::Running);
    h.destroy(&name).unwrap();
    assert_eq!(h.state(&name).unwrap(), PowerState::ShutOff);
    assert!(h.pause(&name).is_err());

    assert!(matches!(
        h.domain_xml("does-not-exist"),
        Err(HypervisorError::NoSuchDomain(_))
    ));
    assert_eq!(h.snapshot_names(&name).unwrap(), Vec::<String>::new());
    h.create_snapshot(&name, "before-uefi-switch", "taken by virt-oxide")
        .unwrap();
    h.create_snapshot(&name, "second", "").unwrap();
    assert_eq!(
        h.snapshot_names(&name).unwrap(),
        ["before-uefi-switch", "second"]
    );
    assert!(h.create_snapshot(&name, "second", "").is_err());

    h.undefine(&name).unwrap();
    assert!(h.list_domains().unwrap().iter().all(|d| d.name != name));
}

/// Snapshots form a tree: each new one hangs off the current one, revert
/// moves "you are here", and deleting keeps or drops the children.
fn snapshot_tree(h: &mut dyn Hypervisor, prefix: &str) {
    let name = format!("{prefix}-snaps");
    h.define_xml(&minimal(&name)).unwrap();
    assert!(h.snapshots(&name).unwrap().is_empty());
    assert!(h.current_snapshot(&name).unwrap().is_none());

    h.start(&name).unwrap();
    h.create_snapshot(&name, "a", "first one").unwrap();
    h.destroy(&name).unwrap();
    h.create_snapshot(&name, "b", "").unwrap();
    let find = |h: &dyn Hypervisor, s: &str| {
        h.snapshots(&name)
            .unwrap()
            .into_iter()
            .find(|i| i.name == s)
            .unwrap_or_else(|| panic!("no snapshot {s}"))
    };
    let a = find(h, "a");
    assert_eq!(a.description, "first one");
    assert_eq!(a.parent, None);
    assert_eq!(a.state, PowerState::Running);
    let b = find(h, "b");
    assert_eq!(b.parent.as_deref(), Some("a"));
    assert_eq!(b.state, PowerState::ShutOff);
    assert_eq!(h.current_snapshot(&name).unwrap().as_deref(), Some("b"));

    // Going back to a running snapshot leaves the VM running.
    h.revert_snapshot(&name, "a").unwrap();
    assert_eq!(h.state(&name).unwrap(), PowerState::Running);
    assert_eq!(h.current_snapshot(&name).unwrap().as_deref(), Some("a"));
    h.create_snapshot(&name, "c", "").unwrap();
    assert_eq!(find(h, "c").parent.as_deref(), Some("a"));
    assert!(h.revert_snapshot(&name, "nope").is_err());

    // Deleting a snapshot hands its children to its parent.
    h.delete_snapshot(&name, "a", false).unwrap();
    assert_eq!(find(h, "b").parent, None);
    assert_eq!(find(h, "c").parent, None);
    h.create_snapshot(&name, "d", "").unwrap();
    assert_eq!(find(h, "d").parent.as_deref(), Some("c"));
    // ...or takes them with it.
    h.delete_snapshot(&name, "c", true).unwrap();
    assert_eq!(h.snapshot_names(&name).unwrap(), ["b"]);

    h.destroy(&name).ok();
    h.undefine(&name).unwrap();
}

/// Virtual networks: define, start, autostart, live DHCP reservations, stop
/// and remove.
fn network_lifecycle(h: &mut dyn Hypervisor) {
    let xml = "<network><name>vo-lab</name><forward mode='nat'/><bridge name='virbr9'/>\
<ip address='192.168.209.1' netmask='255.255.255.0'><dhcp>\
<range start='192.168.209.2' end='192.168.209.254'/></dhcp></ip></network>";
    h.define_network(xml).unwrap();
    let listed = |h: &dyn Hypervisor| {
        h.networks()
            .unwrap()
            .into_iter()
            .find(|n| n.name == "vo-lab")
    };
    assert_eq!(listed(h).map(|n| n.active), Some(false));
    let def = h.network("vo-lab").unwrap();
    assert!(!def.active && !def.autostart);
    let parsed = vo_model::network::Network::parse(&def.xml).unwrap();
    assert_eq!(parsed.bridge(), Some("virbr9"));

    h.start_network("vo-lab").unwrap();
    h.set_network_autostart("vo-lab", true).unwrap();
    let def = h.network("vo-lab").unwrap();
    assert!(def.active && def.autostart);

    let host = "<host mac='52:54:00:00:00:01' name='lab-a' ip='192.168.209.10'/>";
    h.update_network_dhcp_host("vo-lab", host, true).unwrap();
    let hosts = |h: &dyn Hypervisor| {
        vo_model::network::Network::parse(&h.network("vo-lab").unwrap().xml)
            .unwrap()
            .dhcp_hosts()
    };
    assert_eq!(hosts(h).len(), 1);
    h.update_network_dhcp_host("vo-lab", host, false).unwrap();
    assert!(hosts(h).is_empty());

    h.stop_network("vo-lab").unwrap();
    assert!(!h.network("vo-lab").unwrap().active);
    h.undefine_network("vo-lab").unwrap();
    assert!(listed(h).is_none());
    assert!(h.network("vo-lab").is_err());
}

#[test]
fn fake_hypervisor_meets_the_contract() {
    network_lifecycle(&mut FakeHypervisor::new("fake:///"));
    contract(&mut FakeHypervisor::new("fake:///"), "fake");
    snapshot_tree(&mut FakeHypervisor::new("fake:///"), "fake");
    resources(
        &mut FakeHypervisor::new("fake:///")
            .with_network("default", true)
            .with_pool("default-pool", "/default-pool", 100 << 30),
    );
}

/// What the host offers new hardware: networks, pools, new volumes. The
/// test driver ships a "default" network and a "default-pool" pool.
fn resources(h: &mut dyn Hypervisor) {
    let nets = h.networks().unwrap();
    assert!(
        nets.iter().any(|n| n.name == "default" && n.active),
        "{nets:?}"
    );
    let pools = h.storage_pools().unwrap();
    let pool = pools
        .iter()
        .find(|p| p.name == "default-pool")
        .unwrap_or_else(|| panic!("{pools:?}"));
    assert!(pool.active);
    assert_eq!(pool.path.as_deref(), Some("/default-pool"));
    assert!(pool.available > 0);

    let path = h
        .create_volume("default-pool", "contract-new.qcow2", 1 << 30, "qcow2")
        .unwrap();
    assert_eq!(path, "/default-pool/contract-new.qcow2");
    assert!(
        h.create_volume("default-pool", "contract-new.qcow2", 1 << 30, "qcow2")
            .is_err(),
        "names are unique within a pool"
    );
    assert!(
        h.create_volume("no-such-pool", "x.qcow2", 1 << 30, "qcow2")
            .is_err()
    );

    // Importing copies an image (here, the one just made) into a pool.
    let copy = h
        .import_volume("default-pool", "contract-copy.qcow2", &path, "qcow2")
        .unwrap();
    assert_eq!(copy, "/default-pool/contract-copy.qcow2");
    assert!(
        h.import_volume("no-such-pool", "y.qcow2", &path, "qcow2")
            .is_err()
    );
    volumes(h);
}

/// The Virtual Storage Manager's calls: list, copy (convert), delete.
fn volumes(h: &mut dyn Hypervisor) {
    let pool = h
        .storage_pools()
        .unwrap()
        .into_iter()
        .find(|p| p.name == "default-pool")
        .unwrap();
    assert!(
        pool.capacity >= pool.available && pool.capacity > 0,
        "{pool:?}"
    );
    assert_eq!(pool.kind, "dir");

    let vols = h.volumes("default-pool").unwrap();
    let new = vols
        .iter()
        .find(|v| v.name == "contract-new.qcow2")
        .unwrap_or_else(|| panic!("{vols:?}"));
    assert_eq!(new.path, "/default-pool/contract-new.qcow2");
    assert_eq!(new.format, "qcow2");
    assert_eq!(new.capacity, 1 << 30);

    let raw = h
        .copy_volume(
            "default-pool",
            "contract-new.qcow2",
            "contract-new.raw",
            "raw",
        )
        .unwrap();
    assert_eq!(raw, "/default-pool/contract-new.raw");
    let vols = h.volumes("default-pool").unwrap();
    let r = vols.iter().find(|v| v.name == "contract-new.raw").unwrap();
    assert_eq!((r.format.as_str(), r.capacity), ("raw", 1 << 30));
    assert!(
        h.copy_volume("default-pool", "nope.qcow2", "x.raw", "raw")
            .is_err()
    );

    h.delete_volume("default-pool", "contract-new.raw").unwrap();
    assert!(
        !h.volumes("default-pool")
            .unwrap()
            .iter()
            .any(|v| v.name == "contract-new.raw")
    );
    assert!(h.delete_volume("default-pool", "contract-new.raw").is_err());
    assert!(h.volumes("no-such-pool").is_err());
}

#[test]
fn fake_volumes_grow_but_never_shrink() {
    let mut h = FakeHypervisor::new("fake:///").with_pool("p", "/p", 100 << 30);
    h.create_volume("p", "d.qcow2", 1 << 30, "qcow2").unwrap();
    h.resize_volume("p", "d.qcow2", 4 << 30).unwrap();
    assert_eq!(h.volumes("p").unwrap()[0].capacity, 4 << 30);
    assert!(h.resize_volume("p", "d.qcow2", 2 << 30).is_err());
}

#[cfg(feature = "libvirt")]
#[test]
fn libvirt_test_driver_meets_the_contract() {
    let mut h = vo_libvirt::LibvirtHypervisor::open("test:///default").unwrap();
    assert_eq!(h.uri(), "test:///default");
    // The test driver ships with one running domain called "test".
    let builtin = h.list_domains().unwrap();
    assert!(
        builtin
            .iter()
            .any(|d| d.name == "test" && d.state == PowerState::Running)
    );
    contract(&mut h, "real");
    snapshot_tree(&mut h, "real");
    network_lifecycle(&mut h);
    resources(&mut h);
}

#[test]
fn fake_hypervisor_serves_a_working_console() {
    use vo_vnc::fake::Input;
    let mut h = FakeHypervisor::new("fake:///").with_domain(&minimal("con"), PowerState::Running);
    let Ok(Graphics::Vnc(stream)) = h.open_graphics("con") else {
        panic!("a VNC display");
    };
    let c = vo_vnc::Client::connect(stream).unwrap();
    assert_eq!(c.name(), "con");
    assert!(c.width() >= 640);
    c.key(true, 0x61).unwrap();
    for _ in 0..200 {
        if h.console_input("con").contains(&Input::Key {
            down: true,
            keysym: 0x61,
        }) {
            h.destroy("con").unwrap();
            assert!(h.open_graphics("con").is_err());
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!(
        "the key never reached the fake console: {:?}",
        h.console_input("con")
    );
}

/// Disks and adapters added by the model are XML libvirt accepts and keeps.
#[cfg(feature = "libvirt")]
#[test]
fn libvirt_accepts_edited_devices() {
    use vo_model::{DiskBus, Domain, Interface, NetSource, NewDisk};
    let mut h = vo_libvirt::LibvirtHypervisor::open("test:///default").unwrap();
    let mut d = Domain::parse(&minimal("devices")).unwrap();
    d.add_disk(&NewDisk::file(
        "/var/lib/libvirt/images/devices.qcow2",
        DiskBus::Virtio,
    ));
    d.add_disk(&NewDisk::cdrom(None, DiskBus::Sata));
    d.add_interface(&Interface::nat());
    d.add_interface(&Interface {
        source: NetSource::Bridge("br0".into()),
        model: Some("e1000e".into()),
        mac: None,
        link_up: false,
    });
    h.define_xml(&d.to_xml()).unwrap();
    let back = Domain::parse(&h.domain_xml("devices").unwrap()).unwrap();
    let targets: Vec<_> = back.disks().into_iter().map(|d| d.target).collect();
    assert!(targets.contains(&"vda".to_owned()) && targets.contains(&"sda".to_owned()));
    let nics = back.interfaces();
    assert_eq!(nics.len(), 2);
    assert_eq!(nics[1].source, NetSource::Bridge("br0".into()));
    assert!(!nics[1].link_up);
    assert!(
        nics.iter().all(|n| n.mac.is_some()),
        "libvirt assigned MACs"
    );
}

/// libvirt tells us about changes as they happen.
#[cfg(feature = "libvirt")]
#[test]
fn libvirt_events_reach_the_watcher() {
    let mut h = vo_libvirt::LibvirtHypervisor::open("test:///default").unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    assert!(h.watch(Box::new(move || {
        let _ = tx.lock().unwrap().send(());
    })));
    h.define_xml(&minimal("evented")).unwrap();
    h.start("evented").unwrap();
    rx.recv_timeout(std::time::Duration::from_secs(5))
        .expect("a lifecycle event arrives");
}

#[test]
fn fake_watchers_hear_changes_made_elsewhere() {
    let mut h = FakeHypervisor::new("fake:///").with_domain(&minimal("w"), PowerState::ShutOff);
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    assert!(h.watch(Box::new(move || {
        let _ = tx.lock().unwrap().send(());
    })));
    h.change_state_elsewhere("w", PowerState::Running).unwrap();
    rx.try_recv().expect("notified");
    assert_eq!(h.state("w").unwrap(), PowerState::Running);
}

#[test]
fn a_vm_picks_vnc_then_spice_and_refuses_the_rest() {
    let vm = |name: &str, graphics: &str| {
        format!(
            "<domain type='kvm'><name>{name}</name><memory unit='MiB'>512</memory>\
             <devices>{graphics}</devices></domain>"
        )
    };
    let h = FakeHypervisor::new("test:///default")
        .with_domain(
            &vm("fedora", "<graphics type='spice'/>"),
            PowerState::Running,
        )
        .with_domain(
            &vm("both", "<graphics type='spice'/><graphics type='vnc'/>"),
            PowerState::Running,
        )
        .with_domain(
            &vm("gl", "<graphics type='egl-headless'/>"),
            PowerState::Running,
        );
    assert!(matches!(h.open_graphics("fedora"), Ok(Graphics::Spice(_))));
    assert!(matches!(h.open_graphics("both"), Ok(Graphics::Vnc(_))));
    match h.open_graphics("gl") {
        Err(HypervisorError::NoVncDisplay { name, kind }) => {
            assert_eq!((name.as_str(), kind.as_str()), ("gl", "egl-headless"));
        }
        other => panic!("expected NoVncDisplay, got {:?}", other.map(|_| ())),
    }
    let err = HypervisorError::NoVncDisplay {
        name: "gl".into(),
        kind: "egl-headless".into(),
    };
    assert_eq!(
        err.to_string(),
        "gl has no display the console can show (it has egl-headless)"
    );
}

#[test]
fn a_vm_with_a_sound_card_has_sound_to_play() {
    use vo_libvirt::has_sound_card;
    assert!(has_sound_card("<devices><sound model='ich9'/></devices>"));
    assert!(has_sound_card(
        "<devices><sound model=\"ich9\">\n<codec type=\"micro\"/></sound></devices>"
    ));
    assert!(!has_sound_card("<devices><sound model='none'/></devices>"));
    assert!(!has_sound_card(
        "<devices><graphics type='spice'/></devices>"
    ));
}
