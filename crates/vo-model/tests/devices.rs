//! Editing disks, CD/DVD media and network adapters.

use vo_model::{
    DiskBus, DiskDevice, Domain, FolderDriver, Interface, ModelError, NetSource, NewDisk,
};

const ARCH_BIOS: &str = include_str!("fixtures/arch-gpu-bios.xml");
const WIN11_UEFI: &str = include_str!("fixtures/win11-uefi.xml");

fn arch() -> Domain {
    Domain::parse(ARCH_BIOS).unwrap()
}

#[test]
fn adding_a_disk_picks_the_next_free_name_on_its_bus() {
    let mut d = arch();
    let t = d.add_disk(&NewDisk::file(
        "/var/lib/libvirt/images/data.qcow2",
        DiskBus::Virtio,
    ));
    assert_eq!(t, "vdb");
    let t = d.add_disk(&NewDisk::file("/srv/scratch.raw", DiskBus::Sata));
    assert_eq!(t, "sda");
    let disks = d.disks();
    assert_eq!(disks.len(), 4);
    assert_eq!(disks[2].target, "vdb");
    assert_eq!(
        disks[2].source.as_deref(),
        Some("/var/lib/libvirt/images/data.qcow2")
    );
    assert_eq!(disks[2].device, DiskDevice::Disk);
    // The driver type follows the file: qcow2 or raw.
    let xml = d.to_xml();
    assert!(xml.contains("type=\"qcow2\""));
    assert!(xml.contains("dev=\"sda\""));
    // And it survives libvirt-style reparsing.
    assert_eq!(Domain::parse(&xml).unwrap().disks().len(), 4);
}

#[test]
fn adding_a_cd_drive_makes_it_read_only_and_empty_if_no_media() {
    let mut d = Domain::parse(WIN11_UEFI).unwrap();
    let t = d.add_disk(&NewDisk::cdrom(None, DiskBus::Sata));
    assert_eq!(t, "sdb", "sda is taken by the system disk");
    let cd = d.disks().into_iter().find(|x| x.target == "sdb").unwrap();
    assert_eq!(cd.device, DiskDevice::Cdrom);
    assert_eq!(cd.source, None);
    assert!(d.to_xml().contains("<readonly"));
}

#[test]
fn inserting_and_ejecting_cd_media() {
    let mut d = arch();
    d.set_media("hdc", None).unwrap();
    assert_eq!(d.disks()[1].source, None, "ejected");
    d.set_media("hdc", Some("/isos/fedora.iso")).unwrap();
    assert_eq!(d.disks()[1].source.as_deref(), Some("/isos/fedora.iso"));
    assert!(matches!(
        d.set_media("hdz", None),
        Err(ModelError::NoSuchDisk(_))
    ));
}

#[test]
fn removing_a_disk_keeps_everything_else() {
    let mut d = arch();
    d.remove_disk("hdc").unwrap();
    assert_eq!(d.disks().len(), 1);
    assert!(d.to_xml().contains("keep-me"), "unknown XML survives");
    assert!(matches!(
        d.remove_disk("hdc"),
        Err(ModelError::NoSuchDisk(_))
    ));
}

#[test]
fn reads_network_adapters() {
    let d = arch();
    assert_eq!(
        d.interfaces(),
        vec![Interface {
            source: NetSource::Network("default".into()),
            model: Some("virtio".into()),
            mac: None,
            link_up: true,
        }]
    );
    assert!(Domain::parse(WIN11_UEFI).unwrap().interfaces().is_empty());
}

#[test]
fn changing_an_adapters_connection_and_model() {
    let mut d = arch();
    d.set_interface(
        0,
        &Interface {
            source: NetSource::Bridge("br0".into()),
            model: Some("e1000e".into()),
            mac: None,
            link_up: false,
        },
    )
    .unwrap();
    let xml = d.to_xml();
    let d = Domain::parse(&xml).unwrap();
    assert_eq!(d.interfaces()[0].source, NetSource::Bridge("br0".into()));
    assert_eq!(d.interfaces()[0].model.as_deref(), Some("e1000e"));
    assert!(!d.interfaces()[0].link_up);
    assert!(xml.contains("type=\"bridge\""));
    assert!(!xml.contains("network=\"default\""), "old source replaced");
}

