//! A new VM, as the wizard fills it in, and the domain definition it
//! becomes. Defaults come from the guest OS ([`OsProfile`]) and what the
//! host can do ([`FirmwareCaps`]).

use vo_model::{DiskBus, Domain, Firmware, Interface, NetSource, NewDisk};

use crate::firmware::FirmwareCaps;
use crate::host::NewVolume;
use crate::osinfo::OsProfile;

const GIB: u64 = 1024 * 1024 * 1024;

/// The storage pool new disk images go into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageChoice {
    pub pool: String,
    /// The pool's directory, where the image will live.
    pub dir: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NewVmError {
    #[error("Give the virtual machine a name.")]
    NameEmpty,
    #[error("A name can't contain “/”.")]
    NameInvalid,
    #[error("A virtual machine with this name already exists.")]
    NameTaken,
    #[error("This host has no storage pool for the virtual disk.")]
    NoStorage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewVm {
    pub name: String,
    pub os: OsProfile,
    pub memory_mib: u64,
    pub vcpus: u32,
    pub firmware: Firmware,
    pub tpm: bool,
    /// Installer ISO, as a path on the host.
    pub iso: Option<String>,
    /// Size of the new virtual disk; 0 for none.
    pub disk_gib: u64,
    /// An existing disk image on the host to boot instead of a new disk.
    pub existing_disk: Option<String>,
    pub disk_bus: DiskBus,
    pub storage: Option<StorageChoice>,
    pub network: NetSource,
    pub nic_model: String,
    /// Machine type, from the host's capabilities.
    pub machine: String,
    /// `<domain type>`: `kvm` normally.
    pub domain_type: String,
}

impl NewVm {
    /// The OS's defaults, limited to what the host supports, under a name
    /// no existing VM has.
    pub fn new(os: &OsProfile, caps: &FirmwareCaps, existing: &[&str]) -> Self {
        let firmware = match os.firmware {
            Firmware::Uefi { secure_boot } if caps.uefi => Firmware::Uefi {
                secure_boot: secure_boot && caps.secure_boot,
            },
            _ => Firmware::Bios,
        };
        Self {
            name: unique_name(&os.short_id, existing),
            os: os.clone(),
            memory_mib: os.memory_mib,
            vcpus: os.vcpus,
            firmware,
            tpm: os.tpm,
            iso: None,
            disk_gib: os.disk_gib,
            existing_disk: None,
            disk_bus: os.disk_bus.clone(),
            storage: None,
            network: NetSource::Network("default".into()),
            nic_model: os.nic_model.clone(),
            machine: caps.q35_machine.clone(),
            domain_type: "kvm".into(),
        }
    }

    /// Things the user should know before creating the VM.
    pub fn warnings(&self) -> Vec<String> {
        let mut out = Vec::new();
        match (self.os.firmware, self.firmware) {
            (Firmware::Uefi { .. }, Firmware::Bios) => out.push(format!(
                "This host has no UEFI firmware (OVMF), so {} gets BIOS and may not install.",
                self.os.name
            )),
            (Firmware::Uefi { secure_boot: true }, Firmware::Uefi { secure_boot: false }) => out
                .push(format!(
                    "This host's UEFI firmware has no Secure Boot; {} setup may refuse to install.",
                    self.os.name
                )),
            _ => {}
        }
        out
    }

    pub fn validate(&self, existing: &[&str]) -> Result<(), NewVmError> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err(NewVmError::NameEmpty);
        }
        if name.contains('/') {
            return Err(NewVmError::NameInvalid);
        }
        if existing.contains(&name) {
            return Err(NewVmError::NameTaken);
        }
        if self.creates_disk() && self.storage.is_none() {
            return Err(NewVmError::NoStorage);
        }
        Ok(())
    }

    fn disk_file_name(&self) -> String {
        format!("{}.qcow2", self.name.trim())
    }

    fn creates_disk(&self) -> bool {
        self.existing_disk.is_none() && self.disk_gib > 0
    }

    /// The VM's hard disk: the existing image, or where the new one will be.
    pub fn disk_path(&self) -> Option<String> {
        if let Some(path) = &self.existing_disk {
            return Some(path.clone());
        }
        let storage = self.storage.as_ref().filter(|_| self.disk_gib > 0)?;
        Some(format!(
            "{}/{}",
            storage.dir.trim_end_matches('/'),
            self.disk_file_name()
        ))
    }

    /// The disk images to create before defining the VM.
    pub fn volumes(&self) -> Vec<NewVolume> {
        match &self.storage {
            Some(s) if self.creates_disk() => vec![NewVolume {
                pool: s.pool.clone(),
                name: self.disk_file_name(),
                capacity: self.disk_gib * GIB,
                format: "qcow2".into(),
            }],
            _ => Vec::new(),
        }
    }

    pub fn to_xml(&self) -> String {
        let windows = self.os.is_windows();
        let linux = self.os.family == "linux";
        let mut xml = String::new();
        let esc = escape;
        xml += &format!("<domain type=\"{}\">\n", esc(&self.domain_type));
        xml += &format!("  <name>{}</name>\n", esc(self.name.trim()));
        if self.os.id != "generic" {
            xml += "  <metadata>\n    <libosinfo:libosinfo xmlns:libosinfo=\"http://libosinfo.org/xmlns/libvirt/domain/1.0\">\n";
            xml += &format!(
                "      <libosinfo:os id=\"{}\"/>\n    </libosinfo:libosinfo>\n  </metadata>\n",
                esc(&self.os.id)
            );
        }
        xml += &format!("  <memory unit=\"MiB\">{}</memory>\n", self.memory_mib);
        xml += &format!(
            "  <currentMemory unit=\"MiB\">{}</currentMemory>\n",
            self.memory_mib
        );
        xml += &format!("  <vcpu>{}</vcpu>\n", self.vcpus);
        xml += "  <os>\n";
        xml += &format!(
            "    <type arch=\"x86_64\" machine=\"{}\">hvm</type>\n",
            esc(&self.machine)
        );
        if self.existing_disk.is_none() {
            xml += "    <boot dev=\"cdrom\"/>\n";
        }
        xml += "    <boot dev=\"hd\"/>\n  </os>\n";
        xml += "  <features>\n    <acpi/>\n    <apic/>\n";
        if windows {
            xml += "    <hyperv mode=\"custom\">\n      <relaxed state=\"on\"/>\n      <vapic state=\"on\"/>\n      <spinlocks state=\"on\" retries=\"8191\"/>\n    </hyperv>\n";
        }
        xml += "  </features>\n";
        xml += "  <cpu mode=\"host-passthrough\"/>\n";
        xml += &format!(
            "  <clock offset=\"{}\">\n    <timer name=\"rtc\" tickpolicy=\"catchup\"/>\n    <timer name=\"pit\" tickpolicy=\"delay\"/>\n    <timer name=\"hpet\" present=\"no\"/>\n",
            if windows { "localtime" } else { "utc" }
        );
        if windows {
            xml += "    <timer name=\"hypervclock\" present=\"yes\"/>\n";
        }
        xml += "  </clock>\n";
        xml += "  <on_poweroff>destroy</on_poweroff>\n  <on_reboot>restart</on_reboot>\n  <on_crash>destroy</on_crash>\n";
        xml += "  <pm>\n    <suspend-to-mem enabled=\"no\"/>\n    <suspend-to-disk enabled=\"no\"/>\n  </pm>\n";
        xml += "  <devices>\n";
        xml += "    <controller type=\"usb\" model=\"qemu-xhci\" ports=\"15\"/>\n";
        xml += "    <input type=\"tablet\" bus=\"usb\"/>\n";
        xml += "    <channel type=\"unix\">\n      <target type=\"virtio\" name=\"org.qemu.guest_agent.0\"/>\n    </channel>\n";
        xml += "    <graphics type=\"vnc\" port=\"-1\" autoport=\"yes\">\n      <listen type=\"address\" address=\"127.0.0.1\"/>\n    </graphics>\n";
        xml += &format!(
            "    <video>\n      <model type=\"{}\"/>\n    </video>\n",
            if linux { "virtio" } else { "vga" }
        );
        xml += "    <sound model=\"ich9\"/>\n";
        if self.tpm {
            xml += "    <tpm model=\"tpm-crb\">\n      <backend type=\"emulator\" version=\"2.0\"/>\n    </tpm>\n";
        }
        if linux {
            xml += "    <rng model=\"virtio\">\n      <backend model=\"random\">/dev/urandom</backend>\n    </rng>\n";
            xml += "    <memballoon model=\"virtio\"/>\n";
        }
        xml += "  </devices>\n</domain>\n";

        let mut dom = Domain::parse(&xml).expect("generated domain XML parses");
        dom.set_firmware(self.firmware);
        if let Some(path) = self.disk_path() {
            dom.add_disk(&NewDisk::file(&path, self.disk_bus.clone()));
        }
        dom.add_disk(&NewDisk::cdrom(self.iso.as_deref(), DiskBus::Sata));
        dom.add_interface(&Interface {
            source: self.network.clone(),
            model: Some(self.nic_model.clone()),
            mac: None,
            link_up: true,
        });
        dom.to_xml()
    }
}

fn unique_name(base: &str, existing: &[&str]) -> String {
    if !existing.contains(&base) {
        return base.to_owned();
    }
    (2..)
        .map(|n| format!("{base}-{n}"))
        .find(|n| !existing.contains(&n.as_str()))
        .expect("some suffix is free")
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
