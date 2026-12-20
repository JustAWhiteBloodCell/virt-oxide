//! Boot order and the firmware's boot menu.

use vo_model::{BootDevice, Domain};

const ARCH_BIOS: &str = include_str!("fixtures/arch-gpu-bios.xml");

fn ids(order: &[BootDevice]) -> Vec<(&str, bool)> {
    order.iter().map(|b| (b.id.as_str(), b.enabled)).collect()
}

#[test]
fn os_boot_dev_lines_are_read_as_an_order() {
    // <boot dev='hd'/> only: the hard disk boots; the CD and NIC don't.
    let d = Domain::parse(ARCH_BIOS).unwrap();
    let order = d.boot_order();
    assert_eq!(
        ids(&order),
        [("vda", true), ("hdc", false), ("net0", false)]
    );
    assert_eq!(order[0].label, "Hard disk (vda)");
    assert_eq!(order[1].label, "CD/DVD (hdc)");
    assert_eq!(order[2].label, "Network adapter 1");

    let cd_first = ARCH_BIOS.replace(
        "<boot dev='hd'/>",
        "<boot dev='cdrom'/>\n    <boot dev='hd'/>",
    );
    let d = Domain::parse(&cd_first).unwrap();
    assert_eq!(
        ids(&d.boot_order()),
        [("hdc", true), ("vda", true), ("net0", false)]
    );
}

#[test]
fn setting_the_order_uses_per_device_boot_elements() {
    let mut d = Domain::parse(ARCH_BIOS).unwrap();
    d.set_boot_order(&["net0".into(), "hdc".into(), "vda".into()]);
    let xml = d.to_xml();
    assert!(!xml.contains("<boot dev="), "the os list goes: {xml}");
    let d = Domain::parse(&xml).unwrap();
    assert_eq!(
        ids(&d.boot_order()),
        [("net0", true), ("hdc", true), ("vda", true)]
    );
    // Leaving one out stops it booting.
    let mut d = d;
    d.set_boot_order(&["vda".into()]);
    let d = Domain::parse(&d.to_xml()).unwrap();
    assert_eq!(
        ids(&d.boot_order()),
        [("vda", true), ("hdc", false), ("net0", false)]
    );
}

#[test]
fn the_boot_menu_is_switched_in_os() {
    let mut d = Domain::parse(ARCH_BIOS).unwrap();
    assert!(!d.boot_menu());
    d.set_boot_menu(true);
    assert!(d.to_xml().contains("<bootmenu enable=\"yes\""));
    assert!(Domain::parse(&d.to_xml()).unwrap().boot_menu());
    d.set_boot_menu(false);
    assert!(!d.to_xml().contains("bootmenu"));
}

#[test]
fn finishing_an_install_ejects_the_marked_disc_once() {
    let mut d = Domain::parse(ARCH_BIOS).unwrap();
    assert_eq!(d.install_media(), None);
    assert!(!d.finish_install(), "nothing marked");
    d.set_install_media(Some("hdc"));
    // The mark survives a round trip, next to libosinfo's metadata.
    let mut d = Domain::parse(&d.to_xml()).unwrap();
    assert_eq!(d.install_media().as_deref(), Some("hdc"));
    assert!(d.finish_install());
    let cd = d.disks().into_iter().find(|x| x.target == "hdc").unwrap();
    assert_eq!(cd.source, None, "ejected");
    assert_eq!(d.install_media(), None);
    assert!(!d.to_xml().contains("virt-oxide"), "{}", d.to_xml());
}
