//! A new VM, as the wizard fills it in, and the domain definition it
//! becomes. Defaults come from the guest OS ([`OsProfile`]) and what the
//! host can do ([`FirmwareCaps`]).

use vo_model::{DiskBus, Domain, Firmware, Interface, NetSource, NewDisk};

use crate::connection::Driver;
use crate::firmware::FirmwareCaps;
use crate::host::NewVolume;
use crate::osinfo::{OsProfile, RetroPc};

const GIB: u64 = 1024 * 1024 * 1024;

/// The storage pool new disk images go into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageChoice {
    pub pool: String,
    /// The pool's directory, where the image will live.
    pub dir: String,
}

impl StorageChoice {
    /// Its disks are block devices (ZFS, LVM): always raw.
    pub fn is_block(&self) -> bool {
        vo_model::is_block_path(&self.dir)
    }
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
    /// Disk images on the host (any format QEMU reads) to copy into the
    /// storage pool as qcow2, in order, instead of a new disk.
    pub imports: Vec<String>,
    pub disk_bus: DiskBus,
    /// The new disk's image format.
    pub disk_format: DiskFormat,
    pub storage: Option<StorageChoice>,
    /// What the network adapter joins; `None` for no adapter at all.
    pub network: Option<NetSource>,
    pub nic_model: String,
    /// More adapters on the same network, by model.
    pub extra_nics: Vec<String>,
    /// Machine type, from the host's capabilities.
    pub machine: String,
    /// `<domain type>`: `kvm` normally, `qemu` for QEMU's emulator
    /// (TCG), `bhyve` on FreeBSD.
    pub domain_type: String,
    /// The host can run it under KVM.
    pub kvm_available: bool,
    /// The host has UEFI firmware for it.
    pub uefi_available: bool,
    /// The CPU an aarch64 VM gets when emulated, where the host's QEMU has
    /// it: Ubuntu 26.04's AAVMF (edk2 2025.11) hangs after its banner on
    /// QEMU's `max`, and boots on a named CPU. Neoverse N1 (Armv8.2) has
    /// what Windows 11 needs.
    pub emulated_cpu: Option<String>,
    /// The host's QEMU takes `migratable='on'` on the host's own CPU
    /// (x86 only: libvirt refuses it on an aarch64 KVM host).
    pub cpu_migratable: bool,
    /// `<type arch>`: `x86_64`, or `i686` for QEMU's 32-bit PC
    /// (`qemu-system-i386`).
    pub arch: String,
    /// A QEMU CPU model (`pentium3`); `None` for the host's own CPU under
    /// KVM, or all QEMU can emulate under TCG.
    pub cpu_model: Option<String>,
    /// A SPICE console; VNC where the host's QEMU has no SPICE.
    pub spice: bool,
    /// `<video><model type>`.
    pub video: String,
    /// `<sound model>`s.
    pub sounds: Vec<String>,
    /// A floppy image for the drive period PCs get (DOS installers).
    pub floppy: Option<String>,
}

/// Floppy images, by extension: `.img` only for an OS that had floppies.
pub fn is_floppy_image(path: &str, retro: bool) -> bool {
    let ext = path
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    matches!(ext.as_str(), "ima" | "vfd" | "flp") || (retro && ext == "img")
}

/// QEMU's names (`-device help`) for the devices a model needs.
fn qemu_device(kind: &str, model: &str) -> Option<&'static str> {
    Some(match (kind, model) {
        ("video", "cirrus") => "cirrus-vga",
        ("sound", "sb16") => "sb16",
        ("sound", "es1370") => "es1370",
        ("sound", "ac97") => "ac97",
        ("nic", "pcnet") => "pcnet",
        ("nic", "ne2k_pci") => "ne2k_pci",
        ("nic", "rtl8139") => "rtl8139",
        _ => return None,
    })
}

/// bhyve emulates e1000 and virtio-net only.
fn bhyve_nic_model(model: &str) -> &str {
    match model {
        "e1000" | "e1000e" => "e1000",
        _ => "virtio",
    }
}

