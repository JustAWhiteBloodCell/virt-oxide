//! The serial console: a `<serial>` port (and the `<console>` that
//! `virsh console` and Serial Console open on it).

use xmltree::{Element, XMLNode};

use crate::{Domain, child_or_insert, insert_device, remove_children};

/// The kind of serial port the guest sees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SerialPort {
    /// A PC COM port (`ttyS0`, `COM1`): every OS has a driver.
    Isa,
    /// A PCI serial card (for machines without ISA, such as some ARM ones).
    Pci,
    /// A USB serial adapter.
    Usb,
    /// The machine's own UART: a PL011 on aarch64's virt machine, which has
    /// no ISA.
    System,
}

impl SerialPort {
    pub const ALL: [SerialPort; 3] = [Self::Isa, Self::Pci, Self::Usb];
    /// What an aarch64 VM can have.
    pub const AARCH64: [SerialPort; 3] = [Self::System, Self::Pci, Self::Usb];

    fn target(self) -> &'static str {
        match self {
            Self::Isa => "isa-serial",
            Self::Pci => "pci-serial",
            Self::Usb => "usb-serial",
            Self::System => "system-serial",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Isa => "ISA (COM1)",
            Self::Pci => "PCI",
            Self::Usb => "USB",
            Self::System => "PL011",
        }
    }
}

impl Domain {
    /// The VM's first serial port, or a serial `<console>` alone.
    pub fn serial_port(&self) -> Option<SerialPort> {
        let devices = self.root.get_child("devices")?;
        let elements = || devices.children.iter().filter_map(XMLNode::as_element);
        if let Some(serial) = elements().find(|e| e.name == "serial") {
            let kind = serial
                .get_child("target")
                .and_then(|t| t.attributes.get("type"))
                .map(String::as_str);
            return Some(match kind {
                Some("pci-serial") => SerialPort::Pci,
                Some("usb-serial") => SerialPort::Usb,
                Some("system-serial") => SerialPort::System,
                _ => SerialPort::Isa,
            });
        }
        elements()
            .any(|e| e.name == "console")
            .then_some(SerialPort::Isa)
    }

    /// Gives the VM a serial console of kind `port` (a pty, as
    /// virt-manager makes it), changes the kind of the one it has (keeping
    /// its backend), or removes it with `None`.
    pub fn set_serial_port(&mut self, port: Option<SerialPort>) {
        let Some(port) = port else {
            if let Some(devices) = self.root.get_mut_child("devices") {
                remove_children(devices, "serial");
                remove_children(devices, "console");
            }
            return;
        };
        if self.serial_port() == Some(port) {
            return;
        }
        let devices = child_or_insert(&mut self.root, "devices");
        let existing = devices
            .children
            .iter_mut()
            .filter_map(XMLNode::as_mut_element)
            .find(|e| e.name == "serial");
        if let Some(serial) = existing {
            // Its address is on the old bus (libvirt: "usb-serial requires
            // address of usb type"); libvirt gives it one on the new.
            remove_children(serial, "address");
            let target = child_or_insert(serial, "target");
            target
                .attributes
                .insert("type".into(), port.target().into());
            // libvirt fills in the model for the type; a stale one clashes.
            remove_children(target, "model");
            return;
        }
        let serial = Element::parse(
            format!(
                "<serial type='pty'><target type='{}' port='0'/></serial>",
                port.target()
            )
            .as_bytes(),
        )
        .expect("built-in XML parses");
        insert_device(&mut self.root, "serial", serial);
        if !self.has_device("console") {
            let console = Element::parse(
                &b"<console type='pty'><target type='serial' port='0'/></console>"[..],
            )
            .expect("built-in XML parses");
            insert_device(&mut self.root, "console", console);
        }
    }

    fn has_device(&self, name: &str) -> bool {
        self.root.get_child("devices").is_some_and(|d| {
            d.children
                .iter()
                .filter_map(XMLNode::as_element)
                .any(|e| e.name == name)
        })
    }
}
