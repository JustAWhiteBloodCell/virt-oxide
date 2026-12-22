//! 3D acceleration (virgl, Venus) and PCI passthrough in domain XML.

use vo_model::{Accel, Display3d, Domain, ModelError};

const ARCH_BIOS: &str = include_str!("fixtures/arch-gpu-bios.xml");

const VNC_VM: &str = "<domain type='kvm'>
  <name>ubuntu</name>
  <memory unit='KiB'>4194304</memory>
  <devices>
    <graphics type='vnc' port='-1' autoport='yes'/>
    <video>
      <model type='qxl' ram='65536' vram='65536' heads='1' primary='yes'/>
    </video>
  </devices>
</domain>";

fn vnc() -> Domain {
    Domain::parse(VNC_VM).unwrap()
}

fn reparse(d: &Domain) -> Domain {
    Domain::parse(&d.to_xml()).expect("valid XML")
}

fn virgl(node: Option<&str>) -> Display3d {
    Display3d {
        accel: Accel::Virgl,
        render_node: node.map(str::to_owned),
    }
}

#[test]
fn a_plain_vm_has_basic_display() {
    assert_eq!(vnc().display3d(), Display3d::default());
    assert_eq!(Display3d::default().accel, Accel::Basic);
}

#[test]
fn virgl_on_vnc_adds_egl_headless_with_the_render_node() {
    let mut d = vnc();
    d.set_display3d(&virgl(Some("/dev/dri/renderD128")));
    let xml = d.to_xml();
    assert!(xml.contains("type=\"vnc\""), "VNC stays: {xml}");
    assert!(xml.contains("type=\"egl-headless\""), "{xml}");
    assert!(xml.contains("rendernode=\"/dev/dri/renderD128\""), "{xml}");
    assert!(xml.contains("accel3d=\"yes\""), "{xml}");
    assert!(xml.contains("<model type=\"virtio\""), "{xml}");
    assert!(!xml.contains("vram"), "qxl-only attributes go: {xml}");
    assert_eq!(reparse(&d).display3d(), virgl(Some("/dev/dri/renderD128")));
}

#[test]
fn setting_virgl_twice_does_not_duplicate_anything() {
    let mut d = vnc();
    d.set_display3d(&virgl(Some("/dev/dri/renderD128")));
    d.set_display3d(&virgl(Some("/dev/dri/renderD129")));
    let xml = d.to_xml();
    assert_eq!(xml.matches("egl-headless").count(), 1, "{xml}");
    assert_eq!(xml.matches("<acceleration").count(), 1, "{xml}");
    assert!(!xml.contains("renderD128"), "{xml}");
    assert_eq!(d.display3d(), virgl(Some("/dev/dri/renderD129")));
}

#[test]
fn virgl_without_a_render_node_lets_libvirt_pick() {
    let mut d = vnc();
    d.set_display3d(&virgl(None));
    assert!(!d.to_xml().contains("rendernode"));
    assert_eq!(reparse(&d).display3d(), virgl(None));
}

const SPICE_GL: &str = "<graphics type='spice'><listen type='none'/><gl enable='yes' rendernode='/dev/dri/renderD128'/></graphics>";

fn spice_gl() -> Domain {
    let xml = VNC_VM
        .replace("<graphics type='vnc' port='-1' autoport='yes'/>", SPICE_GL)
        .replace(
            "<model type='qxl' ram='65536' vram='65536' heads='1' primary='yes'/>",
            "<model type='virtio'><acceleration accel3d='yes'/></model>",
        );
    Domain::parse(&xml).unwrap()
}

/// The console reads the screen from SPICE's 2D picture. SPICE's own
/// OpenGL scanout leaves that black, so 3D is rendered off-screen
/// (egl-headless) into the picture instead.
#[test]
fn virgl_on_spice_with_gl_renders_off_screen_so_the_console_shows_it() {
    let mut d = spice_gl();
    assert!(d.spice_gl());
    d.set_display3d(&virgl(Some("/dev/dri/renderD129")));
    let xml = d.to_xml();
    assert!(!d.spice_gl(), "{xml}");
    assert_eq!(xml.matches("egl-headless").count(), 1, "{xml}");
    assert!(xml.contains("type=\"spice\""), "{xml}");
    assert_eq!(reparse(&d).display3d(), virgl(Some("/dev/dri/renderD129")));
}