impl NewVm {
    /// The OS's defaults, limited to what the host supports, under a name
    /// no existing VM has.
    pub fn new(os: &OsProfile, caps: &FirmwareCaps, existing: &[&str]) -> Self {
        let aarch64 = caps.is_aarch64();
        let firmware = match os.firmware {
            Firmware::Uefi { secure_boot } if caps.uefi => Firmware::Uefi {
                secure_boot: secure_boot && caps.secure_boot,
            },
            // QEMU's aarch64 virt machine has no BIOS.
            _ if aarch64 => Firmware::Uefi { secure_boot: false },
            _ => Firmware::Bios,
        };
        let bhyve = caps.driver == Driver::Bhyve;
        // Period PCs are x86.
        let retro = os.retro.filter(|_| !bhyve && !aarch64);
        let linux = os.family == "linux";
        Self {
            name: unique_name(&os.short_id, existing),
            os: os.clone(),
            memory_mib: os.memory_mib,
            vcpus: os.vcpus,
            firmware,
            // libvirt's bhyve driver has no TPM.
            tpm: os.tpm && !bhyve,
            iso: None,
            disk_gib: os.disk_gib,
            existing_disk: None,
            imports: Vec::new(),
            // The virt machine has no IDE controller.
            disk_bus: match &os.disk_bus {
                DiskBus::Ide if aarch64 => DiskBus::Sata,
                bus => bus.clone(),
            },
            disk_format: DiskFormat::Qcow2,
            storage: None,
            network: Some(NetSource::Network("default".into())),
            nic_model: if bhyve {
                bhyve_nic_model(&os.nic_model).to_owned()
            } else {
                os.nic_model.clone()
            },
            extra_nics: Vec::new(),
            // libvirt resolves `pc` to the host's newest i440fx machine.
            machine: if os.legacy_pc && !bhyve && !aarch64 {
                "pc".into()
            } else {
                caps.machine.clone()
            },
            // Period PCs run emulated even where KVM could take them.
            domain_type: if retro.is_some() && caps.domain_type() == "kvm" {
                "qemu".into()
            } else {
                caps.domain_type().into()
            },
            kvm_available: caps.domain_type() == "kvm",
            uefi_available: caps.uefi,
            emulated_cpu: caps
                .cpu_models
                .iter()
                .find(|m| aarch64 && *m == "neoverse-n1")
                .cloned(),
            cpu_migratable: caps.passthrough_migratable,
            arch: if aarch64 {
                caps.arch.clone()
            } else {
                "x86_64".into()
            },
            cpu_model: retro.map(|r| r.cpu_model().into()),
            spice: caps.spice,
            video: match retro {
                Some(r) => r.video().into(),
                // AAVMF draws only on virtio-gpu: VGA stays blank.
                None if linux || aarch64 => "virtio".into(),
                None => "vga".into(),
            },
            sounds: if retro.is_some() {
                // The Sound Blaster DOS games and 9x know, and the PC
                // speaker they beep through.
                vec!["sb16".into(), "pcspk".into()]
            } else {
                vec!["ich9".into()]
            },
            floppy: None,
        }
    }

    /// DOS, Windows 3.x or 9x, as QEMU runs them (not under bhyve).
    pub fn retro(&self) -> Option<RetroPc> {
        self.os
            .retro
            .filter(|_| !self.is_bhyve() && !self.is_aarch64())
    }

    /// The CD/DVD drive's bus: IDE beside an IDE disk, SCSI on aarch64
    /// (a SATA disc didn't boot under AAVMF on an aarch64 host), else
    /// SATA.
    pub fn cd_bus(&self) -> DiskBus {
        if self.disk_bus == DiskBus::Ide {
            DiskBus::Ide
        } else if self.is_aarch64() {
            DiskBus::Scsi
        } else {
            DiskBus::Sata
        }
    }

    /// An ARM VM, on QEMU's virt machine.
    pub fn is_aarch64(&self) -> bool {
        self.arch == "aarch64"
    }

    /// Runs under KVM, or emulated by QEMU (TCG). KVM only where the host
    /// has it.
    pub fn set_kvm(&mut self, kvm: bool) {
        if self.is_bhyve() {
            return;
        }
        self.domain_type = if kvm && self.kvm_available {
            "kvm".into()
        } else {
            "qemu".into()
        };
    }

    pub fn is_kvm(&self) -> bool {
        self.domain_type == "kvm"
    }