#[test]
fn adding_and_removing_adapters() {
    let mut d = Domain::parse(WIN11_UEFI).unwrap();
    d.add_interface(&Interface::nat());
    d.add_interface(&Interface {
        source: NetSource::Direct("enp5s0".into()),
        model: Some("virtio".into()),
        mac: None,
        link_up: true,
    });
    let nics = d.interfaces();
    assert_eq!(nics.len(), 2);
    assert_eq!(nics[0].source, NetSource::Network("default".into()));
    assert_eq!(nics[1].source, NetSource::Direct("enp5s0".into()));
    d.remove_interface(0).unwrap();
    assert_eq!(d.interfaces().len(), 1);
    assert!(d.remove_interface(5).is_err());
}

#[test]
fn a_user_mode_adapter_and_unknown_kinds_are_kept() {
    let xml = ARCH_BIOS.replace(
        "<interface type='network'>\n      <source network='default'/>",
        "<interface type='user'>\n      <mac address='52:54:00:aa:bb:cc'/>",
    );
    let d = Domain::parse(&xml).unwrap();
    assert_eq!(d.interfaces()[0].source, NetSource::User);
    assert_eq!(d.interfaces()[0].mac.as_deref(), Some("52:54:00:aa:bb:cc"));
    let vdpa = ARCH_BIOS.replace("<interface type='network'>", "<interface type='vdpa'>");
    let d = Domain::parse(&vdpa).unwrap();
    assert_eq!(d.interfaces()[0].source, NetSource::Other("vdpa".into()));
}

#[test]
fn changing_an_adapter_keeps_its_mac() {
    let xml = ARCH_BIOS.replace(
        "<source network='default'/>",
        "<mac address='52:54:00:12:34:56'/><source network='default'/>",
    );
    let mut d = Domain::parse(&xml).unwrap();
    let mut nic = d.interfaces()[0].clone();
    nic.source = NetSource::Network("isolated".into());
    d.set_interface(0, &nic).unwrap();
    assert_eq!(d.interfaces()[0].mac.as_deref(), Some("52:54:00:12:34:56"));
    assert_eq!(
        d.interfaces()[0].source,
        NetSource::Network("isolated".into())
    );
}

#[test]
fn image_formats_come_from_the_file_name() {
    use vo_model::image_format;
    assert_eq!(image_format("/v/a.qcow2"), "qcow2");
    assert_eq!(image_format("/v/Windows 11.VMDK"), "vmdk");
    assert_eq!(image_format("/v/box.vdi"), "vdi");
    assert_eq!(image_format("/v/hv.vhdx"), "vhdx");
    assert_eq!(image_format("/v/old.vhd"), "vpc");
    assert_eq!(image_format("/v/disk.img"), "raw");
    assert_eq!(image_format("/dev/sdb"), "raw");
}

#[test]
fn disk_files_include_the_images_under_snapshot_overlays() {
    let xml = "<domain type='kvm'><name>win11</name><devices>\
        <disk type='file' device='disk'>\
          <source file='/img/win11.Before-update.qcow2' index='6'/>\
          <backingStore type='file' index='3'><format type='qcow2'/>\
            <source file='/img/win11.qcow2'/><backingStore/></backingStore>\
          <target dev='sda' bus='sata'/></disk>\
        <disk type='file' device='cdrom'><source file='/isos/install.iso'/>\
          <target dev='sdb' bus='sata'/></disk>\
        <disk type='file' device='cdrom'><target dev='sdc' bus='sata'/></disk>\
        </devices></domain>";
    let d = vo_model::Domain::parse(xml).unwrap();
    let files: Vec<(String, bool)> = d
        .disk_files()
        .into_iter()
        .map(|f| (f.path, f.backing))
        .collect();
    assert_eq!(
        files,
        [
            ("/img/win11.Before-update.qcow2".to_owned(), false),
            ("/img/win11.qcow2".to_owned(), true),
            ("/isos/install.iso".to_owned(), false),
        ]
    );
}

const SPICE_VM: &str = "<domain type='kvm'>
  <name>fedora</name>
  <devices>
    <graphics type='spice' autoport='yes'><listen type='address'/><image compression='off'/></graphics>
    <video><model type='virtio' heads='1' primary='yes'/></video>
  </devices>
</domain>";

