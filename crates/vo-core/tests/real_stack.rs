//! The real stack: libvirtd running QEMU, not the fakes. Each test defines
//! what the app would define and drives what the app would drive, and
//! libvirt and QEMU say whether it works.
//!
//! They run when `VO_REAL_LIBVIRT` names a libvirt URI (CI's `real-stack`
//! job sets `qemu:///system`); without it they pass without doing
//! anything. Every VM they make is called `vo-real-*` and is removed
//! afterwards, even when the test fails.

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use vo_core::console::{Console, ConsoleEvent};
use vo_core::firmware::FirmwareCaps;
use vo_core::new_vm::NewVm;
use vo_core::osinfo::OsDb;
use vo_libvirt::{Hypervisor, LibvirtHypervisor};
use vo_model::PowerState;
use vo_model::{DiskBus, Domain, Firmware};

fn hypervisor() -> Option<LibvirtHypervisor> {
    let uri = std::env::var("VO_REAL_LIBVIRT").ok()?;
    Some(LibvirtHypervisor::open(&uri).expect("VO_REAL_LIBVIRT connects"))
}

macro_rules! real_or_skip {
    () => {
        match hypervisor() {
            Some(hv) => hv,
            None => {
                eprintln!("VO_REAL_LIBVIRT unset: skipped");
                return;
            }
        }
    };
}

/// Removes a test VM however the test ends.
struct Cleanup<'a>(&'a mut LibvirtHypervisor, Vec<String>);

impl Cleanup<'_> {
    fn define(&mut self, xml: &str) -> Result<(), String> {
        let name = Domain::parse(xml).expect("parses").name().to_owned();
        if !self.1.contains(&name) {
            self.1.push(name);
        }
        self.0.define_xml(xml).map_err(|e| e.to_string())
    }
}

impl Drop for Cleanup<'_> {
    fn drop(&mut self) {
        for name in &self.1 {
            let _ = self.0.destroy(name);
            let _ = self.0.undefine(name);
        }
    }
}

fn caps(hv: &LibvirtHypervisor) -> FirmwareCaps {
    let xml = hv.domain_capabilities().expect("domain capabilities");
    FirmwareCaps::from_domcaps_xml(&xml).expect("domain capabilities parse")
}