/// A VM made elsewhere (virt-manager) with SPICE OpenGL keeps its 3D and
/// its render node, drawn off-screen.
#[test]
fn a_spice_gl_vm_is_switched_to_off_screen_3d_keeping_its_render_node() {
    let mut d = spice_gl();
    assert_eq!(d.display3d(), virgl(Some("/dev/dri/renderD128")));
    d.render_gl_off_screen();
    let xml = d.to_xml();
    assert!(!d.spice_gl(), "{xml}");
    assert!(xml.contains("type=\"egl-headless\""), "{xml}");
    assert_eq!(reparse(&d).display3d(), virgl(Some("/dev/dri/renderD128")));
    // SPICE OpenGL without 3D in the guest just loses the GL.
    let mut plain =
        Domain::parse(&VNC_VM.replace("<graphics type='vnc' port='-1' autoport='yes'/>", SPICE_GL))
            .unwrap();
    plain.render_gl_off_screen();
    assert!(!plain.spice_gl());
    assert!(!plain.to_xml().contains("egl-headless"));
    assert!(!vnc().spice_gl());
}

#[test]
fn venus_adds_blob_shared_memory_and_the_qemu_override() {
    let mut d = vnc();
    let venus = Display3d {
        accel: Accel::Venus,
        render_node: Some("/dev/dri/renderD128".into()),
    };
    d.set_display3d(&venus);
    let xml = d.to_xml();
    assert!(xml.contains("blob=\"on\""), "{xml}");
    assert!(xml.contains("<alias name=\"ua-video0\""), "{xml}");
    assert!(xml.contains("<source type=\"memfd\""), "{xml}");
    assert!(xml.contains("<access mode=\"shared\""), "{xml}");
    assert!(
        xml.contains("xmlns:qemu=\"http://libvirt.org/schemas/domain/qemu/1.0\""),
        "{xml}"
    );
    assert!(xml.contains("<qemu:override>"), "{xml}");
    assert!(xml.contains("<qemu:device alias=\"ua-video0\">"), "{xml}");
    assert!(xml.contains("name=\"venus\""), "{xml}");
    assert!(xml.contains("name=\"hostmem\""), "{xml}");
    assert_eq!(reparse(&d).display3d(), venus);
    // Switching it on twice leaves one of each.
    d.set_display3d(&venus);
    let xml = d.to_xml();
    assert_eq!(xml.matches("<qemu:override>").count(), 1, "{xml}");
    assert_eq!(xml.matches("name=\"venus\"").count(), 1, "{xml}");
    assert_eq!(xml.matches("<memoryBacking>").count(), 1, "{xml}");
}

#[test]
fn venus_keeps_existing_qemu_xml_and_namespace() {
    let mut d = Domain::parse(ARCH_BIOS).unwrap();
    d.set_display3d(&Display3d {
        accel: Accel::Venus,
        render_node: None,
    });
    let xml = d.to_xml();
    assert!(xml.contains("keep-me"), "{xml}");
    assert_eq!(xml.matches("xmlns:qemu=").count(), 1, "{xml}");
    assert_eq!(reparse(&d).display3d().accel, Accel::Venus);
}

#[test]
fn back_to_basic_removes_everything_3d() {
    let mut d = vnc();
    d.set_display3d(&Display3d {
        accel: Accel::Venus,
        render_node: Some("/dev/dri/renderD128".into()),
    });
    d.set_display3d(&Display3d::default());
    let xml = d.to_xml();
    for gone in [
        "egl-headless",
        "accel3d",
        "blob",
        "venus",
        "qemu:override",
        "memfd",
        "memoryBacking",
        "rendernode",
    ] {
        assert!(!xml.contains(gone), "{gone} should be gone: {xml}");
    }
    assert!(xml.contains("type=\"vnc\""), "{xml}");
    assert_eq!(d.display3d(), Display3d::default());
}