#[test]
fn displays_lists_graphics_types_in_order() {
    let d = Domain::parse(SPICE_VM).unwrap();
    assert_eq!(d.displays(), vec!["spice"]);
    assert_eq!(d.vnc_display_index(), None);
    assert_eq!(arch().displays(), vec!["spice"]);
}

#[test]
fn adding_a_vnc_display_keeps_spice_and_is_idempotent() {
    let mut d = Domain::parse(SPICE_VM).unwrap();
    d.add_vnc_display();
    d.add_vnc_display();
    assert_eq!(d.displays(), vec!["spice", "vnc"]);
    assert_eq!(d.vnc_display_index(), Some(1));
    let xml = d.to_xml();
    assert!(xml.contains("autoport=\"yes\""), "{xml}");
    assert!(xml.contains("compression"), "SPICE settings stay: {xml}");
    assert_eq!(
        Domain::parse(&xml).unwrap().displays(),
        vec!["spice", "vnc"]
    );
}

#[test]
fn a_vm_without_a_display_gets_one() {
    let mut d = Domain::parse(WIN11_UEFI).unwrap();
    assert!(d.displays().is_empty());
    d.add_vnc_display();
    assert_eq!(d.vnc_display_index(), Some(0));
    assert!(d.has_video(), "a display comes with a video adapter");
    let mut headless = Domain::parse(&WIN11_UEFI.replace(
        "</devices>",
        "<video><model type='none'/></video></devices>",
    ))
    .unwrap();
    assert!(!headless.has_video());
    headless.add_vnc_display();
    assert!(headless.has_video());
    assert_eq!(headless.to_xml().matches("<video>").count(), 1);
}

#[test]
fn usb_devices_pass_through_by_vendor_and_product() {
    let mut d = arch();
    assert!(d.usb_hostdevs().is_empty());
    d.add_usb_hostdev(0x046d, 0xc52b);
    d.add_usb_hostdev(0x046d, 0xc52b); // once is enough
    d.add_usb_hostdev(0x1050, 0x0407);
    assert_eq!(d.usb_hostdevs(), [(0x046d, 0xc52b), (0x1050, 0x0407)]);
    let xml = d.to_xml();
    assert!(xml.contains("<vendor id=\"0x046d\" />"), "{xml}");
    assert!(xml.contains("<product id=\"0xc52b\" />"), "{xml}");
    // PCI passthrough is a separate list.
    assert_eq!(
        d.pci_hostdevs(),
        Domain::parse(ARCH_BIOS).unwrap().pci_hostdevs()
    );
    d.remove_usb_hostdev(0x046d, 0xc52b);
    assert_eq!(d.usb_hostdevs(), [(0x1050, 0x0407)]);
    assert_eq!(Domain::parse(&d.to_xml()).unwrap(), d);
}

#[test]
fn shared_folders_are_virtiofs_with_shared_memory() {
    let mut d = arch();
    assert!(d.shared_folders().is_empty());
    d.add_shared_folder("/home/will/projects", "projects", FolderDriver::Virtiofs);
    d.add_shared_folder("/srv/media", "media", FolderDriver::Virtiofs);
    let folders = d.shared_folders();
    assert_eq!(folders.len(), 2);
    assert_eq!(folders[0].source, "/home/will/projects");
    assert_eq!(folders[0].tag, "projects");
    assert_eq!(folders[0].driver, FolderDriver::Virtiofs);
    let xml = d.to_xml();
    assert!(xml.contains("<driver type=\"virtiofs\" />"), "{xml}");
    // virtiofs needs the guest's memory shared with virtiofsd.
    assert!(xml.contains("<source type=\"memfd\" />"), "{xml}");
    assert!(xml.contains("<access mode=\"shared\" />"), "{xml}");
    d.remove_shared_folder("projects");
    assert_eq!(d.shared_folders().len(), 1);
    assert!(d.to_xml().contains("memfd"), "still one folder");
    d.remove_shared_folder("media");
    assert!(!d.to_xml().contains("memoryBacking"), "{}", d.to_xml());
    assert_eq!(Domain::parse(&d.to_xml()).unwrap(), d);
}

