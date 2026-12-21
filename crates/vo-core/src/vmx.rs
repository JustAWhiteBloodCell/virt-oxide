//! Reads VMware Workstation's `.vmx` files, so a VMware VM can move to
//! libvirt with its CPUs, memory, firmware, TPM, disks and adapters.
//!
//! A `.vmx` is `key = "value"` lines. Keys are case-insensitive; devices are
//! `<bus><n>:<unit>.<field>` (`nvme0:0.fileName`) and `ethernet<n>.<field>`.

use std::collections::BTreeMap;

use crate::osinfo::OsDb;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum VmxError {
    #[error("This isn't a VMware .vmx file.")]
    NotVmx,
    #[error("This isn't an OVF descriptor (.ovf).")]
    NotOvf,
}

/// A VMware network adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VmxNic {
    /// `e1000`, `e1000e`, `vmxnet3`, `vlance`.
    pub model: String,
    /// `nat`, `bridged`, `hostonly`, `custom`.
    pub connection: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VmxConfig {
    pub name: String,
    /// VMware's guest OS id, such as `windows11-64` or `ubuntu-64`.
    pub guest_os: String,
    pub memory_mib: u64,
    pub vcpus: u32,
    pub efi: bool,
    pub secure_boot: bool,
    pub tpm: bool,
    /// Hard disk images, as absolute paths, in bus order.
    pub disks: Vec<String>,
    /// An ISO in the CD drive, if its path makes sense on this host.
    pub iso: Option<String>,
    pub nics: Vec<VmxNic>,
}

/// VMware guest OS ids and the libosinfo short ids (tried in order) or
/// search they mean. The first prefix that matches wins.
const GUEST_OS: &[(&str, &[&str], &str)] = &[
    ("windows11", &["win11"], "windows 11"),
    ("windows9srv", &["win2k16"], ""),
    // vSphere's ids, as an OVF's vmw:osType gives them.
    ("windows9server", &["win2k16"], ""),
    ("windows8server", &["win2k12r2"], ""),
    ("windows7server", &["win2k8r2"], ""),
    ("winnetstandard", &["win2k3r2", "win2k3"], ""),
    ("winnetenterprise", &["win2k3r2", "win2k3"], ""),
    ("win2000", &["win2k"], ""),
    ("win98", &["win98"], ""),
    ("win95", &["win95"], ""),
    ("windows2019srvnext", &["win2k22"], ""),
    ("windows2022srvnext", &["win2k25"], ""),
    ("windows2019srv", &["win2k19"], ""),
    // VirtualBox's names (its OVFs say "Windows2019_64").
    ("windows2025", &["win2k25"], ""),
    ("windows2022", &["win2k22"], ""),
    ("windows2019", &["win2k19"], ""),
    ("windows2016", &["win2k16"], ""),
    ("windows2012", &["win2k12r2", "win2k12"], ""),
    ("windows2008", &["win2k8r2", "win2k8"], ""),
    ("windows2003", &["win2k3r2", "win2k3"], ""),
    ("windows2000", &["win2k"], ""),
    ("windows98", &["win98"], ""),
    ("windows95", &["win95"], ""),
    ("windowsxp", &["winxp"], ""),
    ("windowsvista", &["winvista"], ""),
    ("windows81", &["win8.1"], ""),
    ("windows10", &["win10"], "windows 10"),
    ("windows9", &["win10"], "windows 10"),
    ("windows8srv", &["win2k12r2"], ""),
    ("windows8", &["win8.1", "win8"], ""),
    ("windows7srv", &["win2k8r2"], ""),
    ("windows7", &["win7"], ""),
    ("winvista", &["winvista"], ""),
    ("winxp", &["winxp"], ""),
    ("ubuntu", &[], "ubuntu"),
    ("debian13", &["debian13"], "debian"),
    ("debian12", &["debian12"], "debian"),
    ("debian11", &["debian11"], "debian"),
    ("debian10", &["debian10"], "debian"),
    ("debian", &[], "debian"),
    ("fedora", &[], "fedora"),
    ("rhel10", &["rhel10-unknown", "rhel10.0"], ""),
    ("rhel9", &["rhel9-unknown", "rhel9.0"], ""),
    ("rhel8", &["rhel8-unknown", "rhel8.0"], ""),
    ("centos", &[], "centos stream"),
    ("rockylinux", &[], "rocky linux"),
    ("almalinux", &[], "almalinux"),
    ("opensuse", &[], "opensuse"),
    ("sles", &[], "suse linux enterprise server"),
    ("archlinux", &["archlinux"], ""),
    ("redhat", &[], "red hat enterprise linux"),
    ("freebsd", &[], "freebsd"),
];

