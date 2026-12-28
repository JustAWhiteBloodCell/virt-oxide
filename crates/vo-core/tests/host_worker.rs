//! The per-host worker thread owns the hypervisor connection. The UI only
//! sends it commands and reads the events it emits.

use std::sync::mpsc;
use std::time::Duration;

use vo_core::host::{HostCommand, HostEvent, HostWorker};
use vo_core::library::VmNode;
use vo_libvirt::{FakeHypervisor, Hypervisor, HypervisorError};
use vo_model::PowerState;

const ARCH_BIOS: &str = include_str!("../../vo-model/tests/fixtures/arch-gpu-bios.xml");
const WIN11_UEFI: &str = include_str!("../../vo-model/tests/fixtures/win11-uefi.xml");
const WAIT: Duration = Duration::from_secs(5);

fn fake() -> FakeHypervisor {
    FakeHypervisor::new("qemu:///system")
        .with_domain(WIN11_UEFI, PowerState::Running)
        .with_domain(ARCH_BIOS, PowerState::ShutOff)
}

fn spawn(h: FakeHypervisor) -> (HostWorker, mpsc::Receiver<HostEvent>) {
    let (tx, rx) = mpsc::channel();
    let worker = HostWorker::spawn(
        move || Ok(Box::new(h.clone()) as Box<dyn Hypervisor>),
        None,
        move |ev| {
            let _ = tx.send(ev);
        },
    );
    (worker, rx)
}

fn next(rx: &mpsc::Receiver<HostEvent>) -> HostEvent {
    rx.recv_timeout(WAIT).expect("worker emits an event")
}

fn vm(name: &str, state: PowerState, gpu: bool) -> VmNode {
    VmNode {
        name: name.into(),
        state,
        gpu,
        autostart: false,
    }
}

#[test]
fn connects_then_lists_domains() {
    let (_w, rx) = spawn(fake());
    assert_eq!(next(&rx), HostEvent::Connected);
    assert_eq!(
        next(&rx),
        HostEvent::Domains(vec![
            vm("arch-gpu", PowerState::ShutOff, true),
            vm("win11-dev", PowerState::Running, false),
        ])
    );
}

#[test]
fn fetches_real_xml_for_a_domain() {
    let (w, rx) = spawn(fake());
    next(&rx);
    next(&rx);
    w.send(HostCommand::FetchXml("arch-gpu".into()));
    assert_eq!(
        next(&rx),
        HostEvent::Xml {
            name: "arch-gpu".into(),
            xml: ARCH_BIOS.into()
        }
    );
}

#[test]
fn power_actions_emit_the_new_state() {
    let (w, rx) = spawn(fake());
    next(&rx);
    next(&rx);
    w.send(HostCommand::Start("arch-gpu".into()));
    assert_eq!(
        next(&rx),
        HostEvent::Domains(vec![
            vm("arch-gpu", PowerState::Running, true),
            vm("win11-dev", PowerState::Running, false),
        ])
    );
    w.send(HostCommand::Pause("arch-gpu".into()));
    let HostEvent::Domains(d) = next(&rx) else {
        panic!("expected domains")
    };
    assert_eq!(d[0].state, PowerState::Paused);
    w.send(HostCommand::Resume("arch-gpu".into()));
    let HostEvent::Domains(d) = next(&rx) else {
        panic!("expected domains")
    };
    assert_eq!(d[0].state, PowerState::Running);
    w.send(HostCommand::PowerOff("arch-gpu".into()));
    let HostEvent::Domains(d) = next(&rx) else {
        panic!("expected domains")
    };
    assert_eq!(d[0].state, PowerState::ShutOff);
}

#[test]
fn failed_actions_are_reported_not_swallowed() {
    let (w, rx) = spawn(fake());
    next(&rx);
    next(&rx);
    w.send(HostCommand::Start("win11-dev".into()));
    assert_eq!(
        next(&rx),
        HostEvent::Failed {
            name: "win11-dev".into(),
            action: "power on",
            error: HypervisorError::AlreadyRunning("win11-dev".into()).to_string(),
        }
    );
}

/// New VM powers on right after making the disk. On an AppArmor host
/// libvirt can start the VM before udev has linked a new block volume, and
/// QEMU can't open it (Ubuntu 26.04 with ZFS): the worker tries again.
#[test]
fn power_on_waits_for_a_volume_it_just_made() {
    use vo_core::host::NewVolume;
    let host = fake()
        .with_pool("votank", "/dev/zvol/votank", 200 << 30)
        .with_unlinked_volumes(2);
    let (w, rx) = spawn(host);
    next(&rx);
    next(&rx);
    w.send(HostCommand::Define {
        xml: ARCH_BIOS.into(),
        snapshot_first: None,
        volumes: vec![NewVolume {
            pool: "votank".into(),
            name: "arch-gpu".into(),
            capacity: 20 << 30,
            format: "raw".into(),
            source: None,
            pool_dir: None,
        }],
    });
    assert!(matches!(next(&rx), HostEvent::Xml { .. }));
    w.send(HostCommand::Start("arch-gpu".into()));
    let HostEvent::Domains(d) = next(&rx) else {
        panic!("expected domains")
    };
    assert_eq!(d[0].state, PowerState::Running);
}

/// The same failure on a disk the worker didn't just make is reported at
/// once: there is nothing to wait for.
#[test]
fn power_on_doesnt_retry_an_old_volume() {
    let host = fake()
        .with_pool("votank", "/dev/zvol/votank", 200 << 30)
        .with_volume("votank", "arch-gpu", "raw", 20 << 30, 20 << 30)
        .with_unlinked_volumes(1);
    let (w, rx) = spawn(host);
    next(&rx);
    next(&rx);
    let asked = std::time::Instant::now();
    w.send(HostCommand::Start("arch-gpu".into()));
    let HostEvent::Failed { error, .. } = next(&rx) else {
        panic!("expected failure")
    };
    assert!(error.contains("Permission denied"), "{error}");
    assert!(asked.elapsed() < Duration::from_millis(400));
}

#[test]
fn unchanged_refresh_emits_nothing_but_a_change_is_noticed() {
    let (w, rx) = spawn(fake());
    next(&rx);
    next(&rx);
    w.send(HostCommand::Refresh);
    w.send(HostCommand::FetchXml("win11-dev".into()));
    // The refresh found nothing new, so the next event is the XML.
    assert!(matches!(next(&rx), HostEvent::Xml { .. }));
}

#[test]
fn polling_picks_up_changes_made_outside_virt_oxide() {
    use std::sync::{Arc, Mutex};
    // A hypervisor shared with the test, standing in for `virsh start` in a terminal.
    struct Shared(Arc<Mutex<FakeHypervisor>>);
    impl Hypervisor for Shared {
        fn uri(&self) -> &str {
            "qemu:///system"
        }
        fn list_domains(&self) -> vo_libvirt::Result<Vec<vo_libvirt::DomainInfo>> {
            self.0.lock().unwrap().list_domains()
        }
        fn domain_xml(&self, n: &str) -> vo_libvirt::Result<String> {
            self.0.lock().unwrap().domain_xml(n)
        }
        fn state(&self, n: &str) -> vo_libvirt::Result<PowerState> {
            self.0.lock().unwrap().state(n)
        }
        fn define_xml(&mut self, x: &str) -> vo_libvirt::Result<()> {
            self.0.lock().unwrap().define_xml(x)
        }
        fn undefine(&mut self, n: &str) -> vo_libvirt::Result<()> {
            self.0.lock().unwrap().undefine(n)
        }
        fn start(&mut self, n: &str) -> vo_libvirt::Result<()> {
            self.0.lock().unwrap().start(n)
        }
        fn shutdown(&mut self, n: &str) -> vo_libvirt::Result<()> {
            self.0.lock().unwrap().shutdown(n)
        }
        fn destroy(&mut self, n: &str) -> vo_libvirt::Result<()> {
            self.0.lock().unwrap().destroy(n)
        }
        fn pause(&mut self, n: &str) -> vo_libvirt::Result<()> {
            self.0.lock().unwrap().pause(n)
        }
        fn resume(&mut self, n: &str) -> vo_libvirt::Result<()> {
            self.0.lock().unwrap().resume(n)
        }
        fn domain_capabilities(&self) -> vo_libvirt::Result<String> {
            self.0.lock().unwrap().domain_capabilities()
        }
        fn create_snapshot(&mut self, n: &str, s: &str, d: &str) -> vo_libvirt::Result<()> {
            self.0.lock().unwrap().create_snapshot(n, s, d)
        }
        fn snapshots(&self, n: &str) -> vo_libvirt::Result<Vec<vo_libvirt::SnapshotInfo>> {
            self.0.lock().unwrap().snapshots(n)
        }
        fn current_snapshot(&self, n: &str) -> vo_libvirt::Result<Option<String>> {
            self.0.lock().unwrap().current_snapshot(n)
        }
        fn revert_snapshot(&mut self, n: &str, s: &str) -> vo_libvirt::Result<()> {
            self.0.lock().unwrap().revert_snapshot(n, s)
        }
        fn delete_snapshot(&mut self, n: &str, s: &str, c: bool) -> vo_libvirt::Result<()> {
            self.0.lock().unwrap().delete_snapshot(n, s, c)
        }
        fn screenshot(&self, n: &str) -> vo_libvirt::Result<vo_libvirt::Screenshot> {
            self.0.lock().unwrap().screenshot(n)
        }
        fn open_graphics(&self, n: &str) -> vo_libvirt::Result<vo_libvirt::Graphics> {
            self.0.lock().unwrap().open_graphics(n)
        }
        fn networks(&self) -> vo_libvirt::Result<Vec<vo_libvirt::NetworkInfo>> {
            self.0.lock().unwrap().networks()
        }
        fn storage_pools(&self) -> vo_libvirt::Result<Vec<vo_libvirt::PoolInfo>> {
            self.0.lock().unwrap().storage_pools()
        }
        fn create_volume(
            &mut self,
            p: &str,
            n: &str,
            c: u64,
            f: &str,
        ) -> vo_libvirt::Result<String> {
            self.0.lock().unwrap().create_volume(p, n, c, f)
        }
    }
    let shared = Arc::new(Mutex::new(fake()));
    let outside = shared.clone();
    let (tx, rx) = mpsc::channel();
    let _w = HostWorker::spawn(
        move || Ok(Box::new(Shared(shared.clone())) as Box<dyn Hypervisor>),
        Some(Duration::from_millis(20)),
        move |ev| {
            let _ = tx.send(ev);
        },
    );
    next(&rx);
    next(&rx);
    outside.lock().unwrap().destroy("win11-dev").unwrap();
    let HostEvent::Domains(d) = next(&rx) else {
        panic!("expected domains")
    };
    assert_eq!(d[1], vm("win11-dev", PowerState::ShutOff, false));
}