fn fixtures() -> OsDb {
    OsDb::load_dir(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/osinfo"))
        .expect("fixtures")
}

/// What the New VM wizard makes, for each kind of guest it has special
/// cases for, is a definition libvirt takes, and libvirt keeps what
/// matters: the machine type and the disk bus.
#[test]
fn libvirt_accepts_every_kind_of_new_vm() {
    let mut hv = real_or_skip!();
    let caps = caps(&hv);
    let db = fixtures();
    let disk = std::env::temp_dir().join("vo-real-disk.qcow2");
    std::fs::write(&disk, b"").unwrap();
    let mut c = Cleanup(&mut hv, Vec::new());
    for (id, machine, bus) in [
        ("fedora41", "q35", DiskBus::Virtio),
        ("haikur1beta4", "q35", DiskBus::Sata),
        ("netbsd10.0", "q35", DiskBus::Sata),
        ("winxp", "i440fx", DiskBus::Ide),
        ("win98", "i440fx", DiskBus::Ide),
    ] {
        let mut vm = NewVm::new(&db.profile(id).unwrap(), &caps, &[]);
        vm.name = format!("vo-real-{id}");
        vm.firmware = Firmware::Bios;
        vm.tpm = false;
        vm.existing_disk = Some(disk.to_string_lossy().into_owned());
        vm.iso = Some("/nonexistent/installer.iso".into());
        let xml = vm.to_xml();
        c.define(&xml)
            .unwrap_or_else(|e| panic!("{id}: libvirt refused it: {e}\n{xml}"));
        let kept = Domain::parse(&c.0.domain_xml(&vm.name).unwrap()).unwrap();
        assert!(
            kept.machine().is_some_and(|m| m.contains(machine)),
            "{id}: machine {:?}",
            kept.machine()
        );
        assert_eq!(kept.disks()[0].bus, bus, "{id}");
    }
}

/// UEFI as New VM asks for it gets firmware that keeps its variables, not
/// a build for confidential VMs, whichever the host lists first.
#[test]
fn libvirt_gives_a_new_uefi_vm_ordinary_firmware() {
    let mut hv = real_or_skip!();
    let caps = caps(&hv);
    let ty = domain_type(&hv);
    let mut c = Cleanup(&mut hv, Vec::new());
    for (name, secure_boot) in [("vo-real-uefi", false), ("vo-real-uefi-sb", true)] {
        if !caps.uefi || (secure_boot && !caps.secure_boot) {
            eprintln!("{name}: the host has no such firmware");
            continue;
        }
        let mut d = Domain::parse(&format!(
            "<domain type='{ty}'><name>{name}</name><memory unit='MiB'>128</memory>\
             <os><type arch='x86_64' machine='q35'>hvm</type></os>\
             <features><acpi/></features><devices/></domain>"
        ))
        .unwrap();
        d.set_firmware(Firmware::Uefi { secure_boot });
        c.define(&d.to_xml())
            .unwrap_or_else(|e| panic!("{name}: libvirt refused it: {e}\n{}", d.to_xml()));
        let xml = c.0.domain_xml(name).unwrap();
        let kept = Domain::parse(&xml).unwrap();
        assert!(!kept.has_confidential_firmware(), "{xml}");
        assert!(xml.contains("type='pflash'"), "{xml}");
        assert!(kept.nvram_file().is_some(), "{xml}");
    }
}

/// DOS and Windows 9x as the wizard makes them (emulated, a Pentium-class
/// CPU, Sound Blaster, PC speaker, Cirrus, PCnet or NE2000, a floppy
/// drive, no ACPI before 98) start on the real QEMU: defining alone
/// doesn't prove QEMU has the devices. So do the Advanced choices: a
/// 32-bit PC (qemu-system-i386) and KVM, where the host has it.
#[test]
fn dos_and_windows_9x_start_as_period_pcs() {
    let mut hv = real_or_skip!();
    let caps = caps(&hv);
    let db = OsDb::builtin();
    let disk = std::env::temp_dir().join("vo-real-retro.img");
    std::fs::write(&disk, vec![0u8; 1 << 20]).unwrap();
    let mut c = Cleanup(&mut hv, Vec::new());
    let mut cases: Vec<(&str, &str, Option<bool>)> = vec![
        ("msdos6.22", "x86_64", None),
        ("win3.1", "x86_64", None),
        ("win95", "x86_64", None),
        ("win98", "x86_64", None),
        ("winme", "i686", None),
        ("win95", "i686", None),
    ];
    if caps.kvm {
        cases.push(("win98", "x86_64", Some(true)));
    }
    for (i, (id, arch, kvm)) in cases.into_iter().enumerate() {
        let mut vm = NewVm::new(&db.profile(id).unwrap(), &caps, &[]);
        vm.name = format!("vo-real-retro-{i}-{id}");
        vm.existing_disk = Some(disk.to_string_lossy().into_owned());
        vm.arch = arch.into();
        if let Some(k) = kvm {
            vm.set_kvm(k);
        }
        vm.network = Some(vo_model::NetSource::User);
        let xml = vm.to_xml();
        c.define(&xml)
            .unwrap_or_else(|e| panic!("{id}: libvirt refused it: {e}\n{xml}"));
        let kept = c.0.domain_xml(&vm.name).unwrap();
        let cpu = vm.cpu_model.clone().unwrap();
        assert!(kept.contains(&format!(">{cpu}</model>")), "{id}: {kept}");
        assert!(kept.contains(&format!("arch='{arch}'")), "{id}: {kept}");
        assert!(kept.contains("<sound model='sb16'"), "{id}");
        c.0.start(&vm.name)
            .unwrap_or_else(|e| panic!("{id} ({arch}): QEMU didn't start it: {e}\n{xml}"));
        assert_eq!(c.0.state(&vm.name).unwrap(), PowerState::Running, "{id}");
        let _ = c.0.destroy(&vm.name);
    }
}

/// A VM made with SPICE OpenGL (as virt-manager does), switched to
/// off-screen 3D for the console, is one libvirt takes.
#[test]
fn libvirt_accepts_a_spice_gl_vm_switched_to_off_screen_3d() {
    let mut hv = real_or_skip!();
    let xml = "<domain type='qemu'><name>vo-real-gl</name><memory unit='MiB'>64</memory>\
        <os><type arch='x86_64' machine='q35'>hvm</type></os><devices>\
        <graphics type='spice'><listen type='none'/><gl enable='yes'/></graphics>\
        <video><model type='virtio'><acceleration accel3d='yes'/></model></video>\
        </devices></domain>";
    let mut c = Cleanup(&mut hv, Vec::new());
    c.define(xml).expect("the starting point is valid");
    let mut d = Domain::parse(&c.0.domain_xml("vo-real-gl").unwrap()).unwrap();
    assert!(d.spice_gl());
    d.render_gl_off_screen();
    c.define(&d.to_xml())
        .unwrap_or_else(|e| panic!("libvirt refused off-screen 3D: {e}"));
    let back = Domain::parse(&c.0.domain_xml("vo-real-gl").unwrap()).unwrap();
    assert!(!back.spice_gl());
    assert!(back.displays().iter().any(|k| k == "egl-headless"));
}

/// The SPICE OpenGL switch in VM Settings, on and back off, gives XML
/// libvirt takes: SPICE on a local socket with OpenGL, then a port again
/// with egl-headless.
#[test]
fn libvirt_accepts_spice_opengl_switched_on_and_off_in_settings() {
    let mut hv = real_or_skip!();
    let xml = "<domain type='qemu'><name>vo-real-spicegl</name><memory unit='MiB'>64</memory>\
        <os><type arch='x86_64' machine='q35'>hvm</type></os><devices>\
        <graphics type='spice' port='-1' autoport='yes'><listen type='address' address='127.0.0.1'/></graphics>\
        <video><model type='virtio'/></video>\
        </devices></domain>";
    let mut c = Cleanup(&mut hv, Vec::new());
    c.define(xml).expect("the starting point is valid");
    let mut d = Domain::parse(&c.0.domain_xml("vo-real-spicegl").unwrap()).unwrap();
    d.set_display3d(&vo_model::Display3d {
        accel: vo_model::Accel::Virgl,
        render_node: None,
    });
    assert!(d.set_spice_gl(true));
    c.define(&d.to_xml())
        .unwrap_or_else(|e| panic!("libvirt refused SPICE OpenGL: {e}\n{}", d.to_xml()));
    let mut back = Domain::parse(&c.0.domain_xml("vo-real-spicegl").unwrap()).unwrap();
    assert!(back.spice_gl());
    assert!(!back.displays().iter().any(|k| k == "egl-headless"));
    assert!(back.set_spice_gl(false));
    c.define(&back.to_xml())
        .unwrap_or_else(|e| panic!("libvirt refused switching it off: {e}"));
    let off = Domain::parse(&c.0.domain_xml("vo-real-spicegl").unwrap()).unwrap();
    assert!(!off.spice_gl());
    assert!(off.displays().iter().any(|k| k == "egl-headless"));
}

/// Will moved a disk from virtio to SATA next to a SATA CD and libvirt
/// refused the save ("target 'sda' duplicated"). The real libvirt takes it.
#[test]
fn libvirt_accepts_a_disk_moved_to_the_cds_bus() {
    let mut hv = real_or_skip!();
    let xml = "<domain type='qemu'><name>vo-real-bus</name><memory unit='MiB'>64</memory>\
        <os><type arch='x86_64' machine='q35'>hvm</type></os><devices>\
        <disk type='file' device='disk'><driver name='qemu' type='raw'/>\
        <source file='/var/lib/libvirt/images/vo-real-bus.img'/><target dev='vda' bus='virtio'/></disk>\
        <disk type='file' device='cdrom'><target dev='sda' bus='sata'/><readonly/></disk>\
        </devices></domain>";
    let mut c = Cleanup(&mut hv, Vec::new());
    c.define(xml).expect("the starting point is valid");
    let mut d = Domain::parse(&c.0.domain_xml("vo-real-bus").unwrap()).unwrap();
    d.set_disk_bus("vda", DiskBus::Sata).unwrap();
    c.define(&d.to_xml())
        .unwrap_or_else(|e| panic!("libvirt refused the bus change: {e}"));
}

/// Will changed the processor count of a VM with a topology and libvirt
/// refused the save ("CPU topology doesn't match maximum vcpu count").
/// The count and topology now change together, and libvirt takes both.
#[test]
fn libvirt_accepts_a_new_processor_count_on_a_vm_with_a_topology() {
    let mut hv = real_or_skip!();
    let xml = "<domain type='qemu'><name>vo-real-topology</name><memory unit='MiB'>64</memory>\
        <vcpu placement='static' current='2'>8</vcpu>\
        <os><type arch='x86_64' machine='q35'>hvm</type></os>\
        <cpu><topology sockets='1' dies='1' cores='4' threads='2'/></cpu></domain>";
    let mut c = Cleanup(&mut hv, Vec::new());
    c.define(xml).expect("the starting point is valid");
    for n in [12, 5, 1] {
        let mut d = Domain::parse(&c.0.domain_xml("vo-real-topology").unwrap()).unwrap();
        d.set_vcpus(n);
        c.define(&d.to_xml())
            .unwrap_or_else(|e| panic!("libvirt refused {n} vCPUs: {e}"));
    }
    let mut d = Domain::parse(&c.0.domain_xml("vo-real-topology").unwrap()).unwrap();
    d.set_topology(vo_model::Topology {
        sockets: 2,
        dies: 1,
        clusters: 1,
        cores: 2,
        threads: 2,
    });
    c.define(&d.to_xml())
        .unwrap_or_else(|e| panic!("libvirt refused a topology from Advanced: {e}"));
    let back = Domain::parse(&c.0.domain_xml("vo-real-topology").unwrap()).unwrap();
    assert_eq!(back.vcpus(), 8);
}

#[test]
fn the_host_says_how_much_memory_it_has_and_typed_memory_is_taken() {
    let mut hv = real_or_skip!();
    let host = hv
        .host_memory_kib()
        .expect("libvirt reports the host's memory");
    assert!(host >= 256 * 1024, "{host} KiB");
    let xml = "<domain type='qemu'><name>vo-real-mem</name><memory unit='MiB'>256</memory>\
        <os><type arch='x86_64' machine='q35'>hvm</type></os><devices/></domain>";
    let mut c = Cleanup(&mut hv, Vec::new());
    c.define(xml).expect("the starting point is valid");
    let mut d = Domain::parse(&c.0.domain_xml("vo-real-mem").unwrap()).unwrap();
    let kib = vo_core::memory::parse_memory("1.5 GB").unwrap();
    d.set_memory_kib(kib);
    c.define(&d.to_xml())
        .unwrap_or_else(|e| panic!("libvirt refused typed memory: {e}"));
    let saved = Domain::parse(&c.0.domain_xml("vo-real-mem").unwrap()).unwrap();
    assert_eq!(saved.memory_kib(), 1536 * 1024);
}

/// libvirt tells us when a device appears on the host. CI has no USB
/// device to plug in, so a tap link stands in: it reaches us through the
/// same node device event a USB device does. (A network's bridge doesn't:
/// libvirt lists no node device for it.) Tap is what VMs' networking uses,
/// so the kernel has it wherever VMs run. Adding the link needs root, so
/// this skips where `sudo -n` can't.
#[test]
fn the_host_says_when_a_device_appears() {
    let mut hv = real_or_skip!();
    let sudo = |args: &[&str]| {
        std::process::Command::new("sudo")
            .arg("-n")
            .args(args)
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    if !sudo(&["true"]) {
        eprintln!("no passwordless sudo: skipped (adding a link needs root)");
        return;
    }
    let (tx, rx) = mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    assert!(
        hv.watch_devices(Box::new(move || {
            let _ = tx.lock().map(|t| t.send(()));
        })),
        "libvirt sends node device events"
    );
    let link = "vorealtap0";
    let _ = sudo(&["ip", "link", "del", link]);
    while rx.try_recv().is_ok() {}
    let added = sudo(&["ip", "tuntap", "add", link, "mode", "tap"]);
    let created = added && rx.recv_timeout(Duration::from_secs(20)).is_ok();
    while rx.try_recv().is_ok() {}
    let removed = sudo(&["ip", "link", "del", link]);
    let deleted = removed && rx.recv_timeout(Duration::from_secs(20)).is_ok();
    assert!(added, "the tap link is added");
    assert!(created, "no event for the new link");
    assert!(removed, "the tap link is removed");
    assert!(deleted, "no event for the link going");
}

/// Starts `xml` and opens its console the way a tab does, and waits for
/// the firmware's first picture.
fn first_frame(c: &mut Cleanup<'_>, xml: &str) -> (Console, mpsc::Receiver<ConsoleEvent>) {
    let name = Domain::parse(xml).unwrap().name().to_owned();
    c.define(xml).expect("defines");
    c.0.start(&name).expect("starts");
    assert_eq!(c.0.state(&name).unwrap(), PowerState::Running);
    let graphics = c.0.open_graphics(&name).expect("console opens");
    let (tx, rx) = mpsc::channel();
    let console = Console::open(graphics, move |e| {
        let _ = tx.send(e);
    });
    let deadline = Instant::now() + Duration::from_secs(90);
    let mut connected = false;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(ConsoleEvent::Connected { width, height, .. }) => {
                assert!(width > 0 && height > 0);
                connected = true;
            }
            Ok(ConsoleEvent::Frame) => {
                if let Some(f) = console.take_frame()
                    && f.bgra.chunks(4).any(|p| p[..3] != [0, 0, 0])
                {
                    break;
                }
            }
            Ok(ConsoleEvent::Closed(e)) => panic!("console closed: {e:?}"),
            Ok(_) => {}
            Err(_) => panic!("no picture within 90 s (connected: {connected})"),
        }
    }
    assert!(connected, "a frame came before Connected");
    (console, rx)
}