/// CIM operating system ids (an OVF's `OperatingSystemSection ovf:id`),
/// for descriptors that give no VMware or VirtualBox name, as the guest OS
/// ids above.
const CIM_OS: &[(&str, &str)] = &[
    ("36", "otherlinux"),
    ("42", "freebsd"),
    ("58", "windows2000"),
    ("67", "winxp"),
    ("69", "windows2003"),
    ("73", "winvista"),
    ("76", "windows2008"),
    ("78", "freebsd-64"),
    ("79", "rhel"),
    ("80", "rhel-64"),
    ("82", "sles"),
    ("83", "sles-64"),
    ("93", "ubuntu"),
    ("94", "ubuntu-64"),
    ("95", "debian"),
    ("96", "debian-64"),
    ("99", "otherlinux"),
    ("100", "otherlinux"),
    ("101", "otherlinux-64"),
    ("102", "otherlinux-64"),
    ("105", "windows7"),
    ("106", "centos"),
    ("107", "centos-64"),
];

/// Generic Linux, newest first.
const GENERIC_LINUX: &[&str] = &["linux2024", "linux2022", "linux2020", "linux2018"];

impl VmxConfig {
    /// Parses a `.vmx`; relative disk paths are resolved against `dir`, the
    /// folder the `.vmx` is in.
    pub fn parse(text: &str, dir: &str) -> Result<Self, VmxError> {
        let mut kv: BTreeMap<String, String> = BTreeMap::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let v = v.trim();
            let v = v
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .unwrap_or(v);
            kv.insert(k.trim().to_ascii_lowercase(), v.to_owned());
        }
        let get = |k: &str| kv.get(k).map(String::as_str);
        let yes = |k: &str| get(k).is_some_and(|v| v.eq_ignore_ascii_case("true"));
        if get("config.version").is_none() && get("virtualhw.version").is_none() {
            return Err(VmxError::NotVmx);
        }
        let present = |prefix: &str| {
            get(&format!("{prefix}.present")).is_none_or(|v| !v.eq_ignore_ascii_case("false"))
        };

        let mut disks = Vec::new();
        let mut iso = None;
        // BTreeMap order is bus order: ide, nvme, sata, scsi, each by unit.
        for (key, file) in &kv {
            let Some(dev) = key.strip_suffix(".filename") else {
                continue;
            };
            let is_bus = ["ide", "sata", "scsi", "nvme"]
                .iter()
                .any(|b| dev.starts_with(b) && dev.contains(':'));
            if !is_bus || !present(dev) {
                continue;
            }
            let kind = get(&format!("{dev}.devicetype")).unwrap_or("");
            if kind.starts_with("cdrom") || kind == "atapi-cdrom" {
                if kind == "cdrom-image" && file.starts_with('/') {
                    iso = Some(file.clone());
                }
                continue;
            }
            if !file.to_ascii_lowercase().ends_with(".vmdk") {
                continue;
            }
            disks.push(if file.starts_with('/') {
                file.clone()
            } else {
                format!("{}/{file}", dir.trim_end_matches('/'))
            });
        }