#[test]
fn connection_failure_is_reported_and_refresh_retries() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let attempts = AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel();
    let w = HostWorker::spawn(
        move || {
            if attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                Err(HypervisorError::Libvirt(
                    "Cannot recv data: Connection reset".into(),
                ))
            } else {
                Ok(Box::new(fake()) as Box<dyn Hypervisor>)
            }
        },
        None,
        move |ev| {
            let _ = tx.send(ev);
        },
    );
    assert_eq!(
        next(&rx),
        HostEvent::Disconnected("libvirt: Cannot recv data: Connection reset".into())
    );
    w.send(HostCommand::Refresh);
    assert_eq!(next(&rx), HostEvent::Connected);
    assert!(matches!(next(&rx), HostEvent::Domains(_)));
}

#[cfg(feature = "libvirt")]
#[test]
fn works_against_libvirt_test_driver() {
    // It renames and deletes its VM, so it has a test driver of its own:
    // test:///default is one host shared by every test in this process.
    let node = std::env::temp_dir().join(format!("vo-test-node-{}.xml", std::process::id()));
    std::fs::write(
        &node,
        "<node><domain type='test'><name>test</name><memory>8388608</memory>\
         <vcpu>2</vcpu><os><type>hvm</type></os></domain></node>",
    )
    .unwrap();
    let uri = format!("test://{}", node.display());
    let (tx, rx) = mpsc::channel();
    let w = HostWorker::spawn(
        move || {
            vo_libvirt::LibvirtHypervisor::open(&uri).map(|h| Box::new(h) as Box<dyn Hypervisor>)
        },
        None,
        move |ev| {
            let _ = tx.send(ev);
        },
    );
    assert_eq!(next(&rx), HostEvent::Connected);
    assert_eq!(
        next(&rx),
        HostEvent::Domains(vec![vm("test", PowerState::Running, false)])
    );
    w.send(HostCommand::FetchXml("test".into()));
    let HostEvent::Xml { name, xml } = next(&rx) else {
        panic!("expected xml")
    };
    assert_eq!(name, "test");
    assert!(xml.contains("<name>test</name>"));
    w.send(HostCommand::FetchStats("test".into()));
    let HostEvent::Stats { stats, .. } = next(&rx) else {
        panic!("expected stats")
    };
    let s = stats.expect("the test driver's VM runs");
    assert!(s.vcpus >= 1 && s.memory_kib > 0, "{s:?}");
    w.send(HostCommand::SetAutostart {
        name: "test".into(),
        on: true,
    });
    let HostEvent::Domains(vms) = next(&rx) else {
        panic!("expected the list")
    };
    assert!(vms[0].autostart, "libvirt now starts it with the host");
    w.send(HostCommand::SetAutostart {
        name: "test".into(),
        on: false,
    });
    assert_eq!(
        next(&rx),
        HostEvent::Domains(vec![vm("test", PowerState::Running, false)])
    );
    // Restart and reset leave it running: nothing changes, nothing fails.
    w.send(HostCommand::Reboot("test".into()));
    w.send(HostCommand::Reset("test".into()));
    w.send(HostCommand::PowerOff("test".into()));
    assert_eq!(
        next(&rx),
        HostEvent::Domains(vec![vm("test", PowerState::ShutOff, false)])
    );
    w.send(HostCommand::Rename {
        name: "test".into(),
        new_name: "renamed".into(),
    });
    assert_eq!(
        next(&rx),
        HostEvent::Domains(vec![vm("renamed", PowerState::ShutOff, false)])
    );
    w.send(HostCommand::Delete {
        name: "renamed".into(),
        disks: vec![],
    });
    assert_eq!(next(&rx), HostEvent::Domains(vec![]));
    let _ = std::fs::remove_file(&node);
}

#[test]
fn define_saves_the_new_xml_and_sends_back_what_the_host_stored() {
    let (w, rx) = spawn(fake());
    next(&rx);
    next(&rx);
    let mut d = vo_model::Domain::parse(ARCH_BIOS).unwrap();
    d.set_vcpus(4);
    w.send(HostCommand::define(d.to_xml()));
    let HostEvent::Xml { name, xml } = next(&rx) else {
        panic!("expected the stored XML")
    };
    assert_eq!(name, "arch-gpu");
    assert_eq!(vo_model::Domain::parse(&xml).unwrap().vcpus(), 4);
    w.send(HostCommand::define("<domain><oops/></domain>".into()));
    assert!(matches!(
        next(&rx),
        HostEvent::Failed {
            action: "save the settings of",
            ..
        }
    ));
}

#[cfg(feature = "libvirt")]
#[test]
fn define_round_trips_through_libvirt_test_driver() {
    let (tx, rx) = mpsc::channel();
    let w = HostWorker::spawn(
        || {
            vo_libvirt::LibvirtHypervisor::open("test:///default")
                .map(|h| Box::new(h) as Box<dyn Hypervisor>)
        },
        None,
        move |ev| {
            let _ = tx.send(ev);
        },
    );
    next(&rx);
    next(&rx);
    w.send(HostCommand::FetchXml("test".into()));
    let HostEvent::Xml { xml, .. } = next(&rx) else {
        panic!("expected xml")
    };
    let mut d = vo_model::Domain::parse(&xml).unwrap();
    d.set_memory_kib(2 * 1024 * 1024);
    d.set_vcpus(1);
    w.send(HostCommand::define(d.to_xml()));
    // The library may refresh in between; the saved XML still comes back.
    let xml = loop {
        match next(&rx) {
            HostEvent::Xml { xml, .. } => break xml,
            HostEvent::Failed { error, .. } => panic!("define failed: {error}"),
            _ => {}
        }
    };
    let stored = vo_model::Domain::parse(&xml).unwrap();
    assert_eq!(stored.vcpus(), 1);
}

#[test]
fn define_takes_the_requested_snapshot_first_with_a_unique_name() {
    use std::sync::{Arc, Mutex};
    let shared = Arc::new(Mutex::new(fake()));
    let probe = shared.clone();
    struct S(Arc<Mutex<FakeHypervisor>>);
    impl Hypervisor for S {
        fn uri(&self) -> &str {
            "x"
        }
        fn list_domains(&self) -> vo_libvirt::Result<Vec<vo_libvirt::DomainInfo>> {
            self.0.lock().unwrap().list_domains()
        }
        fn domain_xml(&self, n: &str) -> vo_libvirt::Result<String> {
            self.0.lock().unwrap().domain_xml(n)
        }
        fn state(&self, n: &str) -> vo_libvirt::Result<PowerState> {
            self.0.lock().unwrap().state(n)
        }
        fn define_xml(&mut self, x: &str) -> vo_libvirt::Result<()> {
            self.0.lock().unwrap().define_xml(x)
        }
        fn undefine(&mut self, n: &str) -> vo_libvirt::Result<()> {
            self.0.lock().unwrap().undefine(n)
        }
        fn start(&mut self, n: &str) -> vo_libvirt::Result<()> {
            self.0.lock().unwrap().start(n)
        }
        fn shutdown(&mut self, n: &str) -> vo_libvirt::Result<()> {
            self.0.lock().unwrap().shutdown(n)
        }
        fn destroy(&mut self, n: &str) -> vo_libvirt::Result<()> {
            self.0.lock().unwrap().destroy(n)
        }
        fn pause(&mut self, n: &str) -> vo_libvirt::Result<()> {
            self.0.lock().unwrap().pause(n)
        }
        fn resume(&mut self, n: &str) -> vo_libvirt::Result<()> {
            self.0.lock().unwrap().resume(n)
        }
        fn domain_capabilities(&self) -> vo_libvirt::Result<String> {
            self.0.lock().unwrap().domain_capabilities()
        }
        fn create_snapshot(&mut self, n: &str, s: &str, d: &str) -> vo_libvirt::Result<()> {
            self.0.lock().unwrap().create_snapshot(n, s, d)
        }
        fn snapshots(&self, n: &str) -> vo_libvirt::Result<Vec<vo_libvirt::SnapshotInfo>> {
            self.0.lock().unwrap().snapshots(n)
        }
        fn current_snapshot(&self, n: &str) -> vo_libvirt::Result<Option<String>> {
            self.0.lock().unwrap().current_snapshot(n)
        }
        fn revert_snapshot(&mut self, n: &str, s: &str) -> vo_libvirt::Result<()> {
            self.0.lock().unwrap().revert_snapshot(n, s)
        }
        fn delete_snapshot(&mut self, n: &str, s: &str, c: bool) -> vo_libvirt::Result<()> {
            self.0.lock().unwrap().delete_snapshot(n, s, c)
        }
        fn screenshot(&self, n: &str) -> vo_libvirt::Result<vo_libvirt::Screenshot> {
            self.0.lock().unwrap().screenshot(n)
        }
        fn open_graphics(&self, n: &str) -> vo_libvirt::Result<vo_libvirt::Graphics> {
            self.0.lock().unwrap().open_graphics(n)
        }
        fn networks(&self) -> vo_libvirt::Result<Vec<vo_libvirt::NetworkInfo>> {
            self.0.lock().unwrap().networks()
        }
        fn storage_pools(&self) -> vo_libvirt::Result<Vec<vo_libvirt::PoolInfo>> {
            self.0.lock().unwrap().storage_pools()
        }
        fn create_volume(
            &mut self,
            p: &str,
            n: &str,
            c: u64,
            f: &str,
        ) -> vo_libvirt::Result<String> {
            self.0.lock().unwrap().create_volume(p, n, c, f)
        }
    }
    let (tx, rx) = mpsc::channel();
    let w = HostWorker::spawn(
        move || Ok(Box::new(S(shared.clone())) as Box<dyn Hypervisor>),
        None,
        move |ev| {
            let _ = tx.send(ev);
        },
    );
    next(&rx);
    next(&rx);
    for _ in 0..2 {
        w.send(HostCommand::Define {
            xml: ARCH_BIOS.into(),
            snapshot_first: Some("before-uefi-switch".into()),
            volumes: vec![],
        });
        assert!(matches!(next(&rx), HostEvent::Xml { .. }));
    }
    assert_eq!(
        probe.lock().unwrap().snapshot_names("arch-gpu").unwrap(),
        ["before-uefi-switch", "before-uefi-switch-2"]
    );
}