fn domain_type(hv: &LibvirtHypervisor) -> &'static str {
    if caps(hv).kvm { "kvm" } else { "qemu" }
}

/// Settings' Display protocol and Video card rows give XML libvirt takes
/// and QEMU starts: a SPICE VM with its agent channel, USB redirection and
/// SPICE audio switched to VNC (those go), and the router's video none
/// given a card, whose console then shows a picture.
#[test]
fn libvirt_starts_a_vm_switched_from_spice_to_vnc_with_a_new_video_card() {
    let mut hv = real_or_skip!();
    let ty = domain_type(&hv);
    let spice = caps(&hv).spice;
    let mut c = Cleanup(&mut hv, Vec::new());
    if spice {
        let xml = format!(
            "<domain type='{ty}'><name>vo-real-proto</name><memory unit='MiB'>128</memory>\
             <os><type arch='x86_64' machine='q35'>hvm</type></os><devices>\
             <controller type='usb' model='qemu-xhci'/>\
             <channel type='spicevmc'><target type='virtio' name='com.redhat.spice.0'/></channel>\
             <redirdev bus='usb' type='spicevmc'/>\
             <graphics type='spice' autoport='yes'><listen type='address' address='127.0.0.1'/>\
             <image compression='off'/></graphics>\
             <sound model='ich9'/><audio id='1' type='spice'/>\
             <video><model type='qxl'/></video></devices></domain>"
        );
        c.define(&xml).expect("the starting point is valid");
        let mut d = Domain::parse(&c.0.domain_xml("vo-real-proto").unwrap()).unwrap();
        d.set_display_protocol("vnc");
        d.set_video_model("vga");
        c.define(&d.to_xml())
            .unwrap_or_else(|e| panic!("libvirt refused VNC: {e}\n{}", d.to_xml()));
        c.0.start("vo-real-proto")
            .unwrap_or_else(|e| panic!("QEMU refused VNC: {e}"));
        let back = Domain::parse(&c.0.domain_xml("vo-real-proto").unwrap()).unwrap();
        assert_eq!(back.display_protocol().as_deref(), Some("vnc"));
        let _ = c.0.destroy("vo-real-proto");
    }
    // The router: SPICE (or VNC where QEMU has no SPICE) with video none.
    let kind = if spice { "spice" } else { "vnc" };
    let xml = format!(
        "<domain type='{ty}'><name>vo-real-novideo</name><memory unit='MiB'>128</memory>\
         <os><type arch='x86_64' machine='q35'>hvm</type></os><devices>\
         <graphics type='{kind}'><listen type='none'/></graphics>\
         <video><model type='none'/></video></devices></domain>"
    );
    c.define(&xml).expect("the router's shape is valid");
    c.0.start("vo-real-novideo")
        .expect("starts with no video card");
    assert!(matches!(
        c.0.open_graphics("vo-real-novideo"),
        Err(vo_libvirt::HypervisorError::NoVideo(_))
    ));
    let _ = c.0.destroy("vo-real-novideo");
    let mut d = Domain::parse(&c.0.domain_xml("vo-real-novideo").unwrap()).unwrap();
    d.set_video_model("virtio");
    let (_console, _rx) = first_frame(&mut c, &d.to_xml());
}

/// A VNC console shows the firmware, and QEMU offers extended key events,
/// so keys go as scancodes and the guest's keymap can't turn `|` into `\`.
#[test]
fn a_vnc_console_shows_the_guest_and_sends_scancodes() {
    let mut hv = real_or_skip!();
    let ty = domain_type(&hv);
    let xml = format!(
        "<domain type='{ty}'><name>vo-real-vnc</name><memory unit='MiB'>128</memory>\
         <os><type arch='x86_64' machine='q35'>hvm</type></os><devices>\
         <graphics type='vnc' autoport='yes'><listen type='address' address='127.0.0.1'/></graphics>\
         <video><model type='vga'/></video></devices></domain>"
    );
    let mut c = Cleanup(&mut hv, Vec::new());
    let (console, _rx) = first_frame(&mut c, &xml);
    assert!(console.sends_scancodes(), "QEMU offers extended key events");
    // Typing doesn't break the session.
    for keysym in [0x7c, 0x5c, 0xff08] {
        console.key(true, keysym);
        console.key(false, keysym);
    }
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(c.0.state("vo-real-vnc").unwrap(), PowerState::Running);
}