    /// "1 · Pentium III · emulated", for the summary.
    pub fn processor_summary(&self) -> String {
        let mut parts = vec![self.vcpus.to_string()];
        if let Some(m) = &self.cpu_model {
            parts.push(cpu_model_label(m));
        }
        if self.arch == "i686" {
            parts.push("32-bit PC".into());
        }
        match self.domain_type.as_str() {
            "kvm" => parts.push("KVM".into()),
            "qemu" => parts.push("emulated (TCG)".into()),
            _ => {}
        }
        parts.join(" · ")
    }

    /// Swaps devices the host's QEMU wasn't built with (RHEL drops the
    /// Sound Blaster, Cirrus and old adapters) for ones it has. `devices`
    /// is its `-device help` names; empty when unknown, which changes
    /// nothing.
    pub fn fit_to_qemu(&mut self, devices: &[String]) {
        if devices.is_empty() || self.is_bhyve() {
            return;
        }
        let has = |kind: &str, model: &str| {
            qemu_device(kind, model).is_none_or(|d| devices.iter().any(|x| x == d))
        };
        if !has("video", &self.video) && !self.is_aarch64() {
            self.video = "vga".into();
        }
        if !has("sound", "sb16") && self.sounds.iter().any(|s| s == "sb16") {
            // A build without the ISA sound cards has no PC speaker either.
            self.sounds = ["es1370", "ac97"]
                .into_iter()
                .find(|m| has("sound", m))
                .map(|m| vec![m.to_owned()])
                .unwrap_or_else(|| vec!["ich9".into()]);
        }
        if !has("nic", &self.nic_model) {
            self.nic_model = ["pcnet", "rtl8139"]
                .into_iter()
                .find(|m| has("nic", m))
                .unwrap_or("e1000")
                .into();
        }
    }

    /// Things the user should know before creating the VM.
    pub fn warnings(&self) -> Vec<String> {
        let mut out = Vec::new();
        let retro = self.retro();
        if self.domain_type == "qemu" && retro.is_none() {
            out.push(if self.kvm_available {
                "Emulated without KVM, the VM will be very slow.".into()
            } else {
                "This host has no KVM, so the VM runs emulated and will be very slow.".into()
            });
        }
        if let Some(r) = retro {
            if self.is_kvm() && matches!(r, RetroPc::Win95 | RetroPc::Win98) {
                out.push(format!(
                    "Under KVM, {} sees the host's real CPU and can stop with a \"Windows protection error\" or hang at its logo. Emulated is the safe choice.",
                    self.os.name
                ));
            }
            if let Some(limit) = r.memory_limit_mib().filter(|&l| self.memory_mib > l) {
                out.push(format!(
                    "{} won't start with more than {limit} MiB of memory unless it's patched.",
                    self.os.name
                ));
            }
        }
        if self.is_bhyve() {
            if self.os.retro.is_some() {
                out.push(format!(
                    "bhyve boots UEFI only, and {} needs a PC BIOS: create it on a QEMU host.",
                    self.os.name
                ));
            }
            if self.os.tpm {
                out.push(format!(
                    "bhyve has no TPM or Secure Boot; {} setup needs its TPM and Secure Boot checks bypassed.",
                    self.os.name
                ));
            }
            let not_raw = |p: &String| vo_model::image_format(p) != "raw";
            if self.existing_disk.iter().chain(&self.imports).any(not_raw) {
                out.push(
                    "bhyve reads raw images only: convert the disk first (qemu-img convert -O raw)."
                        .into(),
                );
            }
            return out;
        }
        if self.is_aarch64() && !self.imports.is_empty() {
            out.push(
                "This host runs aarch64 VMs: the disks boot only if they come from an ARM VM."
                    .into(),
            );
        }
        if self.is_aarch64() && !self.uefi_available {
            out.push(
                "This host has no UEFI firmware for aarch64, which the VM needs to start: install edk2-aarch64 (qemu-efi-aarch64 on Debian and Ubuntu).".into(),
            );
        }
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
        if self.needs_pool() && self.storage.is_none() {
            return Err(NewVmError::NoStorage);
        }
        Ok(())
    }

    /// "NAT (default) · virtio", or that there's no adapter.
    pub fn network_summary(&self) -> String {
        match &self.network {
            Some(n) => format!("{n} · {}", self.nic_model),
            None => "No network adapter".into(),
        }
    }

    fn is_bhyve(&self) -> bool {
        self.domain_type == "bhyve"
    }

    /// The new disk goes to a pool of block devices (ZFS, LVM).
    pub fn on_block_pool(&self) -> bool {
        self.storage.as_ref().is_some_and(StorageChoice::is_block)
    }