#[test]
fn caps_come_from_the_host() {
    let h = fake().with_domcaps(include_str!("fixtures/domcaps-arch-q35.xml"));
    let (w, rx) = spawn(h);
    next(&rx);
    next(&rx);
    w.send(HostCommand::FetchCaps);
    let HostEvent::Caps(Some(caps)) = next(&rx) else {
        panic!("expected caps")
    };
    assert!(caps.uefi && caps.secure_boot);

    // A host that can't answer gives None, and the Firmware page says so.
    let (w, rx) = spawn(fake());
    next(&rx);
    next(&rx);
    w.send(HostCommand::FetchCaps);
    assert_eq!(next(&rx), HostEvent::Caps(None));
}

#[test]
fn screenshots_are_decoded_and_scaled_for_the_summary_page() {
    // A 1920x1080 PPM, as QEMU sends.
    let mut ppm = b"P6\n1920 1080\n255\n".to_vec();
    ppm.extend(std::iter::repeat_n([10u8, 20, 30], 1920 * 1080).flatten());
    let h = fake().with_screenshot(
        "win11-dev",
        vo_libvirt::Screenshot {
            mime: "image/x-portable-pixmap".into(),
            data: ppm,
        },
    );
    let (w, rx) = spawn(h);
    next(&rx);
    next(&rx);
    w.send(HostCommand::Screenshot("win11-dev".into()));
    let HostEvent::Screenshot {
        name,
        image: Some(img),
    } = next(&rx)
    else {
        panic!("expected a screenshot")
    };
    assert_eq!(name, "win11-dev");
    assert_eq!((img.width, img.height), (960, 540));
    assert_eq!(&img.rgba[..4], &[10, 20, 30, 255]);

    // A powered-off VM has no screen: no image, and no error in the status bar.
    w.send(HostCommand::Screenshot("arch-gpu".into()));
    assert_eq!(
        next(&rx),
        HostEvent::Screenshot {
            name: "arch-gpu".into(),
            image: None
        }
    );
}

#[test]
fn resources_list_networks_and_pools() {
    let h = fake().with_network("default", true).with_pool(
        "default",
        "/var/lib/libvirt/images",
        200 << 30,
    );
    let (w, rx) = spawn(h);
    next(&rx);
    next(&rx);
    w.send(HostCommand::FetchResources);
    let HostEvent::Resources(r) = next(&rx) else {
        panic!("expected resources")
    };
    assert_eq!(r.networks[0].name, "default");
    assert_eq!(r.pools[0].path.as_deref(), Some("/var/lib/libvirt/images"));
}

#[test]
fn resources_say_how_much_memory_the_host_has() {
    let (w, rx) = spawn(fake().with_host_memory_kib(64 << 20));
    next(&rx);
    next(&rx);
    w.send(HostCommand::FetchResources);
    let HostEvent::Resources(r) = next(&rx) else {
        panic!("expected resources")
    };
    assert_eq!(r.memory_kib, Some(64 << 20));
}

#[test]
fn define_creates_new_volumes_first() {
    use std::sync::{Arc, Mutex};
    use vo_core::host::NewVolume;
    let shared = Arc::new(Mutex::new(fake().with_pool(
        "default",
        "/var/lib/libvirt/images",
        200 << 30,
    )));
    let probe = shared.clone();
    let (tx, rx) = mpsc::channel();
    let w = HostWorker::spawn(
        move || Ok(Box::new(Proxy(shared.clone())) as Box<dyn Hypervisor>),
        None,
        move |ev| {
            let _ = tx.send(ev);
        },
    );
    next(&rx);
    next(&rx);
    let vol = |pool: &str| NewVolume {
        pool: pool.into(),
        name: "arch-gpu-1.qcow2".into(),
        capacity: 40 << 30,
        format: "qcow2".into(),
        source: None,
        pool_dir: None,
    };
    w.send(HostCommand::Define {
        xml: ARCH_BIOS.into(),
        snapshot_first: None,
        volumes: vec![vol("default")],
    });
    assert!(matches!(next(&rx), HostEvent::Xml { .. }));
    assert_eq!(
        probe.lock().unwrap().created_volumes(),
        [("default".to_owned(), "arch-gpu-1.qcow2".to_owned())]
    );

    // A volume that can't be made stops the save before anything changes.
    let changed = ARCH_BIOS.replace("<vcpu placement='static'>8", "<vcpu placement='static'>2");
    w.send(HostCommand::Define {
        xml: changed,
        snapshot_first: None,
        volumes: vec![vol("nope")],
    });
    let HostEvent::Failed { error, .. } = next(&rx) else {
        panic!("expected failure")
    };
    assert!(error.contains("nope"), "{error}");
    let xml = probe.lock().unwrap().domain_xml("arch-gpu").unwrap();
    assert!(xml.contains(">8<"), "definition untouched");

    // A volume with a source is imported (copied and converted) instead.
    w.send(HostCommand::Define {
        xml: ARCH_BIOS.into(),
        snapshot_first: None,
        volumes: vec![NewVolume {
            name: "imported.qcow2".into(),
            source: Some("/vms/Arch/Arch.vmdk".into()),
            ..vol("default")
        }],
    });
    assert!(matches!(next(&rx), HostEvent::Xml { .. }));
    assert_eq!(
        probe.lock().unwrap().imported_volumes(),
        [(
            "default".to_owned(),
            "imported.qcow2".to_owned(),
            "/vms/Arch/Arch.vmdk".to_owned()
        )]
    );
}

/// Shares one fake between the worker and the test.
struct Proxy(std::sync::Arc<std::sync::Mutex<FakeHypervisor>>);

impl Hypervisor for Proxy {
    fn uri(&self) -> &str {
        "qemu:///system"
    }
    fn list_domains(&self) -> vo_libvirt::Result<Vec<vo_libvirt::DomainInfo>> {
        self.0.lock().unwrap().list_domains()
    }
    fn domain_xml(&self, n: &str) -> vo_libvirt::Result<String> {
        self.0.lock().unwrap().domain_xml(n)
    }
    fn state(&self, n: &str) -> vo_libvirt::Result<PowerState> {
        self.0.lock().unwrap().state(n)
    }
    fn define_xml(&mut self, x: &str) -> vo_libvirt::Result<()> {
        self.0.lock().unwrap().define_xml(x)
    }
    fn undefine(&mut self, n: &str) -> vo_libvirt::Result<()> {
        self.0.lock().unwrap().undefine(n)
    }
    fn start(&mut self, n: &str) -> vo_libvirt::Result<()> {
        self.0.lock().unwrap().start(n)
    }
    fn shutdown(&mut self, n: &str) -> vo_libvirt::Result<()> {
        self.0.lock().unwrap().shutdown(n)
    }
    fn destroy(&mut self, n: &str) -> vo_libvirt::Result<()> {
        self.0.lock().unwrap().destroy(n)
    }
    fn pause(&mut self, n: &str) -> vo_libvirt::Result<()> {
        self.0.lock().unwrap().pause(n)
    }
    fn resume(&mut self, n: &str) -> vo_libvirt::Result<()> {
        self.0.lock().unwrap().resume(n)
    }
    fn domain_capabilities(&self) -> vo_libvirt::Result<String> {
        self.0.lock().unwrap().domain_capabilities()
    }
    fn create_snapshot(&mut self, n: &str, s: &str, d: &str) -> vo_libvirt::Result<()> {
        self.0.lock().unwrap().create_snapshot(n, s, d)
    }
    fn snapshots(&self, n: &str) -> vo_libvirt::Result<Vec<vo_libvirt::SnapshotInfo>> {
        self.0.lock().unwrap().snapshots(n)
    }
    fn current_snapshot(&self, n: &str) -> vo_libvirt::Result<Option<String>> {
        self.0.lock().unwrap().current_snapshot(n)
    }
    fn revert_snapshot(&mut self, n: &str, s: &str) -> vo_libvirt::Result<()> {
        self.0.lock().unwrap().revert_snapshot(n, s)
    }
    fn delete_snapshot(&mut self, n: &str, s: &str, c: bool) -> vo_libvirt::Result<()> {
        self.0.lock().unwrap().delete_snapshot(n, s, c)
    }
    fn screenshot(&self, n: &str) -> vo_libvirt::Result<vo_libvirt::Screenshot> {
        self.0.lock().unwrap().screenshot(n)
    }
    fn open_graphics(&self, n: &str) -> vo_libvirt::Result<vo_libvirt::Graphics> {
        self.0.lock().unwrap().open_graphics(n)
    }
    fn networks(&self) -> vo_libvirt::Result<Vec<vo_libvirt::NetworkInfo>> {
        self.0.lock().unwrap().networks()
    }
    fn storage_pools(&self) -> vo_libvirt::Result<Vec<vo_libvirt::PoolInfo>> {
        self.0.lock().unwrap().storage_pools()
    }
    fn create_volume(&mut self, p: &str, n: &str, c: u64, f: &str) -> vo_libvirt::Result<String> {
        self.0.lock().unwrap().create_volume(p, n, c, f)
    }
    fn ensure_dir_pool(&mut self, n: &str, d: &str) -> vo_libvirt::Result<()> {
        self.0.lock().unwrap().ensure_dir_pool(n, d)
    }
    fn import_volume(&mut self, p: &str, n: &str, s: &str, f: &str) -> vo_libvirt::Result<String> {
        self.0.lock().unwrap().import_volume(p, n, s, f)
    }
    fn watch(&mut self, notify: vo_libvirt::Notify) -> bool {
        self.0.lock().unwrap().watch(notify)
    }
    fn host_usb_devices(&self) -> vo_libvirt::Result<Vec<vo_libvirt::UsbDevice>> {
        self.0.lock().unwrap().host_usb_devices()
    }
    fn watch_devices(&mut self, notify: vo_libvirt::Notify) -> bool {
        self.0.lock().unwrap().watch_devices(notify)
    }
}