#[test]
fn basic_keeps_shared_memory_that_virtiofs_needs() {
    let xml = VNC_VM.replace(
        "<devices>",
        "<memoryBacking><source type='memfd'/><access mode='shared'/></memoryBacking>
  <devices>
    <filesystem type='mount'><driver type='virtiofs'/><source dir='/srv'/><target dir='srv'/></filesystem>",
    );
    let mut d = Domain::parse(&xml).unwrap();
    d.set_display3d(&Display3d::default());
    assert!(d.to_xml().contains("memfd"));
}

#[test]
fn passing_through_a_pci_device_adds_a_managed_hostdev() {
    let mut d = vnc();
    d.add_pci_hostdev("0000:03:00.0").unwrap();
    d.add_pci_hostdev("0000:03:00.1").unwrap();
    // Adding one twice is a no-op.
    d.add_pci_hostdev("0000:03:00.0").unwrap();
    assert_eq!(d.pci_hostdevs(), vec!["0000:03:00.0", "0000:03:00.1"]);
    let xml = d.to_xml();
    assert!(xml.contains("managed=\"yes\""), "{xml}");
    assert!(xml.contains("bus=\"0x03\""), "{xml}");
    assert_eq!(reparse(&d).pci_hostdevs().len(), 2);
}

#[test]
fn a_bad_pci_address_is_refused() {
    let mut d = vnc();
    assert!(matches!(
        d.add_pci_hostdev("03:00"),
        Err(ModelError::BadPciAddress(_))
    ));
    assert!(d.pci_hostdevs().is_empty());
}

#[test]
fn removing_a_pci_device_keeps_the_others() {
    let mut d = Domain::parse(ARCH_BIOS).unwrap();
    d.remove_pci_hostdev("0000:03:00.1");
    assert_eq!(d.pci_hostdevs(), vec!["0000:03:00.0"]);
    d.remove_pci_hostdev("0000:09:00.0");
    assert_eq!(d.pci_hostdevs().len(), 1);
    assert!(d.to_xml().contains("keep-me"));
}

/// libvirt 12.6+ writes the virtio device it picked into the XML. A VM
/// defined while the host's QEMU had no `virtio-vga-gl` keeps the 2D
/// `virtio-vga` it fell back to, which then refuses `venus` ("Property
/// 'virtio-vga.venus' not found"). Switching 3D lets libvirt pick again.
#[test]
fn switching_3d_lets_libvirt_pick_the_3d_display_device_again() {
    let fell_back = "<domain type='kvm'>
  <name>default-ubuntu-gpu-test</name>
  <memory unit='KiB'>4194304</memory>
  <devices>
    <graphics type='vnc' port='-1' autoport='yes'/>
    <video>
      <model type='virtio' heads='1' primary='yes' device='virtio-vga'>
        <acceleration accel3d='yes'/>
      </model>
    </video>
  </devices>
</domain>";
    for accel in [Accel::Venus, Accel::Virgl, Accel::Basic] {
        let mut d = Domain::parse(fell_back).unwrap();
        d.set_display3d(&Display3d {
            accel,
            render_node: None,
        });
        let xml = d.to_xml();
        assert!(!xml.contains("device=\"virtio-vga\""), "{accel:?}: {xml}");
        // A '-gl' device without 3D is refused too.
        assert!(!xml.contains("device="), "{accel:?}: {xml}");
    }
}

const EMULATOR_VM: &str = "<domain type='kvm'>
  <name>ubuntu</name>
  <memory unit='KiB'>4194304</memory>
  <devices>
    <emulator>/usr/bin/qemu-system-x86_64</emulator>
    <graphics type='vnc' port='-1' autoport='yes'/>
    <video><model type='virtio'/></video>
  </devices>
</domain>";