#[test]
fn folders_can_be_shared_over_9p_without_shared_memory() {
    let mut d = arch();
    d.add_shared_folder("/home/will/projects", "projects", FolderDriver::NineP);
    let folders = d.shared_folders();
    assert_eq!(folders.len(), 1);
    assert_eq!(folders[0].source, "/home/will/projects");
    assert_eq!(folders[0].tag, "projects");
    assert_eq!(folders[0].driver, FolderDriver::NineP);
    let xml = d.to_xml();
    // QEMU runs as its own user: "mapped" keeps the guest's owners and
    // modes in xattrs instead of needing root to chown.
    assert!(xml.contains("accessmode=\"mapped\""), "{xml}");
    assert!(!xml.contains("virtiofs"), "{xml}");
    // 9p is served by QEMU itself: the guest's memory needn't be shared.
    assert!(!xml.contains("memoryBacking"), "{xml}");
    assert_eq!(Domain::parse(&xml).unwrap(), d);

    // Both kinds side by side; removing the virtiofs one drops the shared
    // memory, which only it needed.
    d.add_shared_folder("/srv/media", "media", FolderDriver::Virtiofs);
    assert!(d.to_xml().contains("memfd"));
    d.remove_shared_folder("media");
    assert!(!d.to_xml().contains("memoryBacking"), "{}", d.to_xml());
    d.remove_shared_folder("projects");
    assert!(d.shared_folders().is_empty());
    assert!(!d.to_xml().contains("filesystem"), "{}", d.to_xml());
}

#[test]
fn a_bhyve_vm_shares_folders_over_9p_passthrough() {
    // bhyve's virtio-9p takes only accessmode="passthrough", and only
    // when it's spelled out.
    let mut d = Domain::parse(include_str!("fixtures/bhyve-uefi.xml")).unwrap();
    d.add_shared_folder("/usr/home/will/src", "src", FolderDriver::NineP);
    let xml = d.to_xml();
    assert!(xml.contains("accessmode=\"passthrough\""), "{xml}");
    assert!(!xml.contains("mapped"), "{xml}");
    assert!(!xml.contains("<driver type="), "{xml}");
    assert_eq!(d.shared_folders()[0].driver, FolderDriver::NineP);
}

#[test]
fn nine_p_folders_made_elsewhere_are_listed() {
    // As virt-manager and virsh write them: no driver, or driver path.
    let xml = ARCH_BIOS.replace(
        "</devices>",
        "<filesystem type='mount' accessmode='passthrough'>\
           <source dir='/a'/><target dir='a'/></filesystem>\
         <filesystem type='mount' accessmode='mapped'><driver type='path' wrpolicy='immediate'/>\
           <source dir='/b'/><target dir='b'/><readonly/></filesystem>\
         <filesystem type='ram'><source usage='1024'/><target dir='/tmp'/></filesystem>\
         </devices>",
    );
    let d = Domain::parse(&xml).unwrap();
    let folders = d.shared_folders();
    let got: Vec<(&str, FolderDriver)> =
        folders.iter().map(|f| (f.tag.as_str(), f.driver)).collect();
    assert_eq!(
        got,
        [("a", FolderDriver::NineP), ("b", FolderDriver::NineP)]
    );
}

#[test]
fn a_shared_folder_can_be_renamed() {
    let mut d = arch();
    d.add_shared_folder("/home/will/projects", "projects", FolderDriver::Virtiofs);
    d.add_shared_folder("/srv/media", "media", FolderDriver::NineP);
    assert!(d.rename_shared_folder("projects", "work"));
    let folders = d.shared_folders();
    assert_eq!(folders[0].tag, "work");
    assert_eq!(folders[0].source, "/home/will/projects");
    assert_eq!(folders[0].driver, FolderDriver::Virtiofs);
    assert!(
        d.to_xml().contains("<target dir=\"work\" />"),
        "{}",
        d.to_xml()
    );
    // A name another folder has, or one the guest can't mount by, is refused.
    assert!(!d.rename_shared_folder("work", "media"));
    assert!(!d.rename_shared_folder("work", "my work"));
    assert!(!d.rename_shared_folder("work", ""));
    assert_eq!(d.shared_folders()[0].tag, "work");
    // Keeping its own name is fine.
    assert!(d.rename_shared_folder("work", "work"));
    assert_eq!(Domain::parse(&d.to_xml()).unwrap(), d);
}

