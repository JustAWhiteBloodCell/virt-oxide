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
    w.send(HostCommand::PowerOff("test".into()));
    assert_eq!(
        next(&rx),
        HostEvent::Domains(vec![vm("test", PowerState::ShutOff, false)])
    );
}
