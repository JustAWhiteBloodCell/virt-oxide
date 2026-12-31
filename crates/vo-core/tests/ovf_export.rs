//! File > Export to OVF: a VM becomes an .ova (or an .ovf with its disks
//! beside it) that VMware, VirtualBox and virt-oxide itself can import.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use vo_core::firmware::FirmwareCaps;
use vo_core::new_vm::NewVm;
use vo_core::osinfo::OsDb;
use vo_core::ova;
use vo_core::ovf::{self, DiskConverter, ExportDisk};
use vo_core::vmx::VmxConfig;
use vo_libvirt::FakeHypervisor;
use vo_model::{Firmware, PowerState};

const XML: &str = include_str!("fixtures/ovf/debian-export.xml");

fn caps() -> FirmwareCaps {
    FirmwareCaps {
        uefi: true,
        secure_boot: true,
        machine: "pc-q35-10.1".into(),
        arch: "x86_64".into(),
        efi_code: None,
        efi_vars_template: None,
        kvm: true,
        spice: true,
        vnc: true,
        video_models: Vec::new(),
        cpu_models: Vec::new(),
        passthrough_migratable: true,
        driver: vo_core::connection::Driver::Qemu,
    }
}

/// Stands in for qemu-img: "converts" by copying, and remembers what it
/// was given.
#[derive(Default)]
struct Copier(RefCell<Vec<(PathBuf, String)>>);

impl DiskConverter for Copier {
    fn to_vmdk(&self, src: &Path, format: &str, out: &Path) -> std::io::Result<u64> {
        self.0
            .borrow_mut()
            .push((src.to_path_buf(), format.to_owned()));
        std::fs::copy(src, out)?;
        Ok(20 << 30)
    }
}

fn host(state: PowerState) -> FakeHypervisor {
    FakeHypervisor::new("qemu+ssh://will@nas/system")
        .with_pool("default", "/var/lib/libvirt/images", 100 << 30)
        .with_volume("default", "debian.qcow2", "qcow2", 20 << 30, 3 << 30)
        .with_volume("default", "debian-data.img", "raw", 8 << 30, 8 << 30)
        .with_domain(XML, state)
}