#[test]
fn a_folder_name_the_guest_cant_use_is_explained() {
    let mut d = arch();
    d.add_shared_folder("/srv/media", "media", FolderDriver::Virtiofs);
    let problem = |tag: &str, driver| d.folder_tag_problem(tag, driver, None);
    assert_eq!(problem("photos", FolderDriver::Virtiofs), None);
    assert!(problem("", FolderDriver::Virtiofs).is_some());
    assert!(
        problem("my photos", FolderDriver::NineP)
            .unwrap()
            .contains("space")
    );
    assert!(
        problem("media", FolderDriver::NineP)
            .unwrap()
            .contains("media")
    );
    // QEMU's vhost-user-fs takes tags of at most 36 bytes.
    let long = "a".repeat(37);
    assert!(
        problem(&long, FolderDriver::Virtiofs)
            .unwrap()
            .contains("36")
    );
    assert_eq!(problem(&long, FolderDriver::NineP), None);
    // Renaming "media" to itself isn't a clash.
    assert_eq!(
        d.folder_tag_problem("media", FolderDriver::Virtiofs, Some("media")),
        None
    );
}

#[test]
fn a_long_folder_name_is_cut_to_a_tag_virtiofs_takes() {
    let tag = vo_model::folder_tag("/home/will/an extremely long folder name that goes on and on");
    assert!(tag.len() <= 36, "{tag}");
    assert!(tag.starts_with("an_extremely_long"));
}

#[test]
fn a_virtiofs_folder_switches_private_memory_to_shared() {
    // Memory made private elsewhere (virsh, another tool) would leave
    // virtiofs unable to start; adding a folder makes it shared.
    let xml = ARCH_BIOS.replace(
        "<devices>",
        "<memoryBacking><hugepages/><access mode='private'/></memoryBacking><devices>",
    );
    let mut d = Domain::parse(&xml).unwrap();
    assert!(!d.shared_memory());
    d.add_shared_folder("/srv/media", "media", FolderDriver::Virtiofs);
    assert!(d.shared_memory());
    let xml = d.to_xml();
    assert!(xml.contains("<access mode=\"shared\" />"), "{xml}");
    assert!(!xml.contains("private"), "{xml}");
    // Hugepages stay; they back shared memory as well as memfd does.
    assert!(xml.contains("<hugepages />"), "{xml}");
}

#[test]
fn shared_memory_is_needed_by_virtiofs_and_can_be_switched() {
    let mut d = arch();
    assert!(!d.shared_memory());
    assert!(!d.needs_shared_memory());
    d.set_shared_memory(true);
    assert!(d.shared_memory());
    assert!(d.to_xml().contains("memfd"), "{}", d.to_xml());
    d.set_shared_memory(false);
    assert!(!d.shared_memory());
    assert!(!d.to_xml().contains("memoryBacking"), "{}", d.to_xml());
    // 9p doesn't need it; virtiofs does.
    d.add_shared_folder("/a", "a", FolderDriver::NineP);
    assert!(!d.needs_shared_memory());
    d.add_shared_folder("/b", "b", FolderDriver::Virtiofs);
    assert!(d.needs_shared_memory());
    // A VM that has a virtiofs folder but not shared memory (made
    // elsewhere) is told apart, so it can be put right.
    let xml = d.to_xml().replace("<access mode=\"shared\" />", "");
    let made_elsewhere = Domain::parse(&xml).unwrap();
    assert!(made_elsewhere.needs_shared_memory());
    assert!(!made_elsewhere.shared_memory());
}

#[test]
fn numa_cells_that_share_memory_count_as_shared() {
    let xml = ARCH_BIOS.replace(
        "<cpu mode='host-passthrough' check='none' migratable='on'/>",
        "<cpu mode='host-passthrough'><numa>\
           <cell id='0' cpus='0-7' memory='16' unit='GiB' memAccess='shared'/>\
         </numa></cpu>",
    );
    assert!(xml.contains("<numa>"), "the fixture has a <cpu>");
    assert!(Domain::parse(&xml).unwrap().shared_memory());
}

#[test]
fn a_folder_tag_comes_from_its_name() {
    assert_eq!(
        vo_model::folder_tag("/home/will/My Projects/"),
        "My_Projects"
    );
    assert_eq!(vo_model::folder_tag("/"), "share");
}