/// QEMU takes SetDesktopSize on a VNC display with a virtio-gpu card: it
/// sends its screen layout, and forwards a size the console asks for to
/// the guest instead of refusing it (View > Autofit Guest on VNC).
#[test]
fn a_vnc_console_on_virtio_gpu_can_ask_the_guest_for_a_size() {
    let mut hv = real_or_skip!();
    let ty = domain_type(&hv);
    let xml = format!(
        "<domain type='{ty}'><name>vo-real-vnc-size</name><memory unit='MiB'>128</memory>\
         <os><type arch='x86_64' machine='q35'>hvm</type></os><devices>\
         <graphics type='vnc' autoport='yes'><listen type='address' address='127.0.0.1'/></graphics>\
         <video><model type='virtio'/></video></devices></domain>"
    );
    let mut c = Cleanup(&mut hv, Vec::new());
    let (console, _rx) = first_frame(&mut c, &xml);
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while !console.can_resize_guest() {
        assert!(
            std::time::Instant::now() < end,
            "QEMU never sent an ExtendedDesktopSize layout"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    console.request_resolution(1280, 800);
    std::thread::sleep(Duration::from_millis(500));
    assert!(console.can_resize_guest(), "QEMU didn't refuse the size");
    assert_eq!(c.0.state("vo-real-vnc-size").unwrap(), PowerState::Running);
}

/// On a plain VGA card QEMU sends its layout but refuses a size, so the
/// console stops asking (Autofit Guest greys out).
#[test]
fn a_vnc_console_on_vga_stops_asking_once_qemu_refuses_a_size() {
    let mut hv = real_or_skip!();
    let ty = domain_type(&hv);
    let xml = format!(
        "<domain type='{ty}'><name>vo-real-vnc-vga</name><memory unit='MiB'>128</memory>\
         <os><type arch='x86_64' machine='q35'>hvm</type></os><devices>\
         <graphics type='vnc' autoport='yes'><listen type='address' address='127.0.0.1'/></graphics>\
         <video><model type='vga'/></video></devices></domain>"
    );
    let mut c = Cleanup(&mut hv, Vec::new());
    let (console, _rx) = first_frame(&mut c, &xml);
    console.request_resolution(1280, 800);
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while console.can_resize_guest() {
        assert!(std::time::Instant::now() < end, "QEMU took the size");
        console.request_resolution(1280, 800);
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(c.0.state("vo-real-vnc-vga").unwrap(), PowerState::Running);
}

/// The New VM wizard's own definition (SPICE, as virt-manager makes it)
/// boots and its console shows the firmware.
#[test]
fn a_new_vms_spice_console_shows_the_guest() {
    let mut hv = real_or_skip!();
    let caps = caps(&hv);
    let mut vm = NewVm::new(&OsDb::builtin().profile("fedora41").unwrap(), &caps, &[]);
    vm.name = "vo-real-spice".into();
    vm.firmware = Firmware::Bios;
    vm.memory_mib = 256;
    vm.vcpus = 1;
    vm.disk_gib = 0;
    vm.network = None;
    let xml = vm.to_xml();
    let mut c = Cleanup(&mut hv, Vec::new());
    let (console, _rx) = first_frame(&mut c, &xml);
    assert!(console.sends_scancodes());
}

/// A new VM's sound card plays through SPICE: libvirt hands over a
/// playback channel and QEMU takes it, alongside a working console.
#[test]
fn a_new_vms_sound_reaches_the_console() {
    let mut hv = real_or_skip!();
    let caps = caps(&hv);
    let mut vm = NewVm::new(&OsDb::builtin().profile("fedora41").unwrap(), &caps, &[]);
    vm.name = "vo-real-sound".into();
    vm.firmware = Firmware::Bios;
    vm.memory_mib = 256;
    vm.vcpus = 1;
    vm.disk_gib = 0;
    vm.network = None;
    let xml = vm.to_xml();
    assert!(vo_libvirt::has_sound_card(&xml), "new VMs get a sound card");
    let mut c = Cleanup(&mut hv, Vec::new());
    c.define(&xml).expect("defines");
    c.0.start("vo-real-sound").expect("starts");
    let vo_core::console::Graphics::Spice(sockets) =
        c.0.open_graphics("vo-real-sound").expect("console opens")
    else {
        panic!("a new VM has a SPICE display");
    };
    assert!(
        sockets.playback.is_some(),
        "a playback channel is handed over"
    );
    let (sound_tx, sound_rx) = mpsc::channel();
    let sink: vo_spice::playback::SoundSink = std::sync::Arc::new(move |s| {
        let _ = sound_tx.send(s);
    });
    let (tx, rx) = mpsc::channel();
    let _console =
        Console::start_spice_with_sound(sockets, Duration::from_secs(30), Some(sink), move |e| {
            let _ = tx.send(e);
        });
    assert_eq!(
        sound_rx.recv_timeout(Duration::from_secs(60)),
        Ok(vo_spice::playback::Sound::Linked),
        "QEMU takes the playback channel"
    );
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(ConsoleEvent::Frame) => break,
            Ok(ConsoleEvent::Closed(e)) => panic!("console closed: {e:?}"),
            Ok(_) => {}
            Err(_) => panic!("no picture with sound linked"),
        }
    }
}

/// `--probe-gl` links to real QEMU with GL scanout offered and reports
/// on it; without OpenGL on, it says no scanout came.
#[test]
fn the_gl_probe_runs_against_real_qemu() {
    let mut hv = real_or_skip!();
    let ty = domain_type(&hv);
    let xml = format!(
        "<domain type='{ty}'><name>vo-real-glprobe</name><memory unit='MiB'>128</memory>\
         <os><type arch='x86_64' machine='q35'>hvm</type></os><devices>\
         <graphics type='spice'><listen type='none'/></graphics>\
         <video><model type='virtio'/></video></devices></domain>"
    );
    let mut c = Cleanup(&mut hv, Vec::new());
    c.define(&xml).expect("defines");
    c.0.start("vo-real-glprobe").expect("starts");
    let report = vo_core::gl_probe::run(c.0, "vo-real-glprobe", 2, false).expect("probe runs");
    let text = report.join("\n");
    assert!(text.contains("display caps offered"), "{text}");
    assert!(text.contains("no GL scanout arrived"), "{text}");
    assert!(!text.contains("display channel ended"), "{text}");
}

/// Removes a pool the test made, however the test ends.
struct PoolCleanup(String);

impl Drop for PoolCleanup {
    fn drop(&mut self) {
        let uri = std::env::var("VO_REAL_LIBVIRT").unwrap_or_default();
        for cmd in ["pool-destroy", "pool-undefine"] {
            let _ = std::process::Command::new("virsh")
                .args(["-c", &uri, cmd, &self.0])
                .output();
        }
    }
}

#[test]
fn libvirt_starts_and_makes_the_pool_a_new_disk_goes_in() {
    use vo_libvirt::Hypervisor;
    let Some(mut hv) = hypervisor() else { return };
    let name = format!("vo-test-pool-{}", std::process::id());
    let dir = std::env::temp_dir().join(&name);
    let dir = dir.to_str().unwrap().to_owned();
    let _cleanup = PoolCleanup(name.clone());
    let active = |hv: &LibvirtHypervisor| {
        hv.storage_pools()
            .unwrap()
            .into_iter()
            .find(|p| p.name == name)
            .map(|p| p.active)
    };
    // Missing: defined, built and started.
    hv.ensure_dir_pool(&name, &dir).expect("made");
    assert_eq!(active(&hv), Some(true));
    assert!(std::path::Path::new(&dir).is_dir(), "its directory exists");
    // Stopped: started again.
    let uri = std::env::var("VO_REAL_LIBVIRT").unwrap();
    std::process::Command::new("virsh")
        .args(["-c", &uri, "pool-destroy", &name])
        .output()
        .unwrap();
    assert_eq!(active(&hv), Some(false));
    hv.ensure_dir_pool(&name, &dir).expect("started");
    assert_eq!(active(&hv), Some(true));
    hv.create_volume(&name, "disk.qcow2", 1 << 20, "qcow2")
        .expect("a disk goes in it");
    let _ = hv.delete_volume(&name, "disk.qcow2");
}

/// The adapters offered are the ones the host's QEMU really has, read by
/// the worker, and libvirt takes a VM with any of them.
#[test]
fn every_adapter_the_host_qemu_offers_is_one_libvirt_takes() {
    let mut hv = real_or_skip!();
    let uri = std::env::var("VO_REAL_LIBVIRT").unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = vo_core::host::HostWorker::spawn(
        move || {
            LibvirtHypervisor::open(&uri).map(|h| Box::new(h) as Box<dyn vo_libvirt::Hypervisor>)
        },
        None,
        move |ev| {
            let _ = tx.send(ev);
        },
    );
    worker.send(vo_core::host::HostCommand::FetchResources);
    let models = loop {
        match rx.recv_timeout(std::time::Duration::from_secs(30)) {
            Ok(vo_core::host::HostEvent::Resources(r)) => break r.nic_models,
            Ok(_) => continue,
            Err(e) => panic!("no resources: {e}"),
        }
    };
    let ids: Vec<&str> = models.iter().map(|m| m.model.as_str()).collect();
    for m in ["virtio", "e1000e", "rtl8139"] {
        assert!(ids.contains(&m), "{m} in {ids:?}");
    }
    let caps = caps(&hv);
    let db = fixtures();
    let mut c = Cleanup(&mut hv, Vec::new());
    for (i, m) in models.iter().enumerate() {
        let mut vm = NewVm::new(&db.profile("fedora41").unwrap(), &caps, &[]);
        vm.name = format!("vo-real-nic-{i}");
        vm.firmware = Firmware::Bios;
        vm.tpm = false;
        vm.disk_gib = 0;
        vm.nic_model = m.model.clone();
        let xml = vm.to_xml();
        c.define(&xml)
            .unwrap_or_else(|e| panic!("{}: libvirt refused it: {e}", m.model));
    }
}

/// Settings' serial console is one libvirt takes, of every kind, and Serial
/// Console opens it on a running VM; without one, libvirt refuses, which
/// is why the button is greyed out then.
#[test]
fn a_serial_console_from_settings_opens_on_the_real_vm() {
    let mut hv = real_or_skip!();
    let ty = domain_type(&hv);
    let base = format!(
        "<domain type='{ty}'><name>vo-real-serial</name><memory unit='MiB'>64</memory>\
         <os><type arch='x86_64' machine='q35'>hvm</type></os><devices></devices></domain>"
    );
    let mut c = Cleanup(&mut hv, Vec::new());
    c.define(&base).expect("the starting point is valid");
    for port in vo_model::SerialPort::ALL {
        let mut d = Domain::parse(&c.0.domain_xml("vo-real-serial").unwrap()).unwrap();
        d.set_serial_port(Some(port));
        c.define(&d.to_xml())
            .unwrap_or_else(|e| panic!("{port:?}: libvirt refused it: {e}"));
        let kept = Domain::parse(&c.0.domain_xml("vo-real-serial").unwrap()).unwrap();
        assert_eq!(kept.serial_port(), Some(port));
    }
    let mut d = Domain::parse(&c.0.domain_xml("vo-real-serial").unwrap()).unwrap();
    d.set_serial_port(Some(vo_model::SerialPort::Isa));
    c.define(&d.to_xml()).unwrap();
    c.0.start("vo-real-serial").expect("starts");
    c.0.open_serial("vo-real-serial")
        .expect("the serial console opens");
    c.0.destroy("vo-real-serial").unwrap();
    d.set_serial_port(None);
    c.define(&d.to_xml()).unwrap();
    c.0.start("vo-real-serial").expect("starts");
    assert!(
        c.0.open_serial("vo-real-serial").is_err(),
        "libvirt has nothing to open"
    );
}

/// Shared folders of both kinds are ones libvirt takes, and a VM with a
/// 9p folder starts: QEMU serves 9p itself, so nothing else is needed on
/// the host. (virtiofs needs virtiofsd to start, which CI doesn't have.)
#[test]
fn libvirt_accepts_shared_folders_over_9p_and_virtiofs() {
    let mut hv = real_or_skip!();
    let ty = domain_type(&hv);
    let dir = std::env::temp_dir().join("vo-real-9p");
    std::fs::create_dir_all(&dir).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
    }
    let dir = dir.to_str().unwrap().to_owned();
    let base = format!(
        "<domain type='{ty}'><name>vo-real-folders</name><memory unit='MiB'>64</memory>\
         <os><type arch='x86_64' machine='q35'>hvm</type></os><devices></devices></domain>"
    );
    let mut c = Cleanup(&mut hv, Vec::new());
    c.define(&base).expect("the starting point is valid");
    // libvirt's copy, with the uuid it gave the VM.
    let mut d = Domain::parse(&c.0.domain_xml("vo-real-folders").unwrap()).unwrap();
    d.add_shared_folder(&dir, "shared", vo_model::FolderDriver::Virtiofs);
    c.define(&d.to_xml())
        .unwrap_or_else(|e| panic!("virtiofs: libvirt refused it: {e}"));
    d.remove_shared_folder("shared");
    d.add_shared_folder(&dir, "shared", vo_model::FolderDriver::NineP);
    c.define(&d.to_xml())
        .unwrap_or_else(|e| panic!("9p: libvirt refused it: {e}"));
    let kept = Domain::parse(&c.0.domain_xml("vo-real-folders").unwrap()).unwrap();
    assert_eq!(kept.shared_folders(), d.shared_folders());
    c.0.start("vo-real-folders")
        .expect("a VM with a 9p folder starts");
    c.0.destroy("vo-real-folders").unwrap();
}

