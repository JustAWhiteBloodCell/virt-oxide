//! VM > Save to Folder, and File > Open on what it saved: the VM comes
//! back as it was, and nothing that's there already is touched.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use vo_core::saved_vm::{self, DiskCopier};
use vo_libvirt::{FakeHypervisor, Hypervisor};
use vo_model::{Domain, PowerState};

const NAME: &str = "Debian & friends";
const UUID: &str = "7a1e8c1e-93a5-4a0e-9d3c-5f0c1b2d3e4f";
const NVRAM: &str = "/var/lib/libvirt/qemu/nvram/debian_VARS.fd";

/// The OVF tests' VM, with what libvirt adds once it's defined.
fn xml() -> String {
    include_str!("fixtures/ovf/debian-export.xml")
        .replace("</name>", &format!("</name>\n  <uuid>{UUID}</uuid>"))
        .replace(
            "</firmware>",
            &format!("</firmware>\n    <nvram template='/usr/share/vars.fd'>{NVRAM}</nvram>"),
        )
        .replace(
            "<source network='default'/>",
            "<mac address='52:54:00:aa:bb:cc'/><source network='default'/>",
        )
}

/// Stands in for qemu-img, and remembers what it was given.
#[derive(Default)]
struct Copier(RefCell<Vec<(PathBuf, String)>>);

impl DiskCopier for Copier {
    fn copy(&self, src: &Path, format: &str, out: &Path) -> std::io::Result<()> {
        self.0
            .borrow_mut()
            .push((src.to_path_buf(), format.to_owned()));
        std::fs::copy(src, out).map(|_| ())
    }
}

fn pools(uri: &str) -> FakeHypervisor {
    FakeHypervisor::new(uri).with_pool("default", "/var/lib/libvirt/images", 100 << 30)
}

fn host(state: PowerState) -> FakeHypervisor {
    pools("qemu+ssh://will@nas/system")
        .with_volume("default", "debian.qcow2", "qcow2", 20 << 30, 3 << 30)
        .with_volume("default", "debian-data.img", "raw", 8 << 30, 8 << 30)
        .with_pool("nvram", "/var/lib/libvirt/qemu/nvram", 1 << 30)
        .with_volume("nvram", "debian_VARS.fd", "raw", 540672, 540672)
        .with_domain(&xml(), state)
}

struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("vo-saved-{tag}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn files(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

fn save(hv: &mut FakeHypervisor, dir: &Path) -> vo_libvirt::Result<saved_vm::Saved> {
    saved_vm::save(hv, false, NAME, dir, &Copier::default(), &|_| {})
}

fn saved_xml(dir: &Path) -> PathBuf {
    dir.join(NAME).join(format!("{NAME}.xml"))
}

#[test]
fn a_vm_is_saved_with_its_disks_and_uefi_settings_in_a_folder_of_its_own() {
    let t = Temp::new("save");
    let mut hv = host(PowerState::ShutOff);
    let seen = RefCell::new(Vec::new());
    let saved = saved_vm::save(&mut hv, false, NAME, &t.0, &Copier::default(), &|s| {
        seen.borrow_mut().push(s)
    })
    .unwrap();
    assert_eq!(saved.folder, t.0.join(NAME));
    assert!(!saved.fresh_uefi);
    assert_eq!(
        files(&saved.folder),
        [
            "Debian & friends-disk2.img",
            "Debian & friends.qcow2",
            "Debian & friends.xml",
            "Debian & friends_VARS.fd",
        ]
    );
    assert_eq!(
        *seen.borrow(),
        [
            "Saving Debian & friends: disk 1 of 2…",
            "Saving Debian & friends: disk 2 of 2…"
        ]
    );
    let text = std::fs::read_to_string(saved_xml(&t.0)).unwrap();
    let d = Domain::parse(&text).unwrap();
    assert!(d.is_saved());
    let disks: Vec<String> = d
        .hard_disks()
        .unwrap()
        .into_iter()
        .map(|d| d.path)
        .collect();
    assert_eq!(
        disks,
        ["Debian & friends.qcow2", "Debian & friends-disk2.img"],
        "named beside the .xml, so the folder can move"
    );
    assert_eq!(d.nvram_file().unwrap().0, "Debian & friends_VARS.fd");
    assert!(
        text.contains(r#"startupPolicy="optional""#),
        "a host without the ISO can still start it: {text}"
    );
    // The VM itself is as it was.
    assert_eq!(hv.domain_xml(NAME).unwrap(), xml());
}

#[test]
fn a_saved_vm_opens_elsewhere_exactly_as_it_was() {
    let t = Temp::new("open");
    save(&mut host(PowerState::ShutOff), &t.0).unwrap();
    // The folder went to another computer.
    let moved = t.0.join("usb stick");
    std::fs::rename(t.0.join(NAME), &moved).unwrap();
    let before = files(&moved);
    let mut hv = pools("qemu:///system");
    let path = moved.join(format!("{NAME}.xml"));
    let opened = saved_vm::open(&mut hv, &path, &|_| {}).unwrap();
    assert_eq!(opened.name, NAME);

    let d = Domain::parse(&opened.xml).unwrap();
    let was = Domain::parse(&xml()).unwrap();
    assert_eq!(d.uuid(), Some(UUID));
    assert!(opened.xml.contains("52:54:00:aa:bb:cc"), "same MAC address");
    assert!(!d.is_saved(), "the mark is the folder's, not the VM's");
    assert_eq!(d.memory_kib(), was.memory_kib());
    let disks: Vec<(String, String)> = d
        .hard_disks()
        .unwrap()
        .into_iter()
        .map(|d| (d.path, d.format))
        .collect();
    let images = "/var/lib/libvirt/images";
    assert_eq!(
        disks,
        [
            (format!("{images}/{NAME}.qcow2"), "qcow2".to_owned()),
            (format!("{images}/{NAME}-disk2.img"), "raw".to_owned())
        ]
    );
    assert_eq!(
        d.nvram_file().unwrap().0,
        format!("{images}/{NAME}_VARS.fd")
    );
    let from: Vec<&str> = hv.imported_volumes().iter().map(|v| v.2.as_str()).collect();
    assert!(from.iter().all(|s| Path::new(s).starts_with(&moved)));
    assert_eq!(files(&moved), before, "the saved folder is left alone");
}

#[test]
fn a_saved_vm_opened_beside_the_original_is_a_copy_with_its_own_identity() {
    let t = Temp::new("beside");
    let mut hv = host(PowerState::ShutOff);
    save(&mut hv, &t.0).unwrap();
    let first = saved_vm::open(&mut hv, &saved_xml(&t.0), &|_| {}).unwrap();
    assert_eq!(first.name, "Debian & friends-2");
    let d = Domain::parse(&first.xml).unwrap();
    assert_eq!(d.uuid(), None, "libvirt gives it one");
    assert!(!first.xml.contains("52:54:00:aa:bb:cc"));
    assert_eq!(hv.domain_xml(NAME).unwrap(), xml(), "the original stays");
    // And again: no disk is written over.
    let second = saved_vm::open(&mut hv, &saved_xml(&t.0), &|_| {}).unwrap();
    assert_eq!(second.name, "Debian & friends-3");
    let disk = |x: &str| {
        Domain::parse(x).unwrap().hard_disks().unwrap()[0]
            .path
            .clone()
    };
    assert_ne!(disk(&first.xml), disk(&second.xml));
}

#[test]
fn saving_again_never_writes_over_an_earlier_save() {
    let t = Temp::new("again");
    let mut hv = host(PowerState::ShutOff);
    save(&mut hv, &t.0).unwrap();
    std::fs::write(t.0.join(NAME).join("notes.txt"), "mine").unwrap();
    let second = save(&mut hv, &t.0).unwrap();
    assert_eq!(second.folder, t.0.join("Debian & friends (2)"));
    assert!(t.0.join(NAME).join("notes.txt").exists());
}

#[test]
fn a_running_vm_is_not_saved() {
    let t = Temp::new("running");
    let err = save(&mut host(PowerState::Running), &t.0).unwrap_err();
    assert!(err.to_string().contains("Shut it down first"), "{err}");
    assert!(files(&t.0).is_empty());
}

#[test]
fn a_failed_save_leaves_nothing_behind() {
    let t = Temp::new("fail");
    // Its second disk is in no pool.
    let mut hv = pools("qemu+ssh://nas/system")
        .with_volume("default", "debian.qcow2", "qcow2", 20 << 30, 3 << 30)
        .with_domain(&xml(), PowerState::ShutOff);
    let err = save(&mut hv, &t.0).unwrap_err();
    assert!(err.to_string().contains("debian-data.img"), "{err}");
    assert!(files(&t.0).is_empty(), "{:?}", files(&t.0));
}

#[test]
fn uefi_settings_that_cant_be_read_are_said_to_be_missing() {
    let t = Temp::new("nvram");
    let mut hv = pools("qemu+ssh://nas/system")
        .with_volume("default", "debian.qcow2", "qcow2", 20 << 30, 3 << 30)
        .with_volume("default", "debian-data.img", "raw", 8 << 30, 8 << 30)
        .with_domain(&xml(), PowerState::ShutOff);
    assert!(save(&mut hv, &t.0).unwrap().fresh_uefi);
    let mut other = pools("qemu:///system");
    let opened = saved_vm::open(&mut other, &saved_xml(&t.0), &|_| {}).unwrap();
    assert_eq!(Domain::parse(&opened.xml).unwrap().nvram_file(), None);
}

#[test]
fn a_disk_this_computer_can_read_has_its_snapshots_merged() {
    let t = Temp::new("local");
    let disk = t.0.join("base.snap1");
    std::fs::write(&disk, b"QFI\xfb local").unwrap();
    let layered = format!(
        "<source file='{}'/><backingStore type='file'><format type='qcow2'/>\
         <source file='/x/base.qcow2'/></backingStore>",
        disk.display()
    );
    let xml = xml().replace(
        "<source file='/var/lib/libvirt/images/debian.qcow2'/>",
        &layered,
    );
    let hv = || {
        pools("qemu:///system")
            .with_volume("default", "debian-data.img", "raw", 8 << 30, 8 << 30)
            .with_domain(&xml, PowerState::ShutOff)
    };
    let out = t.0.join("out");
    std::fs::create_dir(&out).unwrap();
    let copier = Copier::default();
    saved_vm::save(&mut hv(), true, NAME, &out, &copier, &|_| {}).unwrap();
    assert_eq!(*copier.0.borrow(), [(disk, "qcow2".to_owned())]);
    let text = std::fs::read_to_string(saved_xml(&out)).unwrap();
    assert!(!text.contains("backingStore"), "{text}");
    // On another computer only the top layer could be fetched.
    std::fs::remove_dir_all(out.join(NAME)).unwrap();
    let err = save(&mut hv(), &out).unwrap_err();
    assert!(err.to_string().contains("snapshots"), "{err}");
    assert!(files(&out).is_empty());
}

#[test]
fn a_disk_that_isnt_a_file_says_so_rather_than_being_left_out() {
    let t = Temp::new("rbd");
    let xml = xml().replace(
        "<disk type='file' device='disk'>\n      <driver name='qemu' type='raw'/>\n      <source file='/var/lib/libvirt/images/debian-data.img'/>",
        "<disk type='network' device='disk'>\n      <driver name='qemu' type='raw'/>\n      <source protocol='rbd' name='pool/data'/>",
    );
    let mut hv = pools("qemu:///system").with_domain(&xml, PowerState::ShutOff);
    let err = save(&mut hv, &t.0).unwrap_err();
    assert!(err.to_string().contains("vdb"), "{err}");
    assert!(files(&t.0).is_empty());
}

#[test]
fn a_saved_vm_with_a_file_missing_is_not_half_opened() {
    let t = Temp::new("missing");
    save(&mut host(PowerState::ShutOff), &t.0).unwrap();
    std::fs::remove_file(t.0.join(NAME).join("Debian & friends-disk2.img")).unwrap();
    let mut hv = pools("qemu:///system");
    let err = saved_vm::open(&mut hv, &saved_xml(&t.0), &|_| {}).unwrap_err();
    assert!(err.to_string().contains("disk2.img is missing"), "{err}");
    assert!(hv.created_volumes().is_empty());
    assert!(hv.list_domains().unwrap().is_empty());
}

#[test]
fn a_saved_vm_cant_pull_in_files_from_outside_its_folder() {
    let t = Temp::new("outside");
    save(&mut host(PowerState::ShutOff), &t.0).unwrap();
    let path = saved_xml(&t.0);
    let good = std::fs::read_to_string(&path).unwrap();
    let mut hv = pools("qemu:///system");
    for bad in ["/etc/shadow", "../secret.qcow2"] {
        std::fs::write(&path, good.replace("Debian &amp; friends.qcow2", bad)).unwrap();
        let err = saved_vm::open(&mut hv, &path, &|_| {}).unwrap_err();
        assert!(err.to_string().contains("isn't in the saved VM"), "{err}");
    }
    // Nor through a qcow2 that reads another file under it.
    std::fs::write(&path, &good).unwrap();
    let mut qcow2 = b"QFI\xfb\0\0\0\x03".to_vec();
    qcow2.extend(0x200u64.to_be_bytes());
    std::fs::write(path.with_extension("qcow2"), qcow2).unwrap();
    let err = saved_vm::open(&mut hv, &path, &|_| {}).unwrap_err();
    assert!(err.to_string().contains("another file"), "{err}");
    assert!(hv.created_volumes().is_empty());
}

#[test]
fn firmware_and_qemu_this_host_doesnt_have_are_left_for_libvirt_to_pick() {
    let t = Temp::new("fit");
    let xml = xml()
        .replace(
            "<nvram",
            "<loader readonly='yes' type='pflash'>/nix/ovmf/code.fd</loader>\n    <nvram",
        )
        .replace(
            "<devices>",
            "<devices>\n    <emulator>/nix/bin/qemu-system-x86_64</emulator>",
        );
    let mut from = host(PowerState::ShutOff).with_domain(&xml, PowerState::ShutOff);
    save(&mut from, &t.0).unwrap();
    let mut hv = pools("qemu:///system");
    let opened = saved_vm::open(&mut hv, &saved_xml(&t.0), &|_| {}).unwrap();
    assert!(!opened.xml.contains("/nix/"), "{}", opened.xml);
    let d = Domain::parse(&opened.xml).unwrap();
    assert_eq!(d.nvram_file(), None, "the old firmware's may not fit");
    assert!(opened.xml.contains(r#"firmware="efi""#));
}

#[test]
fn a_host_without_a_pool_gets_one_for_the_disks() {
    let t = Temp::new("nopool");
    save(&mut host(PowerState::ShutOff), &t.0).unwrap();
    let mut hv = FakeHypervisor::new("qemu:///system");
    saved_vm::open(&mut hv, &saved_xml(&t.0), &|_| {}).unwrap();
    let p = &hv.storage_pools().unwrap()[0];
    assert_eq!(
        (p.name.as_str(), p.path.as_deref()),
        ("default", Some("/var/lib/libvirt/images"))
    );
}