#[test]
fn guest_integration_devices_switch_on_and_off() {
    use vo_model::Extra;
    let mut d = arch();
    for e in Extra::ALL {
        d.set_extra(e, false);
        assert!(!d.has_extra(e), "{e:?}");
        d.set_extra(e, true);
        d.set_extra(e, true); // once is enough
        assert!(d.has_extra(e), "{e:?}");
    }
    let xml = d.to_xml();
    assert_eq!(xml.matches("type=\"tablet\"").count(), 1, "{xml}");
    assert!(xml.contains("org.qemu.guest_agent.0"));
    assert!(xml.contains("com.redhat.spice.0"));
    assert!(xml.contains("<sound model=\"ich9\""));
    assert!(xml.contains("/dev/urandom"));
    for e in Extra::ALL {
        d.set_extra(e, false);
    }
    let xml = d.to_xml();
    for gone in ["tablet", "guest_agent", "spice.0", "<sound", "<rng"] {
        assert!(!xml.contains(gone), "{gone} in {xml}");
    }
    assert_eq!(Domain::parse(&xml).unwrap(), d);
}

#[test]
fn clipboard_sharing_is_turned_off_on_the_spice_display() {
    let mut d = arch();
    assert!(d.can_share_clipboard(), "arch-gpu has a SPICE display");
    assert!(d.clipboard_shared(), "shared unless switched off");
    d.set_clipboard_shared(false);
    assert!(!d.clipboard_shared());
    let xml = d.to_xml();
    assert!(xml.contains("<clipboard copypaste=\"no\""), "{xml}");
    let back = Domain::parse(&xml).unwrap();
    assert!(!back.clipboard_shared(), "read back from the XML");
    d.set_clipboard_shared(false); // once is enough
    assert_eq!(d.to_xml().matches("<clipboard").count(), 1);
    d.set_clipboard_shared(true);
    assert!(d.clipboard_shared());
    assert!(!d.to_xml().contains("<clipboard"), "{}", d.to_xml());
}

#[test]
fn a_vm_without_spice_has_no_clipboard_to_share() {
    let mut d = Domain::parse(
        "<domain type='kvm'><name>v</name><memory unit='MiB'>512</memory>\
         <devices><graphics type='vnc' port='-1'/></devices></domain>",
    )
    .unwrap();
    assert!(!d.can_share_clipboard());
    d.set_clipboard_shared(false);
    assert!(
        !d.to_xml().contains("<clipboard"),
        "VNC has no such setting"
    );
}

/// A ZFS zvol or LVM volume lives under /dev: QEMU opens it as a block
/// device, and it holds the guest's bytes as they are (raw), whatever its
/// name says. Attached as a file, libvirt refuses to start the VM.
#[test]
fn a_volume_under_dev_is_attached_as_a_raw_block_device() {
    let mut d = arch();
    let t = d.add_disk(&NewDisk::file("/dev/zvol/tank/vm.qcow2", DiskBus::Virtio));
    let xml = d.to_xml();
    let disk = &xml[xml.find("/dev/zvol").unwrap() - 200..xml.find("/dev/zvol").unwrap() + 80];
    assert!(disk.contains("type=\"block\""), "{disk}");
    assert!(disk.contains("dev=\"/dev/zvol/tank/vm.qcow2\""), "{disk}");
    assert!(disk.contains("type=\"raw\""), "{disk}");
    assert!(!disk.contains("file="), "{disk}");
    let again = Domain::parse(&xml).unwrap();
    let added = again.disks().into_iter().find(|x| x.target == t).unwrap();
    assert_eq!(added.source.as_deref(), Some("/dev/zvol/tank/vm.qcow2"));

    // Moving a disk onto one (Settings, changing a new disk's pool) does
    // the same, and back onto a file makes it a file again.
    d.set_media(&t, Some("/dev/vg0/vm")).unwrap();
    let xml = d.to_xml();
    assert!(xml.contains("dev=\"/dev/vg0/vm\""), "{xml}");
    d.set_media(&t, Some("/var/lib/libvirt/images/vm.qcow2"))
        .unwrap();
    let xml = d.to_xml();
    let at = xml.find("images/vm.qcow2").unwrap();
    let disk = &xml[at - 200..at];
    assert!(disk.contains("type=\"file\""), "{disk}");
    assert!(disk.contains("type=\"qcow2\""), "{disk}");
}