/// File > Export to OVF against real libvirt and qemu-img: the disk comes
/// through libvirt, becomes a stream-optimized .vmdk, the .ova checks out
/// against its manifest, and its disk goes back into a pool.
#[test]
fn a_vm_exported_to_ova_comes_back_in() {
    use vo_core::ova;
    use vo_core::ovf;
    let mut hv = real_or_skip!();
    let pool = format!("vo-test-ovf-{}", std::process::id());
    let dir = std::env::temp_dir().join(&pool);
    let _pool = PoolCleanup(pool.clone());
    hv.ensure_dir_pool(&pool, dir.to_str().unwrap())
        .expect("pool");
    let disk = hv
        .create_volume(&pool, "vo-real-export.qcow2", 64 << 20, "qcow2")
        .expect("disk");
    let xml = format!(
        "<domain type='qemu'><name>vo-real-export</name><memory unit='MiB'>128</memory>\
         <vcpu>2</vcpu><os><type arch='x86_64' machine='q35'>hvm</type></os><devices>\
         <disk type='file' device='disk'><driver name='qemu' type='qcow2'/>\
         <source file='{disk}'/><target dev='vda' bus='virtio'/></disk>\
         <interface type='network'><source network='default'/><model type='virtio'/></interface>\
         </devices></domain>"
    );
    let out = std::env::temp_dir().join(format!("vo-real-export-{}", std::process::id()));
    std::fs::create_dir_all(&out).unwrap();
    let mut c = Cleanup(&mut hv, Vec::new());
    c.define(&xml).expect("defined");
    // As a remote host's would be: downloaded through libvirt.
    for (local, file) in [(false, "remote.ova"), (true, "local.ova")] {
        let dest = out.join(file);
        ovf::export(c.0, local, "vo-real-export", &dest, &ovf::QemuImg, &|_| {})
            .unwrap_or_else(|e| panic!("export ({file}): {e}"));
        let pkg = ova::read(&dest).expect("reads back");
        let cfg = vo_core::vmx::VmxConfig::from_ovf(&pkg.ovf, "/x").unwrap();
        assert_eq!((cfg.vcpus, cfg.memory_mib), (2, 128));
        let unpacked = out.join(format!("{file}.d"));
        ova::unpack(&dest, &pkg.files, &unpacked).expect("manifest checks out");
        let vmdk = unpacked.join(&pkg.files[0]);
        let info = std::process::Command::new("qemu-img")
            .args(["info", "--output=json"])
            .arg(&vmdk)
            .output()
            .unwrap();
        let info = String::from_utf8_lossy(&info.stdout);
        assert!(info.contains("streamOptimized"), "{info}");
        assert_eq!(ovf::virtual_size(&info), Some(64 << 20));
        // And in again, as an import puts it in the pool.
        let back = format!("vo-real-reimport-{file}.qcow2");
        c.0.import_volume(&pool, &back, vmdk.to_str().unwrap(), "qcow2")
            .expect("libvirt takes the .vmdk");
        let size =
            c.0.volumes(&pool)
                .unwrap()
                .into_iter()
                .find(|v| v.name == back)
                .map(|v| v.capacity);
        assert_eq!(size, Some(64 << 20));
        let _ = c.0.delete_volume(&pool, &back);
    }
    let _ = c.0.delete_volume(&pool, "vo-real-export.qcow2");
    drop(c);
    std::fs::remove_dir_all(&out).ok();
}

/// VM > Save to Folder and File > Open against real libvirt and qemu-img:
/// a UEFI VM that has run is saved with its variables, opens beside the
/// original as a copy, comes back as itself once the original is gone, and
/// starts each time.
#[test]
fn a_vm_saved_to_a_folder_opens_again_and_starts() {
    use vo_core::saved_vm;
    let mut hv = real_or_skip!();
    let ty = domain_type(&hv);
    let id = format!("vo-test-save-{}", std::process::id());
    let dir = std::env::temp_dir().join(&id);
    let _pool = PoolCleanup(id.clone());
    hv.ensure_dir_pool(&id, dir.to_str().unwrap())
        .expect("pool");
    let disk = hv
        .create_volume(&id, "vo-real-save.qcow2", 64 << 20, "qcow2")
        .expect("disk");
    let xml = format!(
        "<domain type='{ty}'><name>vo-real-save</name><memory unit='MiB'>128</memory>\
         <os firmware='efi'><type arch='x86_64' machine='q35'>hvm</type></os>\
         <features><acpi/></features><devices>\
         <disk type='file' device='disk'><driver name='qemu' type='qcow2'/>\
         <source file='{disk}'/><target dev='vda' bus='virtio'/></disk>\
         <disk type='file' device='cdrom'><source file='/nonexistent/installer.iso'/>\
         <target dev='sda' bus='sata'/></disk></devices></domain>"
    );
    let out = std::env::temp_dir().join(format!("{id}-out"));
    std::fs::create_dir_all(&out).unwrap();
    let mut c = Cleanup(&mut hv, Vec::new());
    c.define(&xml).expect("defined");
    // Running it makes its UEFI variables. The ISO isn't there.
    let mut d = Domain::parse(&c.0.domain_xml("vo-real-save").unwrap()).unwrap();
    d.make_media_optional();
    c.define(&d.to_xml()).unwrap();
    c.0.start("vo-real-save").expect("the original starts");
    c.0.destroy("vo-real-save").unwrap();
    let uuid = d.uuid().map(str::to_owned);

    // As a remote host's would be (through libvirt), and as a local one's.
    let mut made = Vec::new();
    for (local, folder) in [(false, "remote"), (true, "local")] {
        let parent = out.join(folder);
        std::fs::create_dir(&parent).unwrap();
        let saved = saved_vm::save(
            c.0,
            local,
            "vo-real-save",
            &parent,
            &vo_core::ovf::QemuImg,
            &|_| {},
        )
        .unwrap_or_else(|e| panic!("save ({folder}): {e}"));
        assert!(!saved.fresh_uefi, "{folder}: its UEFI variables came too");
        let path = saved.folder.join("vo-real-save.xml");
        if local {
            c.0.undefine("vo-real-save").unwrap();
        }
        let opened =
            saved_vm::open(c.0, &path, &|_| {}).unwrap_or_else(|e| panic!("open ({folder}): {e}"));
        c.1.push(opened.name.clone());
        let d = Domain::parse(&opened.xml).unwrap();
        assert_eq!(opened.name == "vo-real-save", local);
        assert_eq!(d.uuid().map(str::to_owned) == uuid, local);
        let nvram = d.nvram_file().expect("its own UEFI variables").0;
        made.extend(d.hard_disks().unwrap().into_iter().map(|h| h.path));
        made.push(nvram);
        c.0.start(&opened.name)
            .unwrap_or_else(|e| panic!("start ({folder}): {e}\n{}", opened.xml));
        c.0.destroy(&opened.name).unwrap();
    }
    for p in &made {
        let _ = c.0.delete_volume_at(p);
    }
    let _ = c.0.delete_volume(&id, "vo-real-save.qcow2");
    drop(c);
    std::fs::remove_dir_all(&out).ok();
}

/// Settings > Integration > Share the clipboard, off: libvirt keeps
/// `<clipboard copypaste='no'/>` on the SPICE display and QEMU starts with it.
#[test]
fn libvirt_keeps_clipboard_sharing_off_and_the_vm_starts() {
    let mut hv = real_or_skip!();
    let ty = domain_type(&hv);
    let base = format!(
        "<domain type='{ty}'><name>vo-real-clipboard</name><memory unit='MiB'>64</memory>\
         <os><type arch='x86_64' machine='q35'>hvm</type></os>\
         <devices><graphics type='spice' autoport='yes'><listen type='none'/></graphics>\
         <video><model type='virtio'/></video></devices></domain>"
    );
    let mut c = Cleanup(&mut hv, Vec::new());
    c.define(&base).expect("the starting point is valid");
    let mut d = Domain::parse(&c.0.domain_xml("vo-real-clipboard").unwrap()).unwrap();
    assert!(d.clipboard_shared());
    d.set_clipboard_shared(false);
    c.define(&d.to_xml())
        .unwrap_or_else(|e| panic!("libvirt refused copypaste='no': {e}"));
    let kept = Domain::parse(&c.0.domain_xml("vo-real-clipboard").unwrap()).unwrap();
    assert!(!kept.clipboard_shared(), "libvirt dropped it");
    c.0.start("vo-real-clipboard")
        .expect("a VM with clipboard sharing off starts");
    c.0.destroy("vo-real-clipboard").unwrap();
}