    /// As chosen under QEMU; bhyve reads raw images only, and a block
    /// device holds a raw disk.
    fn image_format(&self) -> &'static str {
        if self.is_bhyve() || self.on_block_pool() {
            "raw"
        } else {
            self.disk_format.as_str()
        }
    }

    /// A block device's name has no extension: it isn't a file.
    fn image_ext(&self) -> &'static str {
        if self.on_block_pool() {
            ""
        } else if self.image_format() == "raw" {
            ".img"
        } else {
            ".qcow2"
        }
    }

    fn disk_file_name(&self) -> String {
        format!("{}{}", self.name.trim(), self.image_ext())
    }

    /// A VMware VM's settings on top of its OS's defaults. Its disks are
    /// converted to qcow2 when it's created; it keeps the firmware it was
    /// installed with.
    pub fn from_vmx(
        vmx: &crate::vmx::VmxConfig,
        db: &crate::osinfo::OsDb,
        caps: &FirmwareCaps,
        existing: &[&str],
    ) -> Self {
        let profile = crate::vmx::VmxConfig::osinfo_id(db, &vmx.guest_os)
            .and_then(|id| db.profile(&id))
            .unwrap_or_else(crate::osinfo::OsDb::generic);
        let mut vm = Self::new(&profile, caps, existing);
        vm.name = unique_name(vmx.name.trim(), existing);
        vm.memory_mib = vmx.memory_mib.max(256);
        vm.vcpus = vmx.vcpus.max(1);
        vm.firmware = if vmx.efi && caps.uefi {
            Firmware::Uefi {
                secure_boot: vmx.secure_boot && caps.secure_boot,
            }
        } else if vm.is_aarch64() {
            // The virt machine has no BIOS.
            vm.firmware
        } else {
            Firmware::Bios
        };
        vm.tpm = vmx.tpm;
        vm.iso = vmx.iso.clone();
        vm.imports = vmx.disks.clone();
        vm.disk_gib = 0;
        let linux = vmx.is_linux() || profile.family == "linux";
        let model = |m: &str| -> String {
            match m {
                "vmxnet3" | "vmxnet2" | "vmxnet" if linux => "virtio".into(),
                // VirtualBox's own (an OVF it exported says "virtio").
                "virtio" | "virtio-net" => "virtio".into(),
                "e1000" => "e1000".into(),
                "vlance" | "pcnet32" | "pcnetfast" | "pcnet" | "am79c970a" | "am79c973" => {
                    "pcnet".into()
                }
                _ => "e1000e".into(),
            }
        };
        let mut models = vmx.nics.iter().map(|n| model(&n.model));
        if let Some(first) = models.next() {
            vm.nic_model = first;
        }
        vm.extra_nics = models.collect();
        vm
    }

    fn creates_disk(&self) -> bool {
        self.existing_disk.is_none() && self.imports.is_empty() && self.disk_gib > 0
    }

    fn needs_pool(&self) -> bool {
        self.creates_disk() || !self.imports.is_empty()
    }

    /// File names, in the pool, of the converted copies of `imports`.
    fn import_names(&self) -> Vec<String> {
        let base = self.name.trim();
        let ext = self.image_ext();
        (0..self.imports.len())
            .map(|i| match i {
                0 => format!("{base}{ext}"),
                n => format!("{base}-{}{ext}", n + 1),
            })
            .collect()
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
        if !self.imports.is_empty() {
            let Some(s) = &self.storage else {
                return Vec::new();
            };
            return self
                .import_names()
                .into_iter()
                .zip(&self.imports)
                .map(|(name, source)| NewVolume {
                    pool: s.pool.clone(),
                    name,
                    capacity: 0,
                    format: self.image_format().into(),
                    source: Some(source.clone()),
                    pool_dir: Some(s.dir.clone()),
                })
                .collect();
        }
        match &self.storage {
            Some(s) if self.creates_disk() => vec![NewVolume {
                pool: s.pool.clone(),
                name: self.disk_file_name(),
                capacity: self.disk_gib * GIB,
                format: self.image_format().into(),
                source: None,
                pool_dir: Some(s.dir.clone()),
            }],
            _ => Vec::new(),
        }
    }

    pub fn to_xml(&self) -> String {
        if self.is_bhyve() {
            return self.finish_xml(self.bhyve_head());
        }
        let windows = self.os.is_windows();
        let linux = self.os.family == "linux";
        let retro = self.retro();
        let mut xml = String::new();
        let esc = escape;
        xml += &format!("<domain type=\"{}\">\n", esc(&self.domain_type));
        xml += &format!("  <name>{}</name>\n", esc(self.name.trim()));
        xml += &self.osinfo_metadata();
        xml += &format!("  <memory unit=\"MiB\">{}</memory>\n", self.memory_mib);
        xml += &format!(
            "  <currentMemory unit=\"MiB\">{}</currentMemory>\n",
            self.memory_mib
        );
        xml += &format!("  <vcpu>{}</vcpu>\n", self.vcpus);
        xml += "  <os>\n";
        xml += &format!(
            "    <type arch=\"{}\" machine=\"{}\">hvm</type>\n",
            esc(&self.arch),
            esc(&self.machine)
        );
        if retro.is_some() {
            // A boot floppy first, as a PC of the time: DOS setup reboots
            // from it after partitioning the disk. An empty drive is
            // skipped.
            xml += "    <boot dev=\"fd\"/>\n";
        }
        // The disk first: while it's empty the firmware falls through to
        // the installer, and once installed it boots without going back
        // into setup.
        xml += "    <boot dev=\"hd\"/>\n";
        if self.existing_disk.is_none() && self.imports.is_empty() {
            xml += "    <boot dev=\"cdrom\"/>\n";
        }
        xml += "  </os>\n";
        let aarch64 = self.is_aarch64();
        xml += "  <features>\n";
        if aarch64 {
            // The APIC, Hyper-V enlightenments and the PC's timers are x86:
            // QEMU won't start an ARM VM with Hyper-V.
            xml += "    <acpi/>\n";
        } else if retro.is_none_or(RetroPc::acpi) {
            xml += "    <acpi/>\n    <apic/>\n";
        }
        if windows && !aarch64 {
            xml += "    <hyperv mode=\"custom\">\n      <relaxed state=\"on\"/>\n      <vapic state=\"on\"/>\n      <spinlocks state=\"on\" retries=\"8191\"/>\n    </hyperv>\n";
        }
        xml += "  </features>\n";
        // The host's own CPU with KVM; under emulation (TCG) every feature
        // QEMU can emulate, which modern guests (Windows 11) need.
        xml += &match &self.cpu_model {
            Some(model) => format!(
                "  <cpu mode=\"custom\" match=\"exact\" check=\"none\">\n    <model fallback=\"forbid\">{}</model>\n  </cpu>\n",
                esc(model)
            ),
            None if self.domain_type == "kvm" && self.cpu_migratable => {
                "  <cpu mode=\"host-passthrough\" check=\"none\" migratable=\"on\"/>\n".into()
            }
            None if self.domain_type == "kvm" => {
                "  <cpu mode=\"host-passthrough\" check=\"none\"/>\n".into()
            }
            None if self.emulated_cpu.is_some() => format!(
                "  <cpu mode=\"custom\" match=\"exact\" check=\"none\">\n    <model fallback=\"forbid\">{}</model>\n  </cpu>\n",
                esc(self.emulated_cpu.as_deref().unwrap_or_default())
            ),
            None => "  <cpu mode=\"maximum\" check=\"none\"/>\n".into(),
        };
        xml += &format!(
            "  <clock offset=\"{}\">\n",
            if windows { "localtime" } else { "utc" }
        );
        if !aarch64 {
            xml += "    <timer name=\"rtc\" tickpolicy=\"catchup\"/>\n    <timer name=\"pit\" tickpolicy=\"delay\"/>\n    <timer name=\"hpet\" present=\"no\"/>\n";
        }
        if windows && !aarch64 {
            xml += "    <timer name=\"hypervclock\" present=\"yes\"/>\n";
        }
        xml += "  </clock>\n";
        xml += "  <on_poweroff>destroy</on_poweroff>\n  <on_reboot>restart</on_reboot>\n  <on_crash>destroy</on_crash>\n";
        // libvirt sets ACPI S3 and S4 on x86 only.
        if !aarch64 {
            xml += "  <pm>\n    <suspend-to-mem enabled=\"no\"/>\n    <suspend-to-disk enabled=\"no\"/>\n  </pm>\n";
        }
        xml += "  <devices>\n";
        if self.machine == "pc" || self.machine.starts_with("pc-i440fx") {
            // USB 1: old guests have no USB 3 (xHCI) driver.
            xml += "    <controller type=\"usb\" model=\"piix3-uhci\"/>\n";
        } else {
            xml += "    <controller type=\"usb\" model=\"qemu-xhci\" ports=\"15\"/>\n";
        }
        // Period OSes have no driver for the tablet, and QEMU would send
        // the pointer to it instead of the PS/2 mouse. Nor do they have
        // virtio-serial for the agents.
        if retro.is_none() {
            xml += "    <input type=\"tablet\" bus=\"usb\"/>\n";
            if aarch64 {
                // The virt machine has no PS/2 keyboard.
                xml += "    <input type=\"keyboard\" bus=\"usb\"/>\n";
            }
            xml += "    <channel type=\"unix\">\n      <target type=\"virtio\" name=\"org.qemu.guest_agent.0\"/>\n    </channel>\n";
        }
        // A serial console on COM1, as virt-manager adds: VM > Serial
        // Console and `virsh console` open it.
        // aarch64's virt machine has no ISA: its own UART, a PL011.
        xml += if aarch64 {
            "    <serial type=\"pty\">\n      <target type=\"system-serial\" port=\"0\"/>\n    </serial>\n"
        } else {
            "    <serial type=\"pty\">\n      <target type=\"isa-serial\" port=\"0\"/>\n    </serial>\n"
        };
        xml += "    <console type=\"pty\">\n      <target type=\"serial\" port=\"0\"/>\n    </console>\n";
        if self.spice {
            // SPICE, as virt-manager does, with the agent's channel for
            // clipboard sharing and resizing.
            if retro.is_none() {
                xml += "    <channel type=\"spicevmc\">\n      <target type=\"virtio\" name=\"com.redhat.spice.0\"/>\n    </channel>\n";
            }
            xml += "    <graphics type=\"spice\" port=\"-1\" autoport=\"yes\">\n      <listen type=\"address\" address=\"127.0.0.1\"/>\n      <image compression=\"off\"/>\n    </graphics>\n";
        } else {
            xml += "    <graphics type=\"vnc\" port=\"-1\" autoport=\"yes\">\n      <listen type=\"address\" address=\"127.0.0.1\"/>\n    </graphics>\n";
        }
        xml += &format!(
            "    <video>\n      <model type=\"{}\"/>\n    </video>\n",
            esc(&self.video)
        );
        for model in &self.sounds {
            xml += &format!("    <sound model=\"{}\"/>\n", esc(model));
        }
        if self.tpm {
            // QEMU has the CRB interface on x86 only.
            let model = if aarch64 { "tpm-tis" } else { "tpm-crb" };
            xml += &format!(
                "    <tpm model=\"{model}\">\n      <backend type=\"emulator\" version=\"2.0\"/>\n    </tpm>\n"
            );
        }
        if linux {
            xml += "    <rng model=\"virtio\">\n      <backend model=\"random\">/dev/urandom</backend>\n    </rng>\n";
            xml += "    <memballoon model=\"virtio\"/>\n";
        } else if retro.is_some() {
            // libvirt adds a virtio balloon otherwise: an unknown device.
            xml += "    <memballoon model=\"none\"/>\n";
        }
        xml += "  </devices>\n</domain>\n";
        self.finish_xml(xml)
    }

    /// What libvirt's bhyve driver takes: no machine types, CPU models,
    /// Hyper-V, TPM, sound or guest agent; UEFI's framebuffer over VNC.
    fn bhyve_head(&self) -> String {
        let windows = self.os.is_windows();
        let linux = self.os.family == "linux";
        let mut xml = String::from("<domain type=\"bhyve\">\n");
        xml += &format!("  <name>{}</name>\n", escape(self.name.trim()));
        xml += &self.osinfo_metadata();
        xml += &format!("  <memory unit=\"MiB\">{}</memory>\n", self.memory_mib);
        xml += &format!("  <vcpu>{}</vcpu>\n", self.vcpus);
        xml += "  <os>\n    <type arch=\"x86_64\">hvm</type>\n  </os>\n";
        xml += "  <features>\n    <acpi/>\n    <apic/>\n  </features>\n";
        xml += &format!(
            "  <clock offset=\"{}\"/>\n",
            if windows { "localtime" } else { "utc" }
        );
        xml += "  <on_poweroff>destroy</on_poweroff>\n  <on_reboot>restart</on_reboot>\n  <on_crash>destroy</on_crash>\n";
        xml += "  <devices>\n";
        // bhyve allows one input device; the tablet needs its controller.
        xml += "    <controller type=\"usb\" model=\"nec-xhci\"/>\n";
        xml += "    <input type=\"tablet\" bus=\"usb\"/>\n";
        xml += "    <graphics type=\"vnc\" port=\"-1\" autoport=\"yes\">\n      <listen type=\"address\" address=\"127.0.0.1\"/>\n    </graphics>\n";
        xml += "    <video>\n      <model type=\"gop\"/>\n    </video>\n";
        if linux {
            xml += "    <rng model=\"virtio\">\n      <backend model=\"random\">/dev/random</backend>\n    </rng>\n";
        }
        xml += "  </devices>\n</domain>\n";
        xml
    }

    fn osinfo_metadata(&self) -> String {
        if self.os.id == "generic" {
            return String::new();
        }
        format!(
            "  <metadata>\n    <libosinfo:libosinfo xmlns:libosinfo=\"http://libosinfo.org/xmlns/libvirt/domain/1.0\">\n      <libosinfo:os id=\"{}\"/>\n    </libosinfo:libosinfo>\n  </metadata>\n",
            escape(&self.os.id)
        )
    }

    /// Firmware, disks, the CD/DVD drive and network adapters, on top of
    /// the driver-specific skeleton.
    fn finish_xml(&self, xml: String) -> String {
        let mut dom = Domain::parse(&xml).expect("generated domain XML parses");
        dom.set_firmware(self.firmware);
        if let Some(s) = self.storage.as_ref().filter(|_| !self.imports.is_empty()) {
            for name in self.import_names() {
                let path = format!("{}/{name}", s.dir.trim_end_matches('/'));
                dom.add_disk(&NewDisk::file(&path, self.disk_bus.clone()));
            }
        } else if let Some(path) = self.disk_path() {
            dom.add_disk(&NewDisk::file(&path, self.disk_bus.clone()));
        }
        // bhyve can't start with an empty drive.
        if !self.is_bhyve() || self.iso.is_some() {
            let cd_bus = self.cd_bus();
            let cd = dom.add_disk(&NewDisk::cdrom(self.iso.as_deref(), cd_bus));
            // Ejected when the guest first shuts down, so it boots what it
            // installed. Windows setup reboots several times and needs the
            // disc throughout, so it keeps it.
            if self.iso.is_some() && self.creates_disk() && !self.os.is_windows() {
                dom.set_install_media(Some(&cd));
            }
        }
        if self.retro().is_some() {
            dom.add_disk(&NewDisk {
                device: vo_model::DiskDevice::Floppy,
                bus: DiskBus::Fdc,
                source: self.floppy.clone(),
            });
        }
        let cd_scsi = self.cd_bus() == DiskBus::Scsi && (!self.is_bhyve() || self.iso.is_some());
        if self.disk_bus == DiskBus::Scsi || cd_scsi {
            // libvirt would pick an LSI controller, which few guests drive.
            dom.add_device_xml("<controller type='scsi' model='virtio-scsi'/>");
        }
        let Some(network) = &self.network else {
            return dom.to_xml();
        };
        for model in std::iter::once(&self.nic_model).chain(&self.extra_nics) {
            let model = if self.is_bhyve() {
                bhyve_nic_model(model)
            } else {
                model
            };
            dom.add_interface(&Interface {
                source: network.clone(),
                model: Some(model.to_owned()),
                mac: None,
                link_up: true,
            });
        }
        dom.to_xml()
    }
}

/// "Pentium III" for QEMU's `pentium3`.
pub fn cpu_model_label(model: &str) -> String {
    match model {
        "486" => "486".into(),
        "pentium" => "Pentium".into(),
        "pentium2" => "Pentium II".into(),
        "pentium3" => "Pentium III".into(),
        other => other.into(),
    }
}

/// A new disk image's format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiskFormat {
    /// Grows as the guest writes; snapshots of a shut-off VM.
    #[default]
    Qcow2,
    /// Plain bytes: a little faster, no internal snapshots.
    Raw,
}

impl DiskFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Qcow2 => "qcow2",
            Self::Raw => "raw",
        }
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