        let mut nics = Vec::new();
        for n in 0.. {
            let prefix = format!("ethernet{n}");
            match get(&format!("{prefix}.present")) {
                None if n > 9 => break,
                None => continue,
                Some(v) if v.eq_ignore_ascii_case("false") => continue,
                Some(_) => {}
            }
            nics.push(VmxNic {
                model: get(&format!("{prefix}.virtualdev"))
                    .unwrap_or("e1000")
                    .to_ascii_lowercase(),
                connection: get(&format!("{prefix}.connectiontype"))
                    .unwrap_or("nat")
                    .to_ascii_lowercase(),
            });
        }

        let efi = get("firmware").is_some_and(|f| f.eq_ignore_ascii_case("efi"));
        Ok(Self {
            name: get("displayname")
                .map(|n| n.replace('/', "-"))
                .unwrap_or_else(|| "Imported VM".into()),
            guest_os: get("guestos").unwrap_or("other").to_ascii_lowercase(),
            memory_mib: get("memsize").and_then(|m| m.parse().ok()).unwrap_or(2048),
            vcpus: get("numvcpus").and_then(|n| n.parse().ok()).unwrap_or(1),
            efi,
            secure_boot: efi && yes("uefi.secureboot.enabled"),
            tpm: yes("vtpm.present"),
            disks,
            iso,
            nics,
        })
    }

    /// Reads an OVF descriptor (the `.ovf` in an `.ova`). Disk files are
    /// resolved against `dir`, where the package's files are (or will be).
    pub fn from_ovf(xml: &str, dir: &str) -> Result<Self, VmxError> {
        use xmltree::{Element, XMLNode};
        let root = Element::parse(xml.as_bytes()).map_err(|_| VmxError::NotOvf)?;
        if root.name != "Envelope" {
            return Err(VmxError::NotOvf);
        }
        fn kids(e: &Element) -> impl Iterator<Item = &Element> {
            e.children.iter().filter_map(XMLNode::as_element)
        }
        fn kid<'a>(e: &'a Element, name: &str) -> Option<&'a Element> {
            kids(e).find(|c| c.name == name)
        }
        fn text(e: &Element, name: &str) -> Option<String> {
            kid(e, name)
                .and_then(|c| c.get_text())
                .map(|t| t.trim().to_owned())
        }
        let attr = |e: &Element, k: &str| e.attributes.get(k).cloned();

        // file id -> href, disk id -> file id.
        let files: BTreeMap<String, String> = kid(&root, "References")
            .into_iter()
            .flat_map(kids)
            .filter(|f| f.name == "File")
            .filter_map(|f| Some((attr(f, "id")?, attr(f, "href")?)))
            .collect();
        let disk_files: BTreeMap<String, String> = kid(&root, "DiskSection")
            .into_iter()
            .flat_map(kids)
            .filter(|d| d.name == "Disk")
            .filter_map(|d| Some((attr(d, "diskId")?, files.get(&attr(d, "fileRef")?)?.clone())))
            .collect();

        let system = kid(&root, "VirtualSystem")
            .or_else(|| kid(&root, "VirtualSystemCollection").and_then(|c| kid(c, "VirtualSystem")))
            .ok_or(VmxError::NotOvf)?;
        let name = text(system, "Name")
            .or_else(|| attr(system, "id"))
            .unwrap_or_else(|| "Imported VM".into())
            .replace('/', "-");
        let os = kid(system, "OperatingSystemSection");
        // vSphere's "debian12_64Guest" and VirtualBox's "Debian12_64" read
        // as the .vmx's "debian12-64".
        let guest_os = os
            .and_then(|o| attr(o, "osType"))
            .or_else(|| os.and_then(|o| text(o, "OSType")))
            .or_else(|| os.and_then(|o| text(o, "Description")))
            .or_else(|| {
                let id = os.and_then(|o| attr(o, "id"))?;
                CIM_OS
                    .iter()
                    .find(|(n, _)| *n == id)
                    .map(|(_, g)| (*g).to_owned())
            })
            .unwrap_or_else(|| "other".into())
            .to_ascii_lowercase()
            .trim_end_matches("guest")
            .replace('_', "-");
        // VirtualBox says EFI in its own section: <vbox:Machine> …
        // <Firmware type="EFI64"/>.
        fn find<'a>(e: &'a Element, name: &str) -> Option<&'a Element> {
            kids(e).find_map(|c| {
                if c.name == name {
                    Some(c)
                } else {
                    find(c, name)
                }
            })
        }
        let vbox_efi = kid(system, "Machine")
            .and_then(|m| find(m, "Firmware"))
            .and_then(|f| attr(f, "type"))
            .is_some_and(|t| t.to_ascii_uppercase().starts_with("EFI"));

        let hw = kid(system, "VirtualHardwareSection").ok_or(VmxError::NotOvf)?;
        let mut vm = Self {
            name,
            guest_os,
            memory_mib: 2048,
            vcpus: 1,
            efi: vbox_efi,
            secure_boot: false,
            tpm: false,
            disks: Vec::new(),
            iso: None,
            nics: Vec::new(),
        };
        for item in kids(hw) {
            match item.name.as_str() {
                "Item" | "EthernetPortItem" | "StorageItem" => {
                    let kind = text(item, "ResourceType").unwrap_or_default();
                    let qty = text(item, "VirtualQuantity").and_then(|q| q.parse::<u64>().ok());
                    match kind.as_str() {
                        "3" => vm.vcpus = qty.unwrap_or(1) as u32,
                        "4" => {
                            let units = text(item, "AllocationUnits").unwrap_or_default();
                            let q = qty.unwrap_or(2048);
                            vm.memory_mib = if units.contains("2^30") {
                                q * 1024
                            } else if units.contains("2^10") {
                                q / 1024
                            } else if units == "byte" {
                                q / (1024 * 1024)
                            } else {
                                q
                            };
                        }
                        "17" => {
                            let res = text(item, "HostResource").unwrap_or_default();
                            let id = res.rsplit('/').next().unwrap_or_default();
                            if let Some(href) = disk_files.get(id) {
                                vm.disks
                                    .push(format!("{}/{href}", dir.trim_end_matches('/')));
                            }
                        }
                        "10" => vm.nics.push(VmxNic {
                            model: text(item, "ResourceSubType")
                                .unwrap_or_else(|| "e1000".into())
                                .to_ascii_lowercase(),
                            connection: text(item, "Connection")
                                .unwrap_or_else(|| "nat".into())
                                .to_ascii_lowercase(),
                        }),
                        _ => {}
                    }
                }
                "Config" => match (attr(item, "key"), attr(item, "value")) {
                    (Some(k), Some(v)) if k == "firmware" => vm.efi = v == "efi",
                    (Some(k), Some(v)) if k == "uefi.secureBoot.enabled" => {
                        vm.secure_boot = v == "true"
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        vm.secure_boot &= vm.efi;
        Ok(vm)
    }

    pub fn is_linux(&self) -> bool {
        is_linux_guest(&self.guest_os)
    }

    /// The libosinfo short id for a VMware guest OS id, if `db` has one.
    pub fn osinfo_id(db: &OsDb, guest_os: &str) -> Option<String> {
        let g = guest_os.to_ascii_lowercase();
        if let Some((_, ids, query)) = GUEST_OS.iter().find(|(p, _, _)| g.starts_with(p)) {
            if let Some(os) = ids.iter().find_map(|id| db.get(id)) {
                return Some(os.short_id.clone());
            }
            if !query.is_empty()
                && let Some(os) = db.search(query).next()
            {
                return Some(os.short_id.clone());
            }
        }
        if is_linux_guest(&g) {
            return GENERIC_LINUX
                .iter()
                .find_map(|id| db.get(id))
                .map(|os| os.short_id.clone());
        }
        None
    }
}

fn is_linux_guest(g: &str) -> bool {
    g.contains("linux")
        || [
            "ubuntu",
            "debian",
            "fedora",
            "rhel",
            "centos",
            "opensuse",
            "sles",
            "rocky",
            "alma",
            "oracle",
            "mandriva",
            "asianux",
            "coreos",
            "photon",
            "amazonlinux",
        ]
        .iter()
        .any(|p| g.starts_with(p))
}