/// Runs Set Up 3D's fix script for `before` as root (sudo, as over ssh);
/// returns what it printed (its own probe at the end).
fn set_up_3d_as_root(before: &vo_core::host_3d::Probe) -> String {
    let script = vo_core::host_3d::fix_script(before);
    let mut child = std::process::Command::new("sudo")
        .args(["-n", "sh", "-s"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        out.status.success(),
        "{script}\n{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    stdout
}

/// libvirt again, after setup may have restarted it (letting the runner
/// back into its socket).
fn reopen(uri: &str) -> LibvirtHypervisor {
    let _ = std::process::Command::new("sudo")
        .args(["-n", "chmod", "666", "/var/run/libvirt/libvirt-sock"])
        .status();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match LibvirtHypervisor::open(uri) {
            Ok(hv) => break hv,
            Err(e) if Instant::now() > deadline => panic!("libvirt came back: {e}"),
            Err(_) => std::thread::sleep(Duration::from_millis(500)),
        }
    }
}

/// The running QEMU of `name`, its arguments.
fn qemu_args(name: &str) -> Vec<String> {
    std::fs::read_dir("/proc")
        .unwrap()
        .filter_map(|e| std::fs::read(e.ok()?.path().join("cmdline")).ok())
        .map(|b| {
            String::from_utf8_lossy(&b)
                .split('\0')
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .find(|a| a.iter().any(|a| a.starts_with(&format!("guest={name},"))))
        .unwrap_or_else(|| panic!("QEMU for {name} is running"))
}

/// What AppArmor and the wrapper's files say, for a failure's message.
fn denials() -> String {
    let run = |args: &[&str]| {
        std::process::Command::new("sudo")
            .arg("-n")
            .args(args)
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default()
    };
    let denied: Vec<String> = run(&["dmesg"])
        .lines()
        .filter(|l| l.contains("DENIED"))
        .map(str::to_owned)
        .collect();
    format!(
        "{}\n{}",
        denied[denied.len().saturating_sub(20)..].join("\n"),
        run(&["ls", "-lR", vo_model::QEMU_WRAPPER_DIR])
    )
}

/// The value QEMU was given for `-sandbox`, each one.
fn sandboxes(args: &[String]) -> Vec<String> {
    args.windows(2)
        .filter(|w| w[0] == "-sandbox")
        .map(|w| w[1].clone())
        .collect()
}

/// Set Up 3D Acceleration on the real host (Ubuntu, AppArmor, QEMU
/// without its GL package): the probe reads it as it is, the fix script
/// runs as root (sudo, as over ssh) and leaves it set up, and VMs still
/// start under libvirt's AppArmor profile with virt-oxide's rules in it.
/// It changes the host, so it runs only where `VO_REAL_3D_SETUP` is set
/// (CI's throwaway runner), never on a desk.
#[test]
fn setting_up_3d_on_the_real_host_leaves_it_ready_and_vms_starting() {
    use vo_core::host_3d::{Probe, State, StepId, steps};
    let hv = real_or_skip!();
    if std::env::var("VO_REAL_3D_SETUP").is_err() {
        eprintln!("VO_REAL_3D_SETUP unset: skipped (it changes the host)");
        return;
    }
    let uri = std::env::var("VO_REAL_LIBVIRT").unwrap();
    let qemu = vo_core::nic::emulator_path(&hv.domain_capabilities().unwrap()).expect("emulator");
    let before = vo_core::host_3d::probe(&uri, Some(&qemu)).expect("the probe runs");
    assert_eq!(before.qemu.as_deref(), Some(qemu.as_str()));
    let help = std::process::Command::new(&qemu)
        .args(["-device", "help"])
        .output()
        .unwrap();
    assert_eq!(
        before.gl_devices,
        vo_core::nic::gl_devices(&String::from_utf8_lossy(&help.stdout)),
        "the probe and the device list agree"
    );
    let apparmor = std::fs::read_to_string("/sys/module/apparmor/parameters/enabled")
        .is_ok_and(|s| s.trim() == "Y");
    assert_eq!(before.apparmor, apparmor);
    drop(hv);

    let after = Probe::parse(&set_up_3d_as_root(&before));
    let s = steps(&after);
    let state = |id| s.iter().find(|s| s.id == id).map(|s| s.state);
    assert_eq!(state(StepId::GlDevices), Some(State::Ready), "{s:#?}");
    assert_eq!(state(StepId::Seccomp), Some(State::Ready), "{s:#?}");
    assert!(after.wrapper);
    if apparmor {
        assert_eq!(state(StepId::AppArmor), Some(State::Ready), "{s:#?}");
    }

    // libvirt restarted: a VM starts with the new rules in its AppArmor
    // profile.
    let mut hv = reopen(&uri);
    let ty = domain_type(&hv);
    let xml = format!(
        "<domain type='{ty}'><name>vo-real-after-3d-setup</name><memory unit='MiB'>128</memory>\
         <os><type arch='x86_64' machine='q35'>hvm</type></os><devices>\
         <graphics type='vnc' autoport='yes'><listen type='address' address='127.0.0.1'/></graphics>\
         <video><model type='vga'/></video></devices></domain>"
    );
    let mut c = Cleanup(&mut hv, Vec::new());
    c.define(&xml).expect("defines");
    c.0.start("vo-real-after-3d-setup")
        .expect("starts after setup");
    assert_eq!(
        c.0.state("vo-real-after-3d-setup").unwrap(),
        PowerState::Running
    );
}

/// A Venus VM's seccomp sandbox: libvirt's own, with only `spawn` and
/// `elevateprivileges` turned to `allow` by virt-oxide's QEMU wrapper (so QEMU can
/// start Venus's render server). A VM without the flag, through the same
/// wrapper, keeps libvirt's sandbox exactly. Setup installs the wrapper,
/// so this runs only where `VO_REAL_3D_SETUP` is set.
#[test]
fn a_venus_vm_runs_with_libvirts_sandbox_except_spawn() {
    let hv = real_or_skip!();
    if std::env::var("VO_REAL_3D_SETUP").is_err() {
        eprintln!("VO_REAL_3D_SETUP unset: skipped (setup changes the host)");
        return;
    }
    let uri = std::env::var("VO_REAL_LIBVIRT").unwrap();
    let qemu = vo_core::nic::emulator_path(&hv.domain_capabilities().unwrap()).expect("emulator");
    drop(hv);
    let before = vo_core::host_3d::probe(&uri, Some(&qemu)).expect("the probe runs");
    let after = vo_core::host_3d::Probe::parse(&set_up_3d_as_root(&before));
    assert!(after.wrapper, "setup installed the wrapper");

    let mut hv = reopen(&uri);
    let ty = domain_type(&hv);
    let mut c = Cleanup(&mut hv, Vec::new());
    let mut start = |name: &str, venus: bool| {
        let xml = format!(
            "<domain type='{ty}'><name>{name}</name><memory unit='MiB'>128</memory>\
             <os><type arch='x86_64' machine='q35'>hvm</type></os><devices>\
             <graphics type='vnc' autoport='yes'><listen type='address' address='127.0.0.1'/></graphics>\
             <video><model type='vga'/></video></devices></domain>"
        );
        c.define(&xml).expect("defines");
        // As the app does: libvirt's own XML (with its emulator) changed.
        let mut d = Domain::parse(&c.0.domain_xml(name).unwrap()).unwrap();
        d.set_venus_sandbox(true);
        if !venus {
            // The wrapper without the flag: what libvirt gave, untouched.
            let xml = d.to_xml();
            let at = xml.find("<qemu:env").unwrap();
            let end = at + xml[at..].find("/>").unwrap() + 2;
            d = Domain::parse(&format!("{}{}", &xml[..at], &xml[end..])).unwrap();
        }
        if let Err(e) = c.define(&d.to_xml()) {
            panic!("libvirt takes the wrapper: {e}\n{}", denials());
        }
        let kept = c.0.domain_xml(name).unwrap();
        assert!(
            kept.contains(&format!("{}{qemu}", vo_model::QEMU_WRAPPER_DIR)),
            "{kept}"
        );
        if let Err(e) = c.0.start(name) {
            panic!("QEMU starts through the wrapper: {e}\n{}", denials());
        }
        qemu_args(name)
    };
    let venus = start("vo-real-venus-sandbox", true);
    let plain = start("vo-real-wrapped-plain", false);
    let (venus, plain) = (sandboxes(&venus), sandboxes(&plain));
    assert_eq!(plain.len(), 1, "libvirt's sandbox: {plain:?}");
    assert!(plain[0].contains("spawn=deny"), "{plain:?}");
    assert_eq!(
        venus,
        [plain[0]
            .replace("spawn=deny", "spawn=allow")
            .replace("elevateprivileges=deny", "elevateprivileges=allow")],
        "only spawn and elevateprivileges change"
    );
}

/// The Hard disk page checks a format change against the format libvirt
/// reads in the image, not its name: a raw image called `.qcow2` is listed
/// as raw, and the definition switched to raw (nothing converted) is one
/// libvirt takes.
#[test]
fn libvirt_reads_an_images_format_from_its_contents_and_takes_the_switch() {
    use vo_libvirt::Hypervisor;
    let Some(mut hv) = hypervisor() else { return };
    let name = format!("vo-test-format-{}", std::process::id());
    let dir = std::env::temp_dir().join(&name);
    let dir = dir.to_str().unwrap().to_owned();
    let _cleanup = PoolCleanup(name.clone());
    hv.ensure_dir_pool(&name, &dir).expect("made");
    hv.create_volume(&name, "mislabelled.qcow2", 1 << 20, "raw")
        .expect("a raw image");
    hv.create_volume(&name, "real.qcow2", 1 << 20, "qcow2")
        .expect("a qcow2 image");
    let vols = hv.volumes(&name).expect("listed");
    let format = |n: &str| vols.iter().find(|v| v.name == n).unwrap().format.clone();
    assert_eq!(format("mislabelled.qcow2"), "raw");
    assert_eq!(format("real.qcow2"), "qcow2");

    let path = format!("{dir}/mislabelled.qcow2");
    let xml = format!(
        "<domain type='qemu'><name>vo-real-format</name><memory unit='MiB'>64</memory>\
         <os><type arch='x86_64' machine='q35'>hvm</type></os><devices>\
         <disk type='file' device='disk'><driver name='qemu' type='qcow2'/>\
         <source file='{path}'/><target dev='vda' bus='virtio'/></disk></devices></domain>"
    );
    let mut c = Cleanup(&mut hv, Vec::new());
    c.define(&xml).expect("the starting point is valid");
    let mut d = Domain::parse(&c.0.domain_xml("vo-real-format").unwrap()).unwrap();
    d.set_disk_format("vda", "raw").unwrap();
    c.define(&d.to_xml())
        .unwrap_or_else(|e| panic!("libvirt refused the format change: {e}"));
    let back = Domain::parse(&c.0.domain_xml("vo-real-format").unwrap()).unwrap();
    assert_eq!(back.disk_format("vda").as_deref(), Some("raw"));
    assert_eq!(back.disks()[0].source.as_deref(), Some(path.as_str()));
    drop(c);
    let _ = hv.delete_volume(&name, "mislabelled.qcow2");
    let _ = hv.delete_volume(&name, "real.qcow2");
}

/// `virsh` on the test's libvirt, its output.
fn virsh(args: &[&str]) -> String {
    let uri = std::env::var("VO_REAL_LIBVIRT").unwrap();
    let out = std::process::Command::new("virsh")
        .args(["-c", &uri])
        .args(args)
        .output()
        .expect("virsh runs");
    assert!(out.status.success(), "virsh {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A network adapter change saved in Settings while the VM runs reaches
/// the running VM: disconnected and moved from a virtual network to a
/// bridge at once.
/// A new adapter model is one QEMU can't take live; it's saved, and the
/// app says it waits for the next power on.
#[test]
fn a_running_vms_network_change_from_settings_reaches_the_running_vm() {
    let mut hv = real_or_skip!();
    let ty = domain_type(&hv);
    // A network of its own: not every host has libvirt's "default" (Fedora's
    // libvirt-daemon-kvm doesn't bring it).
    let bridge = "vorealbr0".to_owned();
    let net_xml = std::env::temp_dir().join("vo-real-live-net.xml");
    std::fs::write(
        &net_xml,
        format!("<network><name>vo-real-live</name><bridge name='{bridge}'/></network>"),
    )
    .unwrap();
    let _ = std::process::Command::new("virsh")
        .args(["-c", &std::env::var("VO_REAL_LIBVIRT").unwrap()])
        .args(["net-destroy", "vo-real-live"])
        .output();
    virsh(&["net-create", net_xml.to_str().unwrap()]);
    struct DropNet;
    impl Drop for DropNet {
        fn drop(&mut self) {
            let _ = std::process::Command::new("virsh")
                .args(["-c", &std::env::var("VO_REAL_LIBVIRT").unwrap()])
                .args(["net-destroy", "vo-real-live"])
                .output();
        }
    }
    let _net = DropNet;
    let base = format!(
        "<domain type='{ty}'><name>vo-real-live-nic</name><memory unit='MiB'>64</memory>\
         <os><type arch='x86_64' machine='q35'>hvm</type></os><devices>\
         <interface type='network'><source network='vo-real-live'/><model type='virtio'/></interface>\
         </devices></domain>"
    );
    let mut c = Cleanup(&mut hv, Vec::new());
    c.define(&base).expect("the starting point is valid");
    c.0.start("vo-real-live-nic").expect("starts");
    let stored = c.0.domain_xml("vo-real-live-nic").unwrap();

    let uri = std::env::var("VO_REAL_LIBVIRT").unwrap();
    let (tx, rx) = mpsc::channel();
    let worker = vo_core::host::HostWorker::spawn(
        move || {
            LibvirtHypervisor::open(&uri).map(|h| Box::new(h) as Box<dyn vo_libvirt::Hypervisor>)
        },
        None,
        move |ev| {
            let _ = tx.send(ev);
        },
    );
    // What the worker says after a save: the stored XML, then a refusal if any.
    let save = |xml: String| {
        worker.send(vo_core::host::HostCommand::define(xml));
        let mut refused = None;
        let mut saved = false;
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            match rx.recv_timeout(Duration::from_secs(2)) {
                Ok(vo_core::host::HostEvent::Xml { name, .. }) if name == "vo-real-live-nic" => {
                    saved = true
                }
                Ok(vo_core::host::HostEvent::Failed { action, error, .. }) => {
                    refused = Some((action, error))
                }
                Ok(_) => {}
                Err(_) if saved => break,
                Err(_) => {}
            }
        }
        assert!(saved, "the save went through");
        refused
    };
    let live_nic = || {
        let xml = virsh(&["dumpxml", "vo-real-live-nic"]);
        Domain::parse(&xml).unwrap().interfaces()[0].clone()
    };

    let mut d = Domain::parse(&stored).unwrap();
    let mut nic = d.interfaces()[0].clone();
    nic.source = vo_model::NetSource::Bridge(bridge.clone());
    nic.link_up = false;
    d.set_interface(0, &nic).unwrap();
    assert_eq!(save(d.to_xml()), None, "libvirt took it live");
    let live = live_nic();
    assert_eq!(live.source, vo_model::NetSource::Bridge(bridge));
    assert!(!live.link_up);

    nic.model = Some("e1000e".into());
    d.set_interface(0, &nic).unwrap();
    let (action, error) = save(d.to_xml()).expect("QEMU can't change the model live");
    assert_eq!(action, vo_core::host::CHANGE_RUNNING_VM);
    assert!(error.contains("next power on"), "{error}");
    assert_eq!(live_nic().model.as_deref(), Some("virtio"));
    let kept = Domain::parse(&c.0.domain_xml("vo-real-live-nic").unwrap()).unwrap();
    assert_eq!(kept.interfaces()[0].model.as_deref(), Some("e1000e"));

    // With the model waiting, connecting it again is still taken live.
    nic.link_up = true;
    d.set_interface(0, &nic).unwrap();
    assert_eq!(save(d.to_xml()), None, "only the link went to the VM");
    assert!(live_nic().link_up);
}

/// Saved from Settings, new media in a running VM's CD/DVD drive, less
/// memory, and a VirtIO disk and an adapter added (with free PCIe slots)
/// reach it at once; more memory than was saved waits for the next power
/// on without a refusal. (Unplugging needs a guest that lets go.)
#[test]
fn a_running_vms_media_and_memory_from_settings_reach_the_running_vm() {
    let mut hv = real_or_skip!();
    let ty = domain_type(&hv);
    let pool = format!("vo-test-live-{}", std::process::id());
    let dir = std::env::temp_dir().join(&pool);
    let _pool = PoolCleanup(pool.clone());
    hv.ensure_dir_pool(&pool, dir.to_str().unwrap())
        .expect("pool");
    let iso = hv
        .create_volume(&pool, "vo-real-live.iso", 1 << 20, "raw")
        .expect("media");
    let extra = hv
        .create_volume(&pool, "vo-real-live.qcow2", 1 << 20, "qcow2")
        .expect("disk");
    let name = "vo-real-live-media";
    let base = format!(
        "<domain type='{ty}'><name>{name}</name><memory unit='MiB'>256</memory>\
         <os><type arch='x86_64' machine='q35'>hvm</type></os><devices>\
         <disk type='file' device='cdrom'><target dev='sda' bus='sata'/><readonly/></disk>\
         <controller type='pci' index='0' model='pcie-root'/>\
         <controller type='pci' index='1' model='pcie-root-port'/>\
         <controller type='pci' index='2' model='pcie-root-port'/>\
         <controller type='pci' index='3' model='pcie-root-port'/>\
         <controller type='pci' index='4' model='pcie-root-port'/>\
         <controller type='pci' index='5' model='pcie-root-port'/>\
         <controller type='pci' index='6' model='pcie-root-port'/>\
         <controller type='pci' index='7' model='pcie-root-port'/>\
         <controller type='pci' index='8' model='pcie-root-port'/>\
         <memballoon model='virtio'/></devices></domain>"
    );
    let mut c = Cleanup(&mut hv, Vec::new());
    c.define(&base).expect("the starting point is valid");
    c.0.start(name).expect("starts");
    let stored = c.0.domain_xml(name).unwrap();

    let uri = std::env::var("VO_REAL_LIBVIRT").unwrap();
    let (tx, rx) = mpsc::channel();
    let worker = vo_core::host::HostWorker::spawn(
        move || {
            LibvirtHypervisor::open(&uri).map(|h| Box::new(h) as Box<dyn vo_libvirt::Hypervisor>)
        },
        None,
        move |ev| {
            let _ = tx.send(ev);
        },
    );
    let save = |xml: String| {
        worker.send(vo_core::host::HostCommand::define(xml));
        let mut refused = None;
        let mut saved = false;
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            match rx.recv_timeout(Duration::from_secs(2)) {
                Ok(vo_core::host::HostEvent::Xml { name: n, .. }) if n == name => saved = true,
                Ok(vo_core::host::HostEvent::Failed { action, error, .. }) => {
                    refused = Some((action, error))
                }
                Ok(_) => {}
                Err(_) if saved => break,
                Err(_) => {}
            }
        }
        assert!(saved, "the save went through");
        refused
    };
    let live = || Domain::parse(&virsh(&["dumpxml", name])).unwrap();

    let mut d = Domain::parse(&stored).unwrap();
    d.set_media("sda", Some(&iso)).unwrap();
    d.set_memory_kib(128 * 1024);
    assert_eq!(save(d.to_xml()), None, "libvirt took it live");
    let now = live();
    assert_eq!(now.disks()[0].source.as_deref(), Some(iso.as_str()));
    assert_eq!(now.memory_kib(), 256 * 1024, "it started with 256 MiB");

    d.set_media("sda", None).unwrap();
    d.set_memory_kib(512 * 1024);
    assert_eq!(save(d.to_xml()), None, "more memory just waits");
    assert_eq!(live().disks()[0].source, None, "ejected at once");

    d.add_device_xml(&format!(
        "<disk type='file' device='disk'><driver name='qemu' type='qcow2'/>\
         <source file='{extra}'/><target dev='vdb' bus='virtio'/></disk>"
    ));
    d.add_device_xml(
        "<interface type='user'><mac address='52:54:00:7e:57:01'/>\
         <model type='virtio'/></interface>",
    );
    assert_eq!(save(d.to_xml()), None, "plugged in");
    let now = live();
    assert!(now.disks().iter().any(|x| x.target == "vdb"));
    assert_eq!(now.interfaces().len(), 1);
    let kept = Domain::parse(&c.0.domain_xml(name).unwrap()).unwrap();
    assert_eq!(kept.memory_kib(), 512 * 1024);
}

/// Runs `zfs` here, as root through `sudo -n` when the user can't.
fn zfs(args: &[&str]) -> bool {
    let ok = |c: &mut std::process::Command| c.output().is_ok_and(|o| o.status.success());
    ok(std::process::Command::new("zfs").args(args))
        || ok(std::process::Command::new("sudo")
            .arg("-n")
            .arg("zfs")
            .args(args))
}

/// libvirt can't delete a zvol that has ZFS snapshots: virt-oxide reads
/// them itself first, and recognises libvirt's refusal when it comes.
#[test]
fn a_zvols_zfs_snapshots_are_seen_and_named_when_libvirt_refuses_it() {
    let mut hv = real_or_skip!();
    let Some(pool) = hv
        .storage_pools()
        .unwrap()
        .into_iter()
        .find(|p| p.kind == "zfs" && p.active)
    else {
        eprintln!("no ZFS pool on this host: skipped");
        return;
    };
    let path = hv
        .create_volume(&pool.name, "vo-real-zfs-snap", 16 << 20, "raw")
        .expect("libvirt makes a zvol");
    let dataset = vo_libvirt::zvol_dataset(&path)
        .expect("a zvol's path")
        .to_owned();
    let snap = format!("{dataset}@vo-real");
    if !zfs(&["snapshot", &snap]) {
        let _ = hv.delete_volume_at(&path);
        eprintln!("can't take ZFS snapshots here: skipped");
        return;
    }
    let seen = hv.zfs_snapshots(&path);
    let refused = hv.delete_volume_at(&path);
    zfs(&["destroy", &snap]);
    let gone = hv.delete_volume_at(&path);
    assert_eq!(seen.expect("zfs list runs"), ["vo-real"]);
    let error = refused
        .expect_err("libvirt refuses a zvol with snapshots")
        .to_string();
    assert_eq!(
        vo_libvirt::zfs_children_in_error(&error),
        ["vo-real"],
        "{error}"
    );
    gone.expect("deleted once its snapshot is gone");
    assert_eq!(
        hv.zfs_snapshots("/var/lib/libvirt/images/none.qcow2")
            .unwrap(),
        Vec::<String>::new()
    );
}

/// What an aarch64 host's libvirt says, asked the way the app asks on one
/// (its own arch, default machine). `None` where this host's libvirt has no
/// qemu-system-aarch64.
fn aarch64_caps() -> Option<FirmwareCaps> {
    let uri = std::env::var("VO_REAL_LIBVIRT").ok()?;
    let out = std::process::Command::new("virsh")
        .args(["-c", &uri, "domcapabilities", "--arch", "aarch64"])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    FirmwareCaps::from_domcaps_xml(&String::from_utf8_lossy(&out.stdout)).ok()
}

/// New VM's definitions for an aarch64 host start on the real
/// qemu-system-aarch64 (emulated here), and the Linux one's console shows
/// the UEFI firmware's logo: AAVMF draws nothing on a VGA card.
#[test]
fn new_vms_for_an_aarch64_host_start_and_show_their_uefi_firmware() {
    let mut hv = real_or_skip!();
    let Some(caps) = aarch64_caps() else {
        eprintln!("no qemu-system-aarch64 on this host: skipped");
        return;
    };
    assert!(caps.uefi, "AAVMF installed with qemu-system-aarch64");
    let db = OsDb::builtin();
    let mut c = Cleanup(&mut hv, Vec::new());
    let mut win = NewVm::new(&db.profile("win11").unwrap(), &caps, &[]);
    win.name = "vo-real-arm-win11".into();
    win.memory_mib = 512;
    win.disk_gib = 0;
    win.network = None;
    let xml = win.to_xml();
    c.define(&xml)
        .unwrap_or_else(|e| panic!("libvirt refused it: {e}\n{xml}"));
    let kept = Domain::parse(&c.0.domain_xml(&win.name).unwrap()).unwrap();
    if caps.secure_boot {
        assert_eq!(kept.firmware(), Firmware::Uefi { secure_boot: true });
    }
    c.0.start(&win.name)
        .unwrap_or_else(|e| panic!("QEMU didn't start it: {e}\n{xml}"));
    let _ = c.0.destroy(&win.name);

    let mut vm = NewVm::new(&db.profile("fedora41").unwrap(), &caps, &[]);
    vm.name = "vo-real-arm".into();
    vm.memory_mib = 512;
    vm.vcpus = 1;
    vm.disk_gib = 0;
    vm.network = None;
    let xml = vm.to_xml();
    c.define(&xml)
        .unwrap_or_else(|e| panic!("libvirt refused it: {e}\n{xml}"));
    c.0.start(&vm.name)
        .unwrap_or_else(|e| panic!("QEMU didn't start it: {e}\n{xml}"));
    let graphics = c.0.open_graphics(&vm.name).expect("console opens");
    let (tx, rx) = mpsc::channel();
    let console = Console::open(graphics, move |e| {
        let _ = tx.send(e);
    });
    // QEMU's own "not initialized" notice is grey; the TianoCore logo
    // isn't.
    let deadline = Instant::now() + Duration::from_secs(180);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(ConsoleEvent::Frame) => {
                if let Some(f) = console.take_frame()
                    && f.bgra.chunks(4).any(|p| {
                        let (lo, hi) = (p[..3].iter().min().unwrap(), p[..3].iter().max().unwrap());
                        hi - lo > 60
                    })
                {
                    break;
                }
            }
            Ok(ConsoleEvent::Closed(e)) => panic!("console closed: {e:?}"),
            Ok(_) => {}
            Err(_) => panic!("the firmware drew nothing within 180 s\n{xml}"),
        }
    }
}
