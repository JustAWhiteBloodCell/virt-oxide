//! A VM's serial console: whether it has one, and adding, changing and
//! removing it (Will: "we should be able to configure serial console in
//! the edit configuration").

use vo_model::{Domain, SerialPort};

const ARCH_BIOS: &str = include_str!("fixtures/arch-gpu-bios.xml");
const WIN11_UEFI: &str = include_str!("fixtures/win11-uefi.xml");
const BHYVE: &str = include_str!("fixtures/bhyve-bhyveload.xml");

#[test]
fn a_serial_port_is_found_whatever_its_backend() {
    assert_eq!(Domain::parse(ARCH_BIOS).unwrap().serial_port(), None);
    assert_eq!(
        Domain::parse(WIN11_UEFI).unwrap().serial_port(),
        Some(SerialPort::Isa)
    );
    // bhyve's nmdm port, with no target type: an ISA (COM1) port.
    assert_eq!(
        Domain::parse(BHYVE).unwrap().serial_port(),
        Some(SerialPort::Isa)
    );
}

#[test]
fn a_serial_console_is_added_changed_and_removed() {
    let mut d = Domain::parse(ARCH_BIOS).unwrap();
    d.set_serial_port(Some(SerialPort::Isa));
    assert_eq!(d.serial_port(), Some(SerialPort::Isa));
    let xml = d.to_xml();
    assert!(xml.contains("<serial type=\"pty\">"), "{xml}");
    assert!(xml.contains("<target type=\"isa-serial\""), "{xml}");
    // virsh console and our Serial Console open the <console>.
    assert!(xml.contains("<console type=\"pty\">"), "{xml}");
    d.set_serial_port(Some(SerialPort::Pci));
    assert_eq!(d.serial_port(), Some(SerialPort::Pci));
    let xml = d.to_xml();
    assert_eq!(xml.matches("<serial ").count(), 1, "{xml}");
    assert_eq!(xml.matches("<console ").count(), 1, "{xml}");
    assert!(xml.contains("<target type=\"pci-serial\""), "{xml}");
    d.set_serial_port(Some(SerialPort::Usb));
    assert!(d.to_xml().contains("<target type=\"usb-serial\""));
    d.set_serial_port(None);
    assert_eq!(d.serial_port(), None);
    let xml = d.to_xml();
    assert!(
        !xml.contains("<serial") && !xml.contains("<console"),
        "{xml}"
    );
    // Round trip.
    let again = Domain::parse(&xml).unwrap();
    assert_eq!(again.serial_port(), None);
}

#[test]
fn a_port_moved_to_another_bus_loses_its_old_address() {
    // libvirt: "usb-serial requires address of usb type".
    let xml = ARCH_BIOS.replace(
        "</devices>",
        "<serial type='pty'><target type='pci-serial' port='0'><model name='pci-serial'/></target>\
         <address type='pci' domain='0x0000' bus='0x00' slot='0x07' function='0x0'/></serial></devices>",
    );
    let mut d = Domain::parse(&xml).unwrap();
    assert_eq!(d.serial_port(), Some(SerialPort::Pci));
    d.set_serial_port(Some(SerialPort::Usb));
    let xml = d.to_xml();
    let serial = &xml[xml.find("<serial").unwrap()..xml.find("</serial>").unwrap()];
    assert!(serial.contains("usb-serial"), "{serial}");
    assert!(!serial.contains("<address"), "{serial}");
    assert!(!serial.contains("<model"), "{serial}");
}

#[test]
fn changing_the_port_type_keeps_its_backend() {
    let mut d = Domain::parse(BHYVE).unwrap();
    d.set_serial_port(Some(SerialPort::Isa));
    let xml = d.to_xml();
    assert!(xml.contains("nmdm0A"), "bhyve's nmdm port kept: {xml}");
}

#[test]
fn an_aarch64_vms_pl011_is_its_system_serial_port() {
    let mut d = Domain::parse(
        "<domain><name>arm</name><devices><serial type='pty'>\
         <target type='system-serial' port='0'><model name='pl011'/></target>\
         </serial></devices></domain>",
    )
    .unwrap();
    assert_eq!(d.serial_port(), Some(SerialPort::System));
    assert_eq!(SerialPort::System.label(), "PL011");
    d.set_serial_port(Some(SerialPort::Pci));
    assert_eq!(d.serial_port(), Some(SerialPort::Pci));
    d.set_serial_port(Some(SerialPort::System));
    assert_eq!(d.serial_port(), Some(SerialPort::System));
}
