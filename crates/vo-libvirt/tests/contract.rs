//! The same contract runs against the in-memory fake and against libvirt's
//! built-in test driver, so the fake can't drift from the real thing.

use vo_libvirt::{FakeHypervisor, Hypervisor, HypervisorError};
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

#[test]
fn fake_hypervisor_meets_the_contract() {
    contract(&mut FakeHypervisor::new("fake:///"), "fake");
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
    resources(&mut h);
}

#[test]
fn fake_hypervisor_serves_a_working_console() {
    use vo_vnc::fake::Input;
    let mut h = FakeHypervisor::new("fake:///").with_domain(&minimal("con"), PowerState::Running);
    let stream = h.open_graphics("con").unwrap();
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
