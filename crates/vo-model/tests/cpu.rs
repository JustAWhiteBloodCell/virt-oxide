//! vCPU count and topology: libvirt refuses a definition whose
//! sockets × dies × clusters × cores × threads isn't the vCPU count
//! ("CPU topology doesn't match maximum vcpu count").

use vo_model::{Domain, Topology};

/// A VM made outside virt-oxide, with a topology of its own.
const MADE_ELSEWHERE: &str = "<domain type='kvm'>
  <name>vm-made-elsewhere</name>
  <memory unit='KiB'>8388608</memory>
  <vcpu placement='static' current='6'>8</vcpu>
  <cputune>
    <vcpupin vcpu='0' cpuset='0'/>
    <vcpupin vcpu='7' cpuset='7'/>
  </cputune>
  <os><type arch='x86_64' machine='pc-q35-10.1'>hvm</type></os>
  <cpu mode='host-passthrough' check='none' migratable='on'>
    <topology sockets='1' dies='1' clusters='1' cores='4' threads='2'/>
  </cpu>
</domain>";

const NO_TOPOLOGY: &str = "<domain type='kvm'>
  <name>plain</name>
  <memory unit='KiB'>2097152</memory>
  <vcpu placement='static'>2</vcpu>
  <os><type arch='x86_64' machine='pc-q35-10.1'>hvm</type></os>
  <cpu mode='host-passthrough'/>
</domain>";

fn agrees(d: &Domain) {
    let t = d.topology().expect("a topology");
    assert_eq!(t.total(), d.vcpus() as u64, "{}", d.to_xml());
}

#[test]
fn the_topology_is_read() {
    let d = Domain::parse(MADE_ELSEWHERE).unwrap();
    assert_eq!(
        d.topology(),
        Some(Topology {
            sockets: 1,
            dies: 1,
            clusters: 1,
            cores: 4,
            threads: 2
        })
    );
    assert_eq!(Domain::parse(NO_TOPOLOGY).unwrap().topology(), None);
}

#[test]
fn changing_only_the_vcpu_count_keeps_the_topology_matching_it() {
    let mut d = Domain::parse(MADE_ELSEWHERE).unwrap();
    d.set_vcpus(12);
    assert_eq!(d.vcpus(), 12);
    let t = d.topology().unwrap();
    // Threads per core stay; the cores per processor make up the rest.
    assert_eq!((t.sockets, t.cores, t.threads), (1, 6, 2));
    agrees(&d);
}

#[test]
fn a_count_the_threads_dont_divide_drops_to_one_thread_per_core() {
    let mut d = Domain::parse(MADE_ELSEWHERE).unwrap();
    d.set_vcpus(5);
    let t = d.topology().unwrap();
    assert_eq!((t.sockets, t.cores, t.threads), (1, 5, 1));
    agrees(&d);
}

#[test]
fn several_sockets_are_kept_when_the_count_still_divides() {
    let t = Topology {
        sockets: 2,
        dies: 1,
        clusters: 1,
        cores: 2,
        threads: 2,
    };
    assert_eq!(t.fit(16).cores, 4);
    assert_eq!(t.fit(16).sockets, 2);
    let odd = t.fit(6);
    assert_eq!((odd.sockets, odd.cores, odd.threads), (1, 3, 2));
}

#[test]
fn setting_a_topology_sets_the_vcpu_count_to_its_total() {
    let mut d = Domain::parse(NO_TOPOLOGY).unwrap();
    d.set_topology(Topology {
        sockets: 2,
        dies: 1,
        clusters: 1,
        cores: 3,
        threads: 2,
    });
    assert_eq!(d.vcpus(), 12);
    agrees(&d);
    let xml = d.to_xml();
    assert!(xml.contains("sockets=\"2\""), "{xml}");
    // Dies and clusters aren't written where the VM didn't have them.
    assert!(!xml.contains("dies="), "{xml}");
    // The CPU mode is kept.
    assert!(xml.contains("host-passthrough"), "{xml}");
}

#[test]
fn a_vm_without_a_topology_gets_none_from_a_new_count() {
    let mut d = Domain::parse(NO_TOPOLOGY).unwrap();
    d.set_vcpus(6);
    assert_eq!(d.vcpus(), 6);
    assert_eq!(d.topology(), None);
}

#[test]
fn fewer_vcpus_lower_current_and_drop_pins_on_vcpus_that_are_gone() {
    let mut d = Domain::parse(MADE_ELSEWHERE).unwrap();
    d.set_vcpus(4);
    let xml = d.to_xml();
    assert!(!xml.contains("current="), "{xml}");
    assert!(xml.contains("vcpu=\"0\""), "{xml}");
    assert!(!xml.contains("vcpu=\"7\""), "{xml}");
    assert!(xml.contains("placement=\"static\""), "{xml}");
    agrees(&d);
}

#[test]
fn more_vcpus_keep_how_many_are_online() {
    let mut d = Domain::parse(MADE_ELSEWHERE).unwrap();
    d.set_vcpus(16);
    assert!(d.to_xml().contains("current=\"6\""));
    agrees(&d);
}

#[test]
fn the_topology_reads_as_processors_cores_and_threads() {
    let t = Topology {
        sockets: 1,
        dies: 1,
        clusters: 1,
        cores: 6,
        threads: 2,
    };
    assert_eq!(t.to_string(), "1 processor × 6 cores × 2 threads");
}

#[test]
fn migratable_on_comes_off_a_host_passthrough_cpu() {
    let mut d = Domain::parse(MADE_ELSEWHERE).unwrap();
    assert!(d.drop_passthrough_migratable());
    let xml = d.to_xml();
    assert!(!xml.contains("migratable"), "{xml}");
    assert!(xml.contains("host-passthrough"), "{xml}");
    assert!(d.topology().is_some(), "the rest of <cpu> stays");
    assert!(!d.drop_passthrough_migratable(), "nothing left to drop");

    // `off` is taken everywhere, so it stays.
    let off = MADE_ELSEWHERE.replace("migratable='on'", "migratable='off'");
    let mut d = Domain::parse(&off).unwrap();
    assert!(!d.drop_passthrough_migratable());
    assert!(d.to_xml().contains("migratable"));
}