/// Venus's render server is a process QEMU starts, which libvirt's seccomp
/// sandbox (`spawn=deny`) forbids. The host's sandbox stays on: a Venus VM
/// runs QEMU through virt-oxide's wrapper, and a flag in its own XML has
/// the wrapper let QEMU spawn. Everything else libvirt asks of QEMU stays.
#[test]
fn venus_keeps_qemus_sandbox_except_starting_the_render_server() {
    let mut d = Domain::parse(EMULATOR_VM).unwrap();
    d.set_display3d(&Display3d {
        accel: Accel::Venus,
        render_node: None,
    });
    let xml = d.to_xml();
    assert!(
        xml.contains(&format!(
            "<emulator>{}/usr/bin/qemu-system-x86_64</emulator>",
            vo_model::QEMU_WRAPPER_DIR
        )),
        "QEMU runs through the wrapper: {xml}"
    );
    assert!(
        xml.contains(&format!(
            "<qemu:env name=\"{}\" value=\"allow\"",
            vo_model::SANDBOX_SPAWN_ENV
        )),
        "the flag for this VM: {xml}"
    );
    // libvirt's sandbox itself is left to libvirt.
    assert!(!xml.contains("seccomp-sandbox"), "{xml}");
    assert!(!xml.contains("-sandbox"), "{xml}");
    let again = reparse(&d);
    assert_eq!(again.display3d().accel, Accel::Venus);

    // Setting it twice wraps once; virgl and plain 2D need none of it.
    let mut twice = again.clone();
    twice.set_display3d(&again.display3d());
    let xml = twice.to_xml();
    assert_eq!(xml.matches(vo_model::QEMU_WRAPPER_DIR).count(), 1, "{xml}");
    assert_eq!(xml.matches(vo_model::SANDBOX_SPAWN_ENV).count(), 1, "{xml}");
    for accel in [Accel::Virgl, Accel::Basic] {
        let mut d = again.clone();
        d.set_display3d(&Display3d {
            accel,
            render_node: None,
        });
        let xml = d.to_xml();
        assert!(
            xml.contains("<emulator>/usr/bin/qemu-system-x86_64</emulator>"),
            "{accel:?}: QEMU is run directly again: {xml}"
        );
        assert!(
            !xml.contains(vo_model::SANDBOX_SPAWN_ENV),
            "{accel:?}: {xml}"
        );
        assert!(!xml.contains("qemu:commandline"), "{accel:?}: {xml}");
    }
}

/// VMs given Venus by the build before the wrapper (libvirt's sandbox
/// capability dropped, a `-sandbox` of our own) move to the wrapper.
#[test]
fn venus_vms_from_before_the_wrapper_move_to_it() {
    let old = "<domain type='kvm' xmlns:qemu='http://libvirt.org/schemas/domain/qemu/1.0'>
  <name>old</name>
  <memory unit='KiB'>4194304</memory>
  <devices><emulator>/usr/bin/qemu-system-x86_64</emulator><graphics type='vnc' port='-1' autoport='yes'/></devices>
  <qemu:commandline>
    <qemu:arg value='-sandbox'/>
    <qemu:arg value='on,obsolete=deny,elevateprivileges=deny,resourcecontrol=deny'/>
  </qemu:commandline>
  <qemu:capabilities><qemu:del capability='seccomp-sandbox'/></qemu:capabilities>
</domain>";
    let mut d = Domain::parse(old).unwrap();
    d.set_venus_sandbox(true);
    let xml = d.to_xml();
    assert!(!xml.contains("seccomp-sandbox"), "{xml}");
    assert!(!xml.contains("-sandbox"), "{xml}");
    assert!(!xml.contains("qemu:capabilities"), "{xml}");
    assert!(xml.contains(vo_model::SANDBOX_SPAWN_ENV), "{xml}");
}

/// QEMU arguments, environment and capability changes made by hand, and an
/// emulator of the admin's choosing, stay when Venus comes and goes.
#[test]
fn venus_leaves_hand_made_qemu_arguments_alone() {
    let own = "<domain type='kvm' xmlns:qemu='http://libvirt.org/schemas/domain/qemu/1.0'>
  <name>tuned</name>
  <memory unit='KiB'>4194304</memory>
  <devices><emulator>/opt/qemu/bin/qemu-system-x86_64</emulator><graphics type='vnc' port='-1' autoport='yes'/></devices>
  <qemu:commandline><qemu:arg value='-overcommit'/><qemu:arg value='cpu-pm=on'/><qemu:env name='MESA_DEBUG' value='1'/></qemu:commandline>
  <qemu:capabilities><qemu:add capability='blockdev'/></qemu:capabilities>
</domain>";
    let mut d = Domain::parse(own).unwrap();
    d.set_display3d(&Display3d {
        accel: Accel::Venus,
        render_node: None,
    });
    assert!(
        d.to_xml().contains(&format!(
            "{}/opt/qemu/bin/qemu-system-x86_64",
            vo_model::QEMU_WRAPPER_DIR
        )),
        "{}",
        d.to_xml()
    );
    d.set_display3d(&Display3d::default());
    let xml = d.to_xml();
    assert!(xml.contains("cpu-pm=on"), "{xml}");
    assert!(xml.contains("MESA_DEBUG"), "{xml}");
    assert!(xml.contains("capability=\"blockdev\""), "{xml}");
    assert!(
        xml.contains("<emulator>/opt/qemu/bin/qemu-system-x86_64</emulator>"),
        "{xml}"
    );
    assert!(!xml.contains(vo_model::SANDBOX_SPAWN_ENV), "{xml}");
}