#[test]
fn host_events_update_the_library_without_polling() {
    use std::sync::{Arc, Mutex};
    let shared = Arc::new(Mutex::new(fake()));
    let probe = shared.clone();
    let (tx, rx) = mpsc::channel();
    let _w = HostWorker::spawn(
        move || Ok(Box::new(Proxy(shared.clone())) as Box<dyn Hypervisor>),
        None,
        move |ev| {
            let _ = tx.send(ev);
        },
    );
    next(&rx);
    next(&rx);
    // virsh start, elsewhere:
    probe
        .lock()
        .unwrap()
        .change_state_elsewhere("arch-gpu", PowerState::Running)
        .unwrap();
    let HostEvent::Domains(vms) = next(&rx) else {
        panic!("expected domains")
    };
    assert!(
        vms.iter()
            .any(|v| v.name == "arch-gpu" && v.state == PowerState::Running)
    );
}

#[test]
fn dropping_the_handle_stops_a_watching_worker() {
    // The fake keeps the watcher (and with it a sender to the worker's
    // queue) alive after the worker is gone; the thread must still end.
    let h = fake();
    let (tx, rx) = mpsc::channel::<HostEvent>();
    let w = HostWorker::spawn(
        move || Ok(Box::new(h.clone()) as Box<dyn Hypervisor>),
        None,
        move |ev| {
            let _ = tx.send(ev);
        },
    );
    next(&rx);
    next(&rx);
    drop(w);
    // The worker owns the only other copy of the emit closure: once its
    // thread ends, the channel disconnects.
    loop {
        match rx.recv_timeout(WAIT) {
            Ok(_) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => panic!("worker thread kept running"),
        }
    }
}

#[test]
fn snapshot_commands_answer_with_the_tree() {
    let (w, rx) = spawn(fake());
    next(&rx);
    next(&rx);
    let win = || "win11-dev".to_owned();
    w.send(HostCommand::FetchSnapshots(win()));
    assert_eq!(
        next(&rx),
        HostEvent::Snapshots {
            name: win(),
            list: vec![],
            current: None
        }
    );

    w.send(HostCommand::TakeSnapshot {
        name: win(),
        snapshot: "Clean install".into(),
        description: "fresh".into(),
    });
    let HostEvent::Snapshots { list, current, .. } = next(&rx) else {
        panic!("expected the tree")
    };
    assert_eq!(list[0].name, "Clean install");
    assert_eq!(list[0].description, "fresh");
    assert_eq!(current.as_deref(), Some("Clean install"));

    w.send(HostCommand::PowerOff(win()));
    assert!(matches!(next(&rx), HostEvent::Domains(_)));
    w.send(HostCommand::TakeSnapshot {
        name: win(),
        snapshot: "Powered off".into(),
        description: String::new(),
    });
    let HostEvent::Snapshots { list, .. } = next(&rx) else {
        panic!("expected the tree")
    };
    assert_eq!(list[1].parent.as_deref(), Some("Clean install"));

    // Reverting changes the tree's "here", the definition and the state.
    w.send(HostCommand::RevertSnapshot {
        name: win(),
        snapshot: "Clean install".into(),
    });
    let HostEvent::Snapshots { current, .. } = next(&rx) else {
        panic!("expected the tree")
    };
    assert_eq!(current.as_deref(), Some("Clean install"));
    assert!(matches!(next(&rx), HostEvent::Xml { name, .. } if name == "win11-dev"));
    let HostEvent::Domains(d) = next(&rx) else {
        panic!("expected domains")
    };
    assert_eq!(d[1].state, PowerState::Running);

    w.send(HostCommand::DeleteSnapshot {
        name: win(),
        snapshot: "Clean install".into(),
        children: true,
    });
    assert_eq!(
        next(&rx),
        HostEvent::Snapshots {
            name: win(),
            list: vec![],
            current: None
        }
    );

    w.send(HostCommand::RevertSnapshot {
        name: win(),
        snapshot: "nope".into(),
    });
    let HostEvent::Failed { name, action, .. } = next(&rx) else {
        panic!("expected a failure")
    };
    assert_eq!(
        (name.as_str(), action),
        ("win11-dev", "revert to a snapshot of")
    );
}

#[test]
fn network_commands_answer_with_the_networks() {
    use vo_core::networks::{plan, suggest_new};
    let (w, rx) = spawn(
        fake()
            .with_network("default", true)
            .with_host_nic("enp5s0", true),
    );
    next(&rx);
    next(&rx);
    w.send(HostCommand::FetchNetworks);
    let HostEvent::Networks { list, nics, .. } = next(&rx) else {
        panic!("expected networks")
    };
    assert_eq!(list.len(), 1);
    assert_eq!(nics[0].name, "enp5s0");

    let existing: Vec<_> = list
        .iter()
        .map(|d| vo_model::network::Network::parse(&d.xml).unwrap())
        .collect();
    let new = suggest_new(&existing);
    w.send(HostCommand::ApplyNetwork(plan(
        None,
        &new,
        vo_core::networks::Wanted {
            running: true,
            autostart: true,
        },
    )));
    let HostEvent::Networks { list, .. } = next(&rx) else {
        panic!("expected networks")
    };
    let made = list
        .iter()
        .find(|d| d.xml.contains("<name>network1</name>"))
        .expect("defined");
    assert!(made.active && made.autostart);
    assert!(
        matches!(next(&rx), HostEvent::Resources(r) if r.networks.len() == 2),
        "VM Settings hears about it too"
    );

    w.send(HostCommand::DeleteNetwork("network1".into()));
    let HostEvent::Networks { list, .. } = next(&rx) else {
        panic!("expected networks")
    };
    assert_eq!(list.len(), 1);
    next(&rx);

    w.send(HostCommand::DeleteNetwork("nope".into()));
    let HostEvent::Failed { name, action, .. } = next(&rx) else {
        panic!("expected a failure")
    };
    assert_eq!((name.as_str(), action), ("nope", "remove the network"));
    assert!(
        matches!(next(&rx), HostEvent::Networks { list, .. } if list.len() == 1),
        "a failure still sends the networks, so the editor shows what's there"
    );
}

#[test]
fn storage_commands_answer_with_pools_volumes_and_users() {
    use vo_core::storage::StorageOp;
    const GIB: u64 = 1 << 30;
    let (w, rx) = spawn(
        fake()
            .with_pool("default", "/var/lib/libvirt/images", 200 * GIB)
            .with_volume("default", "arch-gpu.qcow2", "qcow2", 64 * GIB, 20 * GIB)
            .with_volume("default", "spare.qcow2", "qcow2", 10 * GIB, GIB),
    );
    next(&rx);
    next(&rx);
    w.send(HostCommand::FetchStorage);
    let HostEvent::Storage(s) = next(&rx) else {
        panic!("expected storage")
    };
    assert_eq!(s.pools[0].name, "default");
    let names: Vec<_> = s.volumes["default"]
        .iter()
        .map(|v| v.name.as_str())
        .collect();
    assert_eq!(names, ["arch-gpu.qcow2", "spare.qcow2"]);
    let users = &s.users["/var/lib/libvirt/images/arch-gpu.qcow2"];
    assert_eq!(
        (users[0].vm.as_str(), users[0].running),
        ("arch-gpu", false)
    );

    let storage = |rx: &mpsc::Receiver<HostEvent>| loop {
        match next(rx) {
            HostEvent::Storage(s) => break s,
            HostEvent::Resources(_) => {}
            other => panic!("expected storage, got {other:?}"),
        }
    };
    let vol = |s: &vo_core::host::StorageView, name: &str| {
        s.volumes["default"]
            .iter()
            .find(|v| v.name == name)
            .cloned()
    };

    w.send(HostCommand::Storage(StorageOp::Create {
        pool: "default".into(),
        name: "data.qcow2".into(),
        capacity: 20 * GIB,
        format: "qcow2".into(),
    }));
    let s = storage(&rx);
    assert_eq!(vol(&s, "data.qcow2").unwrap().capacity, 20 * GIB);

    w.send(HostCommand::Storage(StorageOp::Expand {
        pool: "default".into(),
        name: "data.qcow2".into(),
        capacity: 30 * GIB,
    }));
    assert_eq!(vol(&storage(&rx), "data.qcow2").unwrap().capacity, 30 * GIB);

    w.send(HostCommand::Storage(StorageOp::Copy {
        pool: "default".into(),
        name: "spare.qcow2".into(),
        new_name: "spare.raw".into(),
        format: "raw".into(),
    }));
    assert_eq!(vol(&storage(&rx), "spare.raw").unwrap().format, "raw");

    // Compacting keeps the name and format, and frees space.
    w.send(HostCommand::Storage(StorageOp::Compact {
        pool: "default".into(),
        name: "spare.qcow2".into(),
    }));
    let s = storage(&rx);
    let spare = vol(&s, "spare.qcow2").unwrap();
    assert_eq!(spare.format, "qcow2");
    assert!(spare.allocation < GIB, "{spare:?}");
    assert!(vol(&s, "spare.qcow2.compacting").is_none(), "no leftovers");

    w.send(HostCommand::Storage(StorageOp::Delete {
        pool: "default".into(),
        name: "spare.raw".into(),
    }));
    assert!(vol(&storage(&rx), "spare.raw").is_none());

    w.send(HostCommand::Storage(StorageOp::Delete {
        pool: "default".into(),
        name: "nope".into(),
    }));
    let failed = loop {
        match next(&rx) {
            HostEvent::Resources(_) => {}
            other => break other,
        }
    };
    let HostEvent::Failed { name, action, .. } = failed else {
        panic!("expected a failure, got {failed:?}")
    };
    assert_eq!((name.as_str(), action), ("nope", "delete the disk"));
    assert!(
        matches!(next(&rx), HostEvent::Storage(_)),
        "and the list again"
    );
}