fn temp(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("vo-export-{tag}-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn tar_names(path: &Path) -> Vec<String> {
    let mut a = tar::Archive::new(std::fs::File::open(path).unwrap());
    a.entries()
        .unwrap()
        .map(|e| e.unwrap().path().unwrap().to_string_lossy().into_owned())
        .collect()
}

#[test]
fn an_exported_vm_reads_back_as_the_same_vm() {
    let disks = [
        ExportDisk {
            file: "Debian-disk1.vmdk".into(),
            capacity: 20 << 30,
            size: 3 << 30,
        },
        ExportDisk {
            file: "Debian-disk2.vmdk".into(),
            capacity: 8 << 30,
            size: 1 << 20,
        },
    ];
    let text = ovf::descriptor(XML, &disks).unwrap();
    let c = VmxConfig::from_ovf(&text, "/cache/debian").unwrap();
    assert_eq!(c.name, "Debian & friends");
    assert_eq!(c.guest_os, "debian12-64");
    assert_eq!(c.vcpus, 4);
    assert_eq!(c.memory_mib, 4096);
    assert!(c.efi && c.secure_boot);
    assert_eq!(
        c.disks,
        [
            "/cache/debian/Debian-disk1.vmdk",
            "/cache/debian/Debian-disk2.vmdk"
        ],
        "hard disks only, not the CD"
    );
    let models: Vec<&str> = c.nics.iter().map(|n| n.model.as_str()).collect();
    assert_eq!(models, ["vmxnet3", "e1000e"], "virtio is vmxnet3 to VMware");
    let conns: Vec<&str> = c.nics.iter().map(|n| n.connection.as_str()).collect();
    assert_eq!(conns, ["nat", "bridged"]);

    // Imported again, it is the VM it was.
    let vm = NewVm::from_vmx(&c, &OsDb::builtin(), &caps(), &[]);
    assert!(vm.os.short_id.starts_with("debian"), "{}", vm.os.short_id);
    assert_eq!(vm.firmware, Firmware::Uefi { secure_boot: true });
    assert_eq!(vm.nic_model, "virtio");
    assert_eq!(vm.extra_nics, ["e1000e"]);
}

#[test]
fn the_descriptor_is_what_vmware_and_virtualbox_expect() {
    let disks = [ExportDisk {
        file: "Debian-disk1.vmdk".into(),
        capacity: 21474836480,
        size: 3221225472,
    }];
    let text = ovf::descriptor(XML, &disks).unwrap();
    for want in [
        r#"<Envelope xmlns="http://schemas.dmtf.org/ovf/envelope/1""#,
        r#"<File ovf:href="Debian-disk1.vmdk" ovf:id="file1" ovf:size="3221225472"/>"#,
        r#"ovf:capacity="21474836480" ovf:capacityAllocationUnits="byte""#,
        "vmdk.html#streamOptimized",
        r#"<OperatingSystemSection ovf:id="96" vmw:osType="debian12_64Guest">"#,
        "<vssd:VirtualSystemType>vmx-14</vssd:VirtualSystemType>",
        "<rasd:ResourceSubType>vmware.sata.ahci</rasd:ResourceSubType>",
        "<rasd:HostResource>ovf:/disk/vmdisk1</rasd:HostResource>",
        "<Annotation>Build box for the nightly images</Annotation>",
        r#"vmw:key="firmware" vmw:value="efi""#,
        r#"<Name>Debian &amp; friends</Name>"#,
    ] {
        assert!(text.contains(want), "missing {want} in\n{text}");
    }
    xmltree::Element::parse(text.as_bytes()).expect("well-formed XML");
}

#[test]
fn every_os_exported_is_recognised_on_import() {
    let db =
        OsDb::load_dir(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/osinfo-db"))
            .unwrap();
    for (libosinfo, family) in [
        ("http://microsoft.com/win/11", "win11"),
        ("http://microsoft.com/win/10", "win10"),
        ("http://microsoft.com/win/2k22", "win2k22"),
        ("http://microsoft.com/win/2k19", "win2k19"),
        ("http://microsoft.com/win/2k16", "win2k16"),
        ("http://microsoft.com/win/7", "win7"),
        ("http://microsoft.com/win/xp", "winxp"),
        ("http://debian.org/debian/12", "debian12"),
        ("http://redhat.com/rhel/9.4", "rhel9"),
        ("http://ubuntu.com/ubuntu/24.04", "ubuntu"),
        ("http://fedoraproject.org/fedora/41", "fedora"),
        ("http://opensuse.org/opensuse/15.6", "opensuse"),
        ("http://freebsd.org/freebsd/14.1", "freebsd"),
        ("http://archlinux.org/archlinux/rolling", "linux"),
    ] {
        let (_, vmw) = ovf::guest_os(Some(libosinfo));
        // As the importer reads vmw:osType.
        let guest = vmw
            .to_ascii_lowercase()
            .trim_end_matches("guest")
            .replace('_', "-");
        let id = VmxConfig::osinfo_id(&db, &guest)
            .unwrap_or_else(|| panic!("{libosinfo} → {vmw} isn't known on import"));
        assert!(id.starts_with(family), "{libosinfo} → {vmw} → {id}");
    }
    assert_eq!(ovf::guest_os(None).1, "otherGuest64");
}

#[test]
fn export_writes_an_ova_with_the_descriptor_first_and_a_manifest_that_checks_out() {
    let dir = temp("ova");
    let mut hv = host(PowerState::ShutOff);
    let conv = Copier::default();
    let seen = RefCell::new(Vec::new());
    let dest = dir.join("Debian.ova");
    ovf::export(&mut hv, false, "Debian & friends", &dest, &conv, &|s| {
        seen.borrow_mut().push(s)
    })
    .unwrap();
    assert_eq!(
        tar_names(&dest),
        [
            "Debian.ovf",
            "Debian.mf",
            "Debian-disk1.vmdk",
            "Debian-disk2.vmdk"
        ]
    );
    // A remote host's disks come through libvirt, in their own formats.
    assert_eq!(
        hv.downloads(),
        [
            "/var/lib/libvirt/images/debian.qcow2",
            "/var/lib/libvirt/images/debian-data.img"
        ]
    );
    let formats: Vec<String> = conv.0.borrow().iter().map(|(_, f)| f.clone()).collect();
    assert_eq!(formats, ["qcow2", "raw"]);
    assert_eq!(
        *seen.borrow(),
        [
            "Exporting Debian & friends: disk 1 of 2…",
            "Exporting Debian & friends: disk 2 of 2…",
            "Exporting Debian & friends: writing the package…"
        ]
    );
    // Only the package is left behind.
    let left: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left, ["Debian.ova"]);

    // virt-oxide reads it back, manifest checked.
    let pkg = ova::read(&dest).unwrap();
    ova::unpack(&dest, &pkg.files, &dir.join("unpacked")).unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join("unpacked/Debian-disk2.vmdk")).unwrap(),
        format!("raw image debian-data.img, {} bytes", 8u64 << 30)
    );
    let mf = {
        let mut a = tar::Archive::new(std::fs::File::open(&dest).unwrap());
        let mut e = a.entries().unwrap().nth(1).unwrap().unwrap();
        let mut s = String::new();
        std::io::Read::read_to_string(&mut e, &mut s).unwrap();
        s
    };
    assert_eq!(mf.lines().count(), 3, "{mf}");
    assert!(mf.lines().all(|l| l.starts_with("SHA256(")), "{mf}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn export_to_an_ovf_puts_the_files_beside_it() {
    let dir = temp("ovf");
    let mut hv = host(PowerState::ShutOff);
    let dest = dir.join("Debian.ovf");
    ovf::export(
        &mut hv,
        false,
        "Debian & friends",
        &dest,
        &Copier::default(),
        &|_| {},
    )
    .unwrap();
    let mut left: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    assert_eq!(
        left,
        [
            "Debian-disk1.vmdk",
            "Debian-disk2.vmdk",
            "Debian.mf",
            "Debian.ovf"
        ]
    );
    let pkg = ova::read(&dest).unwrap();
    ova::unpack(&dest, &pkg.files, &dir.join("unpacked")).unwrap();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn disks_this_computer_can_read_are_converted_where_they_are() {
    let dir = temp("local");
    let disk = dir.join("debian.qcow2");
    std::fs::write(&disk, b"QFI\xfb local").unwrap();
    let xml = XML
        .replace("/var/lib/libvirt/images/debian.qcow2", &disk.to_string_lossy())
        .replace(
            "<disk type='file' device='disk'>\n      <driver name='qemu' type='raw'/>\n      <source file='/var/lib/libvirt/images/debian-data.img'/>\n      <target dev='vdb' bus='virtio'/>\n    </disk>",
            "",
        );
    let mut hv = FakeHypervisor::new("qemu:///system").with_domain(&xml, PowerState::ShutOff);
    let conv = Copier::default();
    ovf::export(
        &mut hv,
        true,
        "Debian & friends",
        &dir.join("out.ova"),
        &conv,
        &|_| {},
    )
    .unwrap();
    assert!(hv.downloads().is_empty());
    assert_eq!(conv.0.borrow()[0].0, disk);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_running_vm_is_not_exported() {
    let dir = temp("running");
    let mut hv = host(PowerState::Running);
    let err = ovf::export(
        &mut hv,
        false,
        "Debian & friends",
        &dir.join("x.ova"),
        &Copier::default(),
        &|_| {},
    )
    .unwrap_err();
    assert!(err.to_string().contains("Shut it down first"), "{err}");
    assert!(
        std::fs::read_dir(&dir).unwrap().next().is_none(),
        "nothing written"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_failed_export_leaves_nothing_half_written() {
    struct Fails;
    impl DiskConverter for Fails {
        fn to_vmdk(&self, _: &Path, _: &str, out: &Path) -> std::io::Result<u64> {
            std::fs::write(out, b"half")?;
            Err(std::io::Error::other("qemu-img: No space left on device"))
        }
    }
    for name in ["x.ova", "x.ovf"] {
        let dir = temp(&format!("fail-{name}"));
        let mut hv = host(PowerState::ShutOff);
        let err = ovf::export(
            &mut hv,
            false,
            "Debian & friends",
            &dir.join(name),
            &Fails,
            &|_| {},
        )
        .unwrap_err();
        assert!(err.to_string().contains("No space left"), "{err}");
        let left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert!(left.is_empty(), "{name}: left {left:?}");
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[test]
fn a_snapshot_layered_disk_on_another_computer_says_why_it_cant_go() {
    let xml = XML.replace(
        "<source file='/var/lib/libvirt/images/debian.qcow2'/>",
        "<source file='/var/lib/libvirt/images/debian.qcow2'/>\n      <backingStore type='file'><format type='qcow2'/><source file='/var/lib/libvirt/images/debian-base.qcow2'/></backingStore>",
    );
    let dir = temp("layered");
    let mut hv = FakeHypervisor::new("qemu+ssh://nas/system")
        .with_pool("default", "/var/lib/libvirt/images", 100 << 30)
        .with_volume("default", "debian.qcow2", "qcow2", 20 << 30, 3 << 30)
        .with_domain(&xml, PowerState::ShutOff);
    let err = ovf::export(
        &mut hv,
        false,
        "Debian & friends",
        &dir.join("x.ova"),
        &Copier::default(),
        &|_| {},
    )
    .unwrap_err();
    assert!(err.to_string().contains("snapshots"), "{err}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_name_without_ova_or_ovf_becomes_an_ova() {
    assert_eq!(
        ovf::export_path(Path::new("/h/Debian")),
        Path::new("/h/Debian.ova")
    );
    assert_eq!(
        ovf::export_path(Path::new("/h/Debian.OVF")),
        Path::new("/h/Debian.OVF")
    );
    assert_eq!(
        ovf::export_path(Path::new("/h/Deb.ian.ova")),
        Path::new("/h/Deb.ian.ova")
    );
    assert!(ovf::is_ova(Path::new("/h/Debian.ova")));
    assert!(!ovf::is_ova(Path::new("/h/Debian.ovf")));
}

#[test]
fn qemu_img_info_gives_the_virtual_size() {
    // As qemu-img 8+ writes it: the file under the image has a size too.
    let json = r#"{
    "children": [
        {
            "name": "file",
            "info": {
                "children": [],
                "virtual-size": 196608,
                "filename": "Debian-disk1.vmdk",
                "format": "file"
            }
        }
    ],
    "virtual-size": 21474836480,
    "filename": "Debian-disk1.vmdk",
    "format": "vmdk",
    "format-specific": {
        "type": "vmdk",
        "data": {
            "create-type": "streamOptimized",
            "extents": [{"compressed": true, "virtual-size": 21474836480}]
        }
    }
}"#;
    assert_eq!(ovf::virtual_size(json), Some(21474836480));
    assert_eq!(ovf::virtual_size("{}"), None);
}