const SPICE_VIRGL: &str = "<domain type='kvm'>
  <name>ubuntu</name>
  <devices>
    <graphics type='spice' port='-1' autoport='yes'>
      <listen type='address' address='127.0.0.1'/>
      <image compression='off'/>
    </graphics>
    <video><model type='virtio'><acceleration accel3d='yes'/></model></video>
    <graphics type='egl-headless'><gl rendernode='/dev/dri/renderD128'/></graphics>
  </devices>
</domain>";

/// SPICE OpenGL draws on SPICE's own socket (a local one: GPU buffers
/// can't cross a network), in place of egl-headless; off puts it back.
#[test]
fn spice_opengl_draws_3d_on_spices_own_local_socket_and_switches_back() {
    let mut d = Domain::parse(SPICE_VIRGL).unwrap();
    assert!(!d.spice_gl());
    assert!(d.set_spice_gl(true));
    let xml = d.to_xml();
    assert!(d.spice_gl(), "{xml}");
    assert!(!xml.contains("egl-headless"), "{xml}");
    assert!(xml.contains("<listen type=\"none\""), "{xml}");
    assert!(!xml.contains("127.0.0.1"), "{xml}");
    assert!(!xml.contains("autoport"), "{xml}");
    assert!(
        xml.contains("<image compression=\"off\""),
        "the rest stays: {xml}"
    );
    assert_eq!(
        reparse(&d).display3d(),
        virgl(Some("/dev/dri/renderD128")),
        "{xml}"
    );
    assert!(reparse(&d).spice_gl());

    assert!(d.set_spice_gl(false));
    let xml = d.to_xml();
    assert!(!d.spice_gl(), "{xml}");
    assert_eq!(xml.matches("egl-headless").count(), 1, "{xml}");
    assert!(xml.contains("address=\"127.0.0.1\""), "{xml}");
    assert!(xml.contains("autoport=\"yes\""), "{xml}");
    assert!(!xml.contains("type=\"none\""), "{xml}");
    assert_eq!(reparse(&d).display3d(), virgl(Some("/dev/dri/renderD128")));
}

#[test]
fn spice_opengl_needs_3d_and_a_spice_display() {
    let mut basic =
        Domain::parse(&SPICE_VIRGL.replace("<acceleration accel3d='yes'/>", "")).unwrap();
    assert!(!basic.set_spice_gl(true));
    assert!(!basic.spice_gl());
    let mut vnc = vnc();
    vnc.set_display3d(&virgl(None));
    assert!(!vnc.set_spice_gl(true));
    assert!(!vnc.spice_gl());
}

/// Changing 3D (or the render node) keeps SPICE OpenGL out: set_display3d
/// always renders off-screen, and the switch goes on after it.
#[test]
fn changing_the_render_node_keeps_spice_opengl_on_the_new_node() {
    let mut d = Domain::parse(SPICE_VIRGL).unwrap();
    d.set_spice_gl(true);
    d.set_display3d(&virgl(Some("/dev/dri/renderD129")));
    d.set_spice_gl(true);
    let xml = d.to_xml();
    assert!(d.spice_gl(), "{xml}");
    assert!(!xml.contains("egl-headless"), "{xml}");
    assert_eq!(xml.matches("<listen").count(), 1, "{xml}");
    assert_eq!(d.display3d(), virgl(Some("/dev/dri/renderD129")));
}