fn spawn_with_history(
    h: FakeHypervisor,
    tag: &str,
) -> (
    HostWorker,
    mpsc::Receiver<HostEvent>,
    vo_core::xml_history::XmlHistory,
) {
    let dir = std::env::temp_dir().join(format!("vo-worker-history-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let history = vo_core::xml_history::XmlHistory::at(dir);
    let (tx, rx) = mpsc::channel();
    let worker = HostWorker::spawn_with(
        move || Ok(Box::new(h.clone()) as Box<dyn Hypervisor>),
        None,
        Some(history.clone()),
        move |ev| {
            let _ = tx.send(ev);
        },
    );
    next(&rx);
    next(&rx);
    (worker, rx, history)
}

fn vcpus(xml: &str) -> u32 {
    vo_model::Domain::parse(xml).unwrap().vcpus()
}

fn history_of(rx: &mpsc::Receiver<HostEvent>) -> (Vec<vo_core::xml_history::XmlVersion>, String) {
    match next(rx) {
        HostEvent::XmlHistory {
            name,
            versions,
            current,
        } => {
            assert_eq!(name, "arch-gpu");
            (versions, current)
        }
        other => panic!("expected the history, got {other:?}"),
    }
}

#[test]
fn saving_settings_keeps_the_old_and_new_definitions() {
    let (w, rx, _h) = spawn_with_history(fake(), "save");
    let mut d = vo_model::Domain::parse(ARCH_BIOS).unwrap();
    d.set_vcpus(4);
    w.send(HostCommand::define(d.to_xml()));
    assert!(matches!(next(&rx), HostEvent::Xml { .. }));
    w.send(HostCommand::FetchXmlHistory("arch-gpu".into()));
    let (versions, current) = history_of(&rx);
    assert_eq!(vcpus(&current), 4);
    let summary: Vec<(u32, &str)> = versions
        .iter()
        .map(|v| (vcpus(&v.xml), v.reason.as_str()))
        .collect();
    assert_eq!(summary, vec![(4, "Settings saved"), (8, "Original")]);
}

#[test]
fn restoring_an_old_version_defines_it_again() {
    let (w, rx, _h) = spawn_with_history(fake(), "restore");
    let mut d = vo_model::Domain::parse(ARCH_BIOS).unwrap();
    d.set_vcpus(4);
    w.send(HostCommand::define(d.to_xml()));
    next(&rx);
    w.send(HostCommand::FetchXmlHistory("arch-gpu".into()));
    let (versions, _) = history_of(&rx);
    let original = versions.last().unwrap().id.clone();
    w.send(HostCommand::RestoreXml {
        name: "arch-gpu".into(),
        id: original,
    });
    let HostEvent::Xml { xml, .. } = next(&rx) else {
        panic!("expected the restored XML")
    };
    assert_eq!(vcpus(&xml), 8);
    let (versions, current) = history_of(&rx);
    assert_eq!(vcpus(&current), 8);
    assert_eq!(versions.len(), 3);
    assert_eq!(versions[0].reason, "Restored an earlier version");
}

#[test]
fn restoring_a_version_that_is_gone_fails_cleanly() {
    let (w, rx, _h) = spawn_with_history(fake(), "gone");
    w.send(HostCommand::RestoreXml {
        name: "arch-gpu".into(),
        id: "0000000000000-000".into(),
    });
    assert!(matches!(
        next(&rx),
        HostEvent::Failed {
            action: "restore an earlier configuration of",
            ..
        }
    ));
}

#[test]
fn with_history_off_saving_records_nothing() {
    let (w, rx, h) = spawn_with_history(fake(), "off");
    h.set_enabled(false);
    let mut d = vo_model::Domain::parse(ARCH_BIOS).unwrap();
    d.set_vcpus(4);
    w.send(HostCommand::define(d.to_xml()));
    next(&rx);
    w.send(HostCommand::FetchXmlHistory("arch-gpu".into()));
    assert!(history_of(&rx).0.is_empty());
}

#[test]
fn a_new_vm_is_recorded_as_created() {
    let (w, rx, _h) = spawn_with_history(fake(), "new");
    let xml = ARCH_BIOS
        .replace("<name>arch-gpu</name>", "<name>fresh</name>")
        .replace(
            "4b1e0c52-7d1a-4f0e-9a51-2c6f0d9b9c2a",
            "11111111-2222-3333-4444-555555555555",
        );
    w.send(HostCommand::define(xml));
    w.send(HostCommand::FetchXmlHistory("fresh".into()));
    let versions = loop {
        if let HostEvent::XmlHistory { versions, .. } = next(&rx) {
            break versions;
        }
    };
    let reasons: Vec<&str> = versions.iter().map(|v| v.reason.as_str()).collect();
    assert_eq!(reasons, vec!["Created"]);
}

#[test]
fn resources_include_the_hosts_pci_devices() {
    let gpu = vo_libvirt::PciDevice {
        address: "0000:03:00.0".into(),
        class: 0x030000,
        ..Default::default()
    };
    let (w, rx) = spawn(fake().with_pci_device(gpu.clone()));
    next(&rx);
    next(&rx);
    w.send(HostCommand::FetchResources);
    let HostEvent::Resources(r) = next(&rx) else {
        panic!("expected resources")
    };
    assert_eq!(r.pci, vec![gpu]);
}

/// Skips events until one matches.
fn until(rx: &mpsc::Receiver<HostEvent>, f: impl Fn(&HostEvent) -> bool) -> HostEvent {
    loop {
        let ev = next(rx);
        if f(&ev) {
            return ev;
        }
    }
}

#[test]
fn restart_and_reset_reach_a_running_vm_only() {
    let h = fake();
    let (w, rx) = spawn(h.clone());
    next(&rx);
    next(&rx);
    w.send(HostCommand::Reboot("win11-dev".into()));
    w.send(HostCommand::Reset("win11-dev".into()));
    w.send(HostCommand::Reboot("arch-gpu".into()));
    assert_eq!(
        until(&rx, |e| matches!(e, HostEvent::Failed { .. })),
        HostEvent::Failed {
            name: "arch-gpu".into(),
            action: "restart",
            error: HypervisorError::NotRunning("arch-gpu".into()).to_string(),
        }
    );
    assert_eq!(
        h.restarts(),
        vec![
            ("win11-dev".to_owned(), "reboot"),
            ("win11-dev".to_owned(), "reset")
        ]
    );
}

#[test]
fn deleting_a_vm_removes_it_and_only_the_disks_asked_for() {
    let h = fake()
        .with_pool("default", "/var/lib/libvirt/images", 100 << 30)
        .with_volume("default", "arch.qcow2", "qcow2", 20 << 30, 1 << 30)
        .with_volume("default", "arch-data.qcow2", "qcow2", 20 << 30, 1 << 30);
    let (w, rx) = spawn(h);
    next(&rx);
    next(&rx);
    w.send(HostCommand::Delete {
        name: "arch-gpu".into(),
        disks: vec!["/var/lib/libvirt/images/arch.qcow2".into()],
    });
    assert_eq!(
        next(&rx),
        HostEvent::Domains(vec![vm("win11-dev", PowerState::Running, false)])
    );
    w.send(HostCommand::FetchStorage);
    let HostEvent::Storage(s) = until(&rx, |e| matches!(e, HostEvent::Storage(_))) else {
        unreachable!()
    };
    let left: Vec<&str> = s.volumes["default"]
        .iter()
        .map(|v| v.name.as_str())
        .collect();
    assert_eq!(left, ["arch-data.qcow2"]);
}

const ARCH_ZVOL: &str = "/dev/zvol/tank0/vms/arch-gpu";

/// arch-gpu with its hard disk on a ZFS volume.
fn arch_on_zvol() -> FakeHypervisor {
    FakeHypervisor::new("qemu:///system")
        .with_domain(
            &ARCH_BIOS.replace("/var/lib/libvirt/images/arch-gpu.qcow2", ARCH_ZVOL),
            PowerState::ShutOff,
        )
        .with_pool("vms", "/dev/zvol/tank0/vms", 100 << 30)
        .with_volume("vms", "arch-gpu", "raw", 20 << 30, 20 << 30)
        .with_zfs_snapshots(ARCH_ZVOL, &["2025-12-30"])
        .with_zfs_snapshots("/dev/zvol/tank0/vms/other", &[])
}

#[test]
fn delete_looks_up_each_zvols_zfs_snapshots() {
    let h =
        arch_on_zvol().with_zfs_unreadable("/dev/zvol/tank0/vms/broken", "zfs: command not found");
    let (w, rx) = spawn(h);
    next(&rx);
    next(&rx);
    w.send(HostCommand::FetchDiskSnapshots {
        name: "arch-gpu".into(),
        paths: vec![
            ARCH_ZVOL.into(),
            "/dev/zvol/tank0/vms/other".into(),
            "/dev/zvol/tank0/vms/broken".into(),
        ],
    });
    assert_eq!(
        until(&rx, |e| matches!(e, HostEvent::DiskSnapshots { .. })),
        HostEvent::DiskSnapshots {
            name: "arch-gpu".into(),
            found: vec![
                (ARCH_ZVOL.into(), Ok(vec!["2025-12-30".into()])),
                ("/dev/zvol/tank0/vms/other".into(), Ok(vec![])),
                (
                    "/dev/zvol/tank0/vms/broken".into(),
                    Err("libvirt: zfs: command not found".into())
                ),
            ],
        }
    );
}

#[test]
fn deleting_a_zvol_with_zfs_snapshots_removes_nothing() {
    let (w, rx) = spawn(arch_on_zvol());
    next(&rx);
    next(&rx);
    w.send(HostCommand::Delete {
        name: "arch-gpu".into(),
        disks: vec![ARCH_ZVOL.into()],
    });
    let HostEvent::Failed { action, error, .. } =
        until(&rx, |e| matches!(e, HostEvent::Failed { .. }))
    else {
        unreachable!()
    };
    assert_eq!(action, "delete");
    assert!(error.contains("arch-gpu was not deleted"), "{error}");
    assert!(
        error.contains(&format!("{ARCH_ZVOL} has a ZFS snapshot: 2025-12-30")),
        "{error}"
    );
    w.send(HostCommand::FetchXml("arch-gpu".into()));
    let HostEvent::Xml { xml, .. } = until(&rx, |e| matches!(e, HostEvent::Xml { .. })) else {
        unreachable!()
    };
    assert!(xml.contains(ARCH_ZVOL), "the VM is still there");
}

#[test]
fn a_zvol_that_cant_be_deleted_for_snapshots_says_so_plainly() {
    // The snapshots couldn't be looked up first, so libvirt's zfs destroy
    // is what refuses.
    let h = arch_on_zvol().with_zfs_unreadable(ARCH_ZVOL, "ssh: connection refused");
    let (w, rx) = spawn(h);
    next(&rx);
    next(&rx);
    w.send(HostCommand::Delete {
        name: "arch-gpu".into(),
        disks: vec![ARCH_ZVOL.into()],
    });
    let HostEvent::Failed { error, .. } = until(&rx, |e| matches!(e, HostEvent::Failed { .. }))
    else {
        unreachable!()
    };
    assert_eq!(
        error,
        format!(
            "libvirt: arch-gpu was removed, but these disks were not deleted: \
             {ARCH_ZVOL} has a ZFS snapshot: 2025-12-30"
        )
    );
}

#[test]
fn a_running_vm_is_not_deleted_or_renamed() {
    let (w, rx) = spawn(fake());
    next(&rx);
    next(&rx);
    w.send(HostCommand::Delete {
        name: "win11-dev".into(),
        disks: vec![],
    });
    let HostEvent::Failed { action, error, .. } = next(&rx) else {
        panic!("expected a failure")
    };
    assert_eq!(action, "delete");
    assert!(error.contains("Power it off first"), "{error}");
    w.send(HostCommand::Rename {
        name: "win11-dev".into(),
        new_name: "win11".into(),
    });
    let HostEvent::Failed { action, .. } = next(&rx) else {
        panic!("expected a failure")
    };
    assert_eq!(action, "rename");
}

#[test]
fn renaming_keeps_the_vm_under_its_new_name() {
    let (w, rx) = spawn(fake());
    next(&rx);
    next(&rx);
    w.send(HostCommand::Rename {
        name: "arch-gpu".into(),
        new_name: "arch-workstation".into(),
    });
    assert_eq!(
        next(&rx),
        HostEvent::Domains(vec![
            vm("arch-workstation", PowerState::ShutOff, true),
            vm("win11-dev", PowerState::Running, false),
        ])
    );
    w.send(HostCommand::FetchXml("arch-workstation".into()));
    let HostEvent::Xml { xml, .. } = next(&rx) else {
        panic!("expected xml")
    };
    assert!(xml.contains("<name>arch-workstation</name>"));
}

#[test]
fn autostart_is_listed_and_can_be_switched() {
    let (w, rx) = spawn(fake());
    next(&rx);
    next(&rx);
    w.send(HostCommand::SetAutostart {
        name: "arch-gpu".into(),
        on: true,
    });
    let HostEvent::Domains(vms) = next(&rx) else {
        panic!("expected the list")
    };
    let starts: Vec<&str> = vms
        .iter()
        .filter(|v| v.autostart)
        .map(|v| v.name.as_str())
        .collect();
    assert_eq!(starts, ["arch-gpu"]);
    assert_eq!(
        HostCommand::SetAutostart {
            name: "x".into(),
            on: true
        }
        .verb(),
        "change autostart of"
    );
}

#[test]
fn cloning_copies_the_hard_disk_and_defines_the_copy() {
    let h = fake()
        .with_pool("default", "/var/lib/libvirt/images", 100 << 30)
        .with_volume("default", "arch-gpu.qcow2", "qcow2", 40 << 30, 8 << 30);
    let (w, rx) = spawn(h);
    next(&rx);
    next(&rx);
    w.send(HostCommand::Clone {
        name: "arch-gpu".into(),
        new_name: "web".into(),
    });
    let HostEvent::Domains(vms) = next(&rx) else {
        panic!("expected the list")
    };
    let names: Vec<&str> = vms.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, ["arch-gpu", "web", "win11-dev"]);
    w.send(HostCommand::FetchXml("web".into()));
    let HostEvent::Xml { xml, .. } = next(&rx) else {
        panic!("expected xml")
    };
    assert!(xml.contains("/var/lib/libvirt/images/web.qcow2"), "{xml}");
    assert!(
        xml.contains("archlinux-2026.12.01-x86_64.iso"),
        "the ISO is shared"
    );
}

#[test]
fn a_running_vm_is_not_cloned() {
    let (w, rx) = spawn(fake());
    next(&rx);
    next(&rx);
    w.send(HostCommand::Clone {
        name: "win11-dev".into(),
        new_name: "w2".into(),
    });
    let HostEvent::Failed { action, error, .. } = next(&rx) else {
        panic!("expected a failure")
    };
    assert_eq!(action, "clone");
    assert!(error.contains("Power it off first"), "{error}");
}

#[test]
fn a_clone_whose_disk_cant_be_copied_leaves_nothing_behind() {
    // arch-gpu's disk is in no pool here.
    let (w, rx) = spawn(fake().with_pool("default", "/srv", 1 << 30));
    next(&rx);
    next(&rx);
    w.send(HostCommand::Clone {
        name: "arch-gpu".into(),
        new_name: "web".into(),
    });
    let HostEvent::Failed { action, .. } = next(&rx) else {
        panic!("expected a failure")
    };
    assert_eq!(action, "clone");
    w.send(HostCommand::FetchXml("web".into()));
    assert!(
        matches!(next(&rx), HostEvent::Failed { .. }),
        "no VM called web"
    );
}

#[test]
fn a_running_vm_reports_its_usage_counters() {
    let (w, rx) = spawn(fake());
    next(&rx);
    next(&rx);
    w.send(HostCommand::FetchStats("win11-dev".into()));
    let HostEvent::Stats { name, stats } = next(&rx) else {
        panic!("expected stats")
    };
    assert_eq!(name, "win11-dev");
    let s = stats.expect("running");
    assert_eq!(s.vcpus, 4);
    // A powered-off VM has none, and that's no error to report.
    w.send(HostCommand::FetchStats("arch-gpu".into()));
    assert_eq!(
        next(&rx),
        HostEvent::Stats {
            name: "arch-gpu".into(),
            stats: None
        }
    );
}

#[test]
fn a_usb_device_plugs_into_a_running_vm_and_its_definition() {
    let (w, rx) = spawn(fake());
    next(&rx);
    next(&rx);
    w.send(HostCommand::SetUsb {
        name: "win11-dev".into(),
        vendor: 0x046d,
        product: 0xc52b,
        on: true,
    });
    let HostEvent::Xml { name, xml } = next(&rx) else {
        panic!("expected the new definition")
    };
    assert_eq!(name, "win11-dev");
    let d = vo_model::Domain::parse(&xml).unwrap();
    assert_eq!(d.usb_hostdevs(), [(0x046d, 0xc52b)]);
    w.send(HostCommand::SetUsb {
        name: "win11-dev".into(),
        vendor: 0x046d,
        product: 0xc52b,
        on: false,
    });
    let HostEvent::Xml { xml, .. } = next(&rx) else {
        panic!("expected the new definition")
    };
    assert!(
        vo_model::Domain::parse(&xml)
            .unwrap()
            .usb_hostdevs()
            .is_empty()
    );
}

fn yubikey() -> vo_libvirt::UsbDevice {
    vo_libvirt::UsbDevice {
        vendor_id: 0x1050,
        product_id: 0x0407,
        vendor: "Yubico.com".into(),
        product: "Yubikey 4/5 OTP+U2F+CCID".into(),
        bus: 3,
        device: 7,
    }
}

/// A worker on a shared fake, past its first listing and resources.
fn spawn_listed(
    h: FakeHypervisor,
    poll: Option<Duration>,
) -> (
    HostWorker,
    mpsc::Receiver<HostEvent>,
    std::sync::Arc<std::sync::Mutex<FakeHypervisor>>,
) {
    let shared = std::sync::Arc::new(std::sync::Mutex::new(h));
    let probe = shared.clone();
    let (tx, rx) = mpsc::channel();
    let w = HostWorker::spawn(
        move || Ok(Box::new(Proxy(shared.clone())) as Box<dyn Hypervisor>),
        poll,
        move |ev| {
            let _ = tx.send(ev);
        },
    );
    next(&rx);
    next(&rx);
    w.send(HostCommand::FetchResources);
    let HostEvent::Resources(r) = next(&rx) else {
        panic!("expected resources")
    };
    assert!(r.usb.is_empty());
    (w, rx, probe)
}

#[test]
fn a_usb_device_plugged_in_or_out_is_listed_once_without_asking() {
    let (_w, rx, probe) = spawn_listed(fake(), None);
    probe.lock().unwrap().plug_usb_device(yubikey());
    assert_eq!(next(&rx), HostEvent::UsbDevices(vec![yubikey()]));
    // The device's events and its interface's make one new list.
    assert!(rx.recv_timeout(Duration::from_secs(1)).is_err());
    probe.lock().unwrap().unplug_usb_device(0x1050, 0x0407);
    assert_eq!(next(&rx), HostEvent::UsbDevices(Vec::new()));
    assert!(rx.recv_timeout(Duration::from_secs(1)).is_err());
}

#[test]
fn a_host_without_events_reads_the_usb_list_again_at_each_poll() {
    let (_w, rx, probe) = spawn_listed(fake().without_events(), Some(Duration::from_millis(50)));
    probe.lock().unwrap().plug_usb_device(yubikey());
    assert_eq!(next(&rx), HostEvent::UsbDevices(vec![yubikey()]));
    // Polls that find the same devices send nothing.
    assert!(rx.recv_timeout(Duration::from_millis(500)).is_err());
    probe.lock().unwrap().unplug_usb_device(0x1050, 0x0407);
    assert_eq!(next(&rx), HostEvent::UsbDevices(Vec::new()));
}

#[test]
fn a_running_vm_opens_its_serial_console() {
    use std::io::{Read, Write};
    let (w, rx) = spawn(fake());
    next(&rx);
    next(&rx);
    w.send(HostCommand::OpenSerial("win11-dev".into()));
    let HostEvent::Serial { name, socket } = next(&rx) else {
        panic!("expected a serial console")
    };
    assert_eq!(name, "win11-dev");
    let mut s = socket.take().expect("taken once");
    assert!(socket.take().is_none());
    s.set_read_timeout(Some(WAIT)).unwrap();
    let mut got = Vec::new();
    let mut buf = [0u8; 64];
    while !String::from_utf8_lossy(&got).contains("login: ") {
        let n = s.read(&mut buf).unwrap();
        got.extend_from_slice(&buf[..n]);
    }
    s.write_all(b"root\r").unwrap();
    let mut echo = Vec::new();
    while !String::from_utf8_lossy(&echo).contains("root\r\n") {
        let n = s.read(&mut buf).unwrap();
        echo.extend_from_slice(&buf[..n]);
    }
}

#[test]
fn finishing_an_install_ejects_the_installer_once() {
    let mut d = vo_model::Domain::parse(
        "<domain type='kvm'><name>fresh</name><memory unit='KiB'>1048576</memory><os><type>hvm</type></os><devices/></domain>",
    )
    .unwrap();
    d.add_disk(&vo_model::NewDisk::cdrom(
        Some("/isos/arch.iso"),
        vo_model::DiskBus::Sata,
    ));
    d.set_install_media(Some("sda"));
    let h = fake().with_domain(&d.to_xml(), PowerState::ShutOff);
    let (w, rx) = spawn(h.clone());
    next(&rx);
    next(&rx);
    w.send(HostCommand::FinishInstall("fresh".into()));
    let HostEvent::Xml { name, xml } = next(&rx) else {
        panic!("expected the new definition")
    };
    assert_eq!(name, "fresh");
    let d = vo_model::Domain::parse(&xml).unwrap();
    assert_eq!(d.disks()[0].source, None, "ejected");
    assert_eq!(d.install_media(), None);
    // A second time there's nothing to do and nothing is said.
    w.send(HostCommand::FinishInstall("fresh".into()));
    w.send(HostCommand::FetchXml("fresh".into()));
    assert!(
        matches!(next(&rx), HostEvent::Xml { .. }),
        "only the fetch answers"
    );
    assert!(
        rx.recv_timeout(std::time::Duration::from_millis(100))
            .is_err()
    );
}

#[test]
fn a_new_disk_starts_or_makes_its_pool_first() {
    let fake = FakeHypervisor::new("qemu:///system")
        .with_domain(ARCH_BIOS, PowerState::ShutOff)
        .with_inactive_pool("default", "/var/lib/libvirt/images");
    let shared = std::sync::Arc::new(std::sync::Mutex::new(fake));
    let probe = shared.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let w = HostWorker::spawn(
        move || Ok(Box::new(Proxy(shared.clone())) as Box<dyn Hypervisor>),
        None,
        move |ev| {
            let _ = tx.send(ev);
        },
    );
    next(&rx);
    next(&rx);
    let vol = |pool: &str, dir: &str| vo_core::host::NewVolume {
        pool: pool.into(),
        name: "arch-gpu-1.qcow2".into(),
        capacity: 40 << 30,
        format: "qcow2".into(),
        source: None,
        pool_dir: Some(dir.into()),
    };
    // Defined but stopped: started.
    w.send(HostCommand::Define {
        xml: ARCH_BIOS.into(),
        snapshot_first: None,
        volumes: vec![vol("default", "/var/lib/libvirt/images")],
    });
    assert!(matches!(next(&rx), HostEvent::Xml { .. }));
    let pools = probe.lock().unwrap().storage_pools().unwrap();
    assert!(pools.iter().any(|p| p.name == "default" && p.active));
    // Missing: made where the wizard said.
    w.send(HostCommand::Define {
        xml: ARCH_BIOS.into(),
        snapshot_first: None,
        volumes: vec![vol("vms", "/srv/vms")],
    });
    assert!(matches!(next(&rx), HostEvent::Xml { .. }));
    let pools = probe.lock().unwrap().storage_pools().unwrap();
    assert!(
        pools
            .iter()
            .any(|p| p.name == "vms" && p.active && p.path.as_deref() == Some("/srv/vms"))
    );
}

#[test]
fn a_running_vm_is_not_exported_and_says_why() {
    let (w, rx) = spawn(fake());
    next(&rx);
    next(&rx);
    let dest = std::env::temp_dir().join(format!("vo-worker-export-{}.ova", std::process::id()));
    w.send(HostCommand::Export {
        name: "win11-dev".into(),
        dest: dest.to_string_lossy().into_owned(),
    });
    let HostEvent::Failed {
        name,
        action,
        error,
    } = next(&rx)
    else {
        panic!("expected a failure")
    };
    assert_eq!((name.as_str(), action), ("win11-dev", "export"));
    assert!(error.contains("Shut it down first"), "{error}");
    assert!(!dest.exists());
}

#[test]
fn an_export_reports_each_step_as_it_goes() {
    // The disk is in no pool on this (remote-looking) host, so the
    // download fails after the first step is reported.
    let h =
        FakeHypervisor::new("qemu+ssh://nas/system").with_domain(ARCH_BIOS, PowerState::ShutOff);
    let (w, rx) = spawn(h);
    next(&rx);
    next(&rx);
    let dest = std::env::temp_dir().join(format!("vo-worker-export2-{}.ova", std::process::id()));
    w.send(HostCommand::Export {
        name: "arch-gpu".into(),
        dest: dest.to_string_lossy().into_owned(),
    });
    assert_eq!(
        next(&rx),
        HostEvent::Exporting {
            name: "arch-gpu".into(),
            status: "Exporting arch-gpu: disk 1 of 1…".into()
        }
    );
    let HostEvent::Failed { action, error, .. } = next(&rx) else {
        panic!("expected a failure")
    };
    assert_eq!(action, "export");
    assert!(error.contains("arch-gpu.qcow2"), "{error}");
    assert!(!dest.exists());
}

#[test]
fn a_vm_is_saved_to_a_folder_and_opened_again() {
    let dir = std::env::temp_dir().join(format!("vo-worker-save-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // The images aren't on this computer, so they come through libvirt.
    let xml = ARCH_BIOS.replace("/var/lib/libvirt/images", "/vo-none/images");
    let h = FakeHypervisor::new("qemu:///system")
        .with_pool("default", "/vo-none/images", 100 << 30)
        .with_volume("default", "arch-gpu.qcow2", "qcow2", 1 << 30, 1 << 20)
        .with_domain(&xml, PowerState::ShutOff);
    let (w, rx) = spawn(h);
    next(&rx);
    next(&rx);
    w.send(HostCommand::SaveToFolder {
        name: "arch-gpu".into(),
        parent: dir.to_string_lossy().into_owned(),
    });
    assert_eq!(
        next(&rx),
        HostEvent::Copying {
            status: "Saving arch-gpu: disk 1 of 1…".into()
        }
    );
    let folder = dir.join("arch-gpu");
    let HostEvent::Saved {
        name, folder: f, ..
    } = next(&rx)
    else {
        panic!("expected Saved")
    };
    assert_eq!(
        (name.as_str(), f.as_str()),
        ("arch-gpu", folder.to_str().unwrap())
    );
    w.send(HostCommand::OpenSaved(
        folder.join("arch-gpu.xml").to_string_lossy().into_owned(),
    ));
    assert_eq!(
        next(&rx),
        HostEvent::Copying {
            status: "Opening arch-gpu-2: disk 1 of 1…".into()
        }
    );
    let HostEvent::Opened { name, .. } = next(&rx) else {
        panic!("expected Opened")
    };
    assert_eq!(name, "arch-gpu-2");
    let HostEvent::Domains(vms) = next(&rx) else {
        panic!("the library hears of it")
    };
    assert!(vms.iter().any(|v| v.name == "arch-gpu-2"));
    std::fs::remove_dir_all(&dir).ok();
    w.send(HostCommand::OpenSaved("/gone/web.xml".into()));
    let HostEvent::Failed { name, action, .. } = next(&rx) else {
        panic!("expected a failure")
    };
    assert_eq!((name.as_str(), action), ("web", "open the saved VM"));
}

#[test]
fn an_unreachable_host_is_tried_again_less_and_less_often() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let up = Arc::new(AtomicBool::new(true));
    let attempts = Arc::new(AtomicUsize::new(0));
    let (tx, rx) = mpsc::channel();
    let (line, tries) = (up.clone(), attempts.clone());
    let w = HostWorker::spawn(
        move || {
            tries.fetch_add(1, Ordering::SeqCst);
            if line.load(Ordering::SeqCst) {
                Ok(Box::new(fake().with_line(line.clone())) as Box<dyn Hypervisor>)
            } else {
                Err(HypervisorError::Libvirt(
                    "Cannot recv data: Connection reset".into(),
                ))
            }
        },
        Some(Duration::from_millis(10)),
        move |ev| {
            let _ = tx.send(ev);
        },
    );
    assert_eq!(next(&rx), HostEvent::Connected);
    assert!(matches!(next(&rx), HostEvent::Domains(_)));
    // The line goes down: the next look at the host notices (libvirt's
    // close callback asks for one).
    up.store(false, Ordering::SeqCst);
    w.send(HostCommand::Refresh);
    assert!(matches!(next(&rx), HostEvent::Disconnected(_)));
    attempts.store(0, Ordering::SeqCst);
    // Polled every 10 ms, but an unreachable host isn't hammered: after a
    // failed try it waits a second, then longer.
    std::thread::sleep(Duration::from_millis(1600));
    let tried = attempts.load(Ordering::SeqCst);
    assert!((1..=2).contains(&tried), "tried {tried} times in 1.6 s");
    // Asking to reconnect tries at once, whatever the wait.
    up.store(true, Ordering::SeqCst);
    while rx.try_recv().is_ok() {}
    w.send(HostCommand::Refresh);
    assert_eq!(next(&rx), HostEvent::Connected);
    assert!(matches!(next(&rx), HostEvent::Domains(_)));
}

#[test]
fn a_lost_host_reconnects_by_itself_when_it_comes_back() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let up = Arc::new(AtomicBool::new(true));
    let (tx, rx) = mpsc::channel();
    let line = up.clone();
    let w = HostWorker::spawn(
        move || {
            if line.load(Ordering::SeqCst) {
                Ok(Box::new(fake().with_line(line.clone())) as Box<dyn Hypervisor>)
            } else {
                Err(HypervisorError::Libvirt("No route to host".into()))
            }
        },
        Some(Duration::from_millis(10)),
        move |ev| {
            let _ = tx.send(ev);
        },
    );
    assert_eq!(next(&rx), HostEvent::Connected);
    assert!(matches!(next(&rx), HostEvent::Domains(_)));
    up.store(false, Ordering::SeqCst);
    w.send(HostCommand::Refresh);
    assert!(matches!(next(&rx), HostEvent::Disconnected(_)));
    up.store(true, Ordering::SeqCst);
    // No one asks: the worker's own tries find it again.
    loop {
        match next(&rx) {
            HostEvent::Connected => break,
            HostEvent::Disconnected(_) => {}
            other => panic!("unexpected {other:?}"),
        }
    }
    assert!(matches!(next(&rx), HostEvent::Domains(_)));
}

/// A running VM with one NAT adapter that libvirt gave a MAC address.
const NIC_VM: &str = "<domain type='kvm'><name>web</name><memory unit='KiB'>1048576</memory>\
<vcpu>1</vcpu><os><type arch='x86_64' machine='q35'>hvm</type></os><devices>\
<interface type='network'><mac address='52:54:00:12:34:56'/><source network='default'/>\
<model type='virtio'/></interface></devices></domain>";

fn edit_nic(xml: &str, f: impl FnOnce(&mut vo_model::Interface)) -> String {
    let mut d = vo_model::Domain::parse(xml).unwrap();
    let mut nic = d.interfaces()[0].clone();
    f(&mut nic);
    d.set_interface(0, &nic).unwrap();
    d.to_xml()
}

fn live_nic(h: &FakeHypervisor) -> vo_model::Interface {
    let xml = h.live_xml("web").expect("web runs");
    vo_model::Domain::parse(&xml).unwrap().interfaces()[0].clone()
}

#[test]
fn saving_a_running_vms_network_change_changes_the_running_vm() {
    let h = FakeHypervisor::new("qemu:///system").with_domain(NIC_VM, PowerState::Running);
    let (w, rx) = spawn(h.clone());
    next(&rx);
    next(&rx);
    let bridged = edit_nic(NIC_VM, |n| {
        n.source = vo_model::NetSource::Bridge("br0".into());
        n.link_up = false;
    });
    w.send(HostCommand::define(bridged.clone()));
    assert!(matches!(next(&rx), HostEvent::Xml { .. }));
    let nic = live_nic(&h);
    assert_eq!(nic.source, vo_model::NetSource::Bridge("br0".into()));
    assert!(!nic.link_up, "disconnected now, not at the next power on");

    // libvirt can't change a running adapter's model: the change is saved
    // and the user is told it waits for the next power on.
    w.send(HostCommand::define(edit_nic(&bridged, |n| {
        n.model = Some("e1000e".into())
    })));
    let HostEvent::Xml { xml, .. } = next(&rx) else {
        panic!("expected the stored XML")
    };
    assert_eq!(
        vo_model::Domain::parse(&xml).unwrap().interfaces()[0]
            .model
            .as_deref(),
        Some("e1000e")
    );
    let HostEvent::Failed { action, error, .. } = next(&rx) else {
        panic!("expected the refusal")
    };
    assert_eq!(action, vo_core::host::CHANGE_RUNNING_VM);
    assert!(error.contains("next power on"), "{error}");
    assert_eq!(live_nic(&h).model.as_deref(), Some("virtio"));

    // With that model waiting for the next power on, connecting the adapter
    // again sends only that, so libvirt takes it.
    w.send(HostCommand::define(edit_nic(&xml, |n| n.link_up = true)));
    assert!(matches!(next(&rx), HostEvent::Xml { .. }));
    assert!(
        rx.recv_timeout(Duration::from_millis(300)).is_err(),
        "nothing refused"
    );
    let nic = live_nic(&h);
    assert!(nic.link_up);
    assert_eq!(nic.model.as_deref(), Some("virtio"));
}

#[test]
fn saving_a_stopped_vms_network_change_only_saves_it() {
    let h = FakeHypervisor::new("qemu:///system").with_domain(NIC_VM, PowerState::ShutOff);
    let (w, rx) = spawn(h.clone());
    next(&rx);
    next(&rx);
    w.send(HostCommand::define(edit_nic(NIC_VM, |n| {
        n.model = Some("e1000e".into())
    })));
    assert!(matches!(next(&rx), HostEvent::Xml { .. }));
    assert!(h.live_xml("web").is_none());
    assert!(
        rx.recv_timeout(Duration::from_millis(300)).is_err(),
        "nothing to refuse"
    );
}

/// A running VM with a CD/DVD drive on SATA, a VirtIO disk, a SATA disk
/// and one adapter.
const HOT_VM: &str = "<domain type='kvm'><name>web</name>\
<memory unit='KiB'>4194304</memory><currentMemory unit='KiB'>4194304</currentMemory>\
<vcpu>2</vcpu><os><type arch='x86_64' machine='q35'>hvm</type></os><devices>\
<disk type='file' device='cdrom'><driver name='qemu' type='raw'/>\
<source file='/isos/a.iso'/><target dev='sda' bus='sata'/><readonly/></disk>\
<disk type='file' device='disk'><driver name='qemu' type='qcow2'/>\
<source file='/images/b.qcow2'/><target dev='vdb' bus='virtio'/></disk>\
<disk type='file' device='disk'><driver name='qemu' type='qcow2'/>\
<source file='/images/c.qcow2'/><target dev='sdc' bus='sata'/></disk>\
<interface type='network'><mac address='52:54:00:12:34:56'/><source network='default'/>\
<model type='virtio'/></interface></devices></domain>";

fn live_domain(h: &FakeHypervisor) -> vo_model::Domain {
    vo_model::Domain::parse(&h.live_xml("web").expect("web runs")).unwrap()
}

#[test]
fn saving_a_running_vms_hotpluggable_changes_changes_the_running_vm() {
    let h = FakeHypervisor::new("qemu:///system").with_domain(HOT_VM, PowerState::Running);
    let (w, rx) = spawn(h.clone());
    next(&rx);
    next(&rx);
    let mut d = vo_model::Domain::parse(HOT_VM).unwrap();
    d.set_media("sda", Some("/isos/b.iso")).unwrap();
    d.remove_disk("vdb").unwrap();
    d.add_device_xml(
        "<disk type='file' device='disk'><driver name='qemu' type='qcow2'/>\
         <source file='/images/d.qcow2'/><target dev='vdd' bus='virtio'/></disk>",
    );
    d.add_usb_hostdev(0x046d, 0xc52b);
    // libvirt gives an adapter added in Settings its MAC address.
    d.add_device_xml(
        "<interface type='network'><mac address='52:54:00:ab:cd:ef'/>\
         <source network='default'/><model type='virtio'/></interface>",
    );
    d.set_memory_kib(2 * 1024 * 1024);
    w.send(HostCommand::define(d.to_xml()));
    assert!(matches!(next(&rx), HostEvent::Xml { .. }));
    assert!(
        rx.recv_timeout(Duration::from_millis(300)).is_err(),
        "nothing refused"
    );
    let live = live_domain(&h);
    let disks = live.disks();
    let cd = disks.iter().find(|d| d.target == "sda").unwrap();
    assert_eq!(
        cd.source.as_deref(),
        Some("/isos/b.iso"),
        "media swapped now"
    );
    assert!(
        !disks.iter().any(|d| d.target == "vdb"),
        "VirtIO disk unplugged"
    );
    assert!(
        disks.iter().any(|d| d.target == "vdd"),
        "VirtIO disk plugged in"
    );
    assert_eq!(live.usb_hostdevs(), vec![(0x046d, 0xc52b)]);
    assert_eq!(live.interfaces().len(), 2, "adapter plugged in");
    assert_eq!(live.current_memory_kib(), 2 * 1024 * 1024, "ballooned down");
    assert_eq!(live.memory_kib(), 4 * 1024 * 1024, "started with 4 GiB");

    // Past what it started with, memory waits for the next power on
    // without a fuss. QEMU can't unplug a SATA disk: that's refused,
    // saved, and said.
    d.set_memory_kib(8 * 1024 * 1024);
    d.remove_disk("sdc").unwrap();
    d.remove_usb_hostdev(0x046d, 0xc52b);
    let nic = d.interfaces().len() - 1;
    d.remove_interface(nic).unwrap();
    w.send(HostCommand::define(d.to_xml()));
    assert!(matches!(next(&rx), HostEvent::Xml { .. }));
    let HostEvent::Failed { action, error, .. } = next(&rx) else {
        panic!("expected the refusal")
    };
    assert_eq!(action, vo_core::host::CHANGE_RUNNING_VM);
    assert!(error.starts_with("disk sdc:"), "{error}");
    assert!(error.contains("next power on"), "{error}");
    assert!(!error.contains("memory"), "{error}");
    let live = live_domain(&h);
    assert!(live.disks().iter().any(|d| d.target == "sdc"));
    assert_eq!(live.current_memory_kib(), 2 * 1024 * 1024);
    assert!(live.usb_hostdevs().is_empty(), "USB device unplugged");
    assert_eq!(live.interfaces().len(), 1, "adapter unplugged");

    // Moving the VirtIO disk to SATA renames it: it stays plugged in as
    // it is, and moves at the next power on.
    d.set_disk_bus("vdd", vo_model::DiskBus::Sata).unwrap();
    w.send(HostCommand::define(d.to_xml()));
    assert!(matches!(next(&rx), HostEvent::Xml { .. }));
    assert!(
        rx.recv_timeout(Duration::from_millis(300)).is_err(),
        "nothing tried"
    );
    let live = live_domain(&h);
    assert!(live.disks().iter().any(|d| d.target == "vdd"));
    assert_eq!(live.disks().len(), 3);

    // 8 GiB is saved but it started with 4: 6 is less than was saved, so
    // Settings showed it as taken at once. It can't be, and that's said.
    d.set_memory_kib(6 * 1024 * 1024);
    w.send(HostCommand::define(d.to_xml()));
    assert!(matches!(next(&rx), HostEvent::Xml { .. }));
    let HostEvent::Failed { error, .. } = next(&rx) else {
        panic!("expected the refusal")
    };
    assert!(
        error.contains("memory: the running VM started with 4096 MiB"),
        "{error}"
    );
}
