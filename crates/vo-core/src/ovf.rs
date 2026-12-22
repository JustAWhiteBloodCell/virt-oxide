//! Exporting a VM as an OVF package, as VMware Workstation's File > Export
//! to OVF does: an `.ovf` descriptor VMware, VirtualBox and vSphere read,
//! the hard disks as stream-optimized `.vmdk`s, and a SHA-256 manifest;
//! either side by side in a folder or tarred into one `.ova`.

use std::path::{Path, PathBuf};

use vo_libvirt::{Hypervisor, HypervisorError};
use vo_model::{Domain, Firmware, NetSource, PowerState};
use xmltree::{Element, XMLNode};

/// One exported disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportDisk {
    /// Its file name in the package.
    pub file: String,
    /// Virtual size, bytes.
    pub capacity: u64,
    /// The `.vmdk`'s own size, bytes.
    pub size: u64,
}

/// A hard disk of the VM to export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceDisk {
    pub path: String,
    /// QEMU's name for its format (`qcow2`, `raw`).
    pub format: String,
    /// It has snapshot layers under it.
    pub layered: bool,
}

fn kids<'a>(e: &'a Element, name: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
    e.children
        .iter()
        .filter_map(XMLNode::as_element)
        .filter(move |c| c.name == name)
}

fn source_of(e: &Element) -> Option<String> {
    let s = e.get_child("source")?;
    ["file", "dev", "volume"]
        .iter()
        .find_map(|k| s.attributes.get(*k))
        .cloned()
}

/// The VM's hard disks (not CD/DVD or floppy drives), in device order.
pub fn source_disks(d: &Domain) -> Vec<SourceDisk> {
    let Some(devices) = d.element().get_child("devices") else {
        return Vec::new();
    };
    kids(devices, "disk")
        .filter(|e| e.attributes.get("device").is_none_or(|v| v == "disk"))
        .filter_map(|e| {
            let path = source_of(e)?;
            let format = e
                .get_child("driver")
                .and_then(|d| d.attributes.get("type"))
                .cloned()
                .unwrap_or_else(|| vo_model::image_format(&path).to_owned());
            let layered = e
                .get_child("backingStore")
                .is_some_and(|b| b.get_child("source").is_some());
            Some(SourceDisk {
                path,
                format,
                layered,
            })
        })
        .collect()
}

/// The libosinfo id virt-oxide (and virt-manager) record in the VM's
/// metadata, such as `http://debian.org/debian/12`.
pub fn libosinfo_id(d: &Domain) -> Option<String> {
    let meta = d.element().get_child("metadata")?;
    let lib = kids(meta, "libosinfo").next()?;
    kids(lib, "os").next()?.attributes.get("id").cloned()
}

/// The guest OS as an OVF names it: the CIM `ovf:id` and VMware's guest id
/// (`vmw:osType`), from a libosinfo id. Importers that don't know VMware's
/// ids (VirtualBox reads them too) fall back to the CIM id.
pub fn guest_os(libosinfo: Option<&str>) -> (u32, String) {
    let id = libosinfo.unwrap_or_default().to_ascii_lowercase();
    let after = |key: &str| {
        id.split_once(key)
            .map(|(_, v)| v.trim_matches('/').to_owned())
            .unwrap_or_default()
    };
    let major = |key: &str| -> Option<u32> {
        after(key)
            .split(['.', '/', '-'])
            .next()
            .and_then(|v| v.parse().ok())
    };
    if id.contains("microsoft.com/win/") {
        let v = after("microsoft.com/win/");
        let vmw = match v.as_str() {
            "11" => "windows11_64Guest",
            "10" => "windows9_64Guest",
            "8.1" | "8" => "windows8_64Guest",
            "7" => "windows7_64Guest",
            "vista" => "winVista64Guest",
            "xp" => "winXPProGuest",
            "2k25" => "windows2022srvNext_64Guest",
            "2k22" => "windows2019srvNext_64Guest",
            "2k19" => "windows2019srv_64Guest",
            "2k16" => "windows9Server64Guest",
            "2k12r2" | "2k12" => "windows8Server64Guest",
            "2k8r2" | "2k8" => "windows7Server64Guest",
            "2k3r2" | "2k3" => "winNetStandardGuest",
            "2k" => "win2000ProGuest",
            "98" => "win98Guest",
            "95" => "win95Guest",
            _ => "windows9_64Guest",
        };
        let cim = match v.as_str() {
            "xp" => 67,
            "vista" => 73,
            "7" => 105,
            "2k" => 58,
            "2k3r2" | "2k3" => 69,
            "2k8r2" | "2k8" => 76,
            _ => 1,
        };
        return (cim, vmw.into());
    }
    if id.contains("debian.org/debian/") {
        let n = major("debian.org/debian/").unwrap_or(13).clamp(6, 13);
        return (96, format!("debian{n}_64Guest"));
    }
    if id.contains("ubuntu.com") {
        return (94, "ubuntu64Guest".into());
    }
    if id.contains("redhat.com/rhel/") {
        let n = major("redhat.com/rhel/").unwrap_or(9).clamp(7, 10);
        return (80, format!("rhel{n}_64Guest"));
    }
    if id.contains("centos.org") {
        return (107, "centos64Guest".into());
    }
    if id.contains("rockylinux.org") {
        return (101, "rockylinux_64Guest".into());
    }
    if id.contains("almalinux.org") {
        return (101, "almalinux_64Guest".into());
    }
    if id.contains("fedoraproject.org") {
        return (101, "fedora64Guest".into());
    }
    if id.contains("suse.com/sles/") {
        let n = major("suse.com/sles/").unwrap_or(15).clamp(10, 16);
        return (83, format!("sles{n}_64Guest"));
    }
    if id.contains("opensuse.org") {
        return (101, "opensuse64Guest".into());
    }
    if id.contains("freebsd.org/freebsd/") {
        let n = major("freebsd.org/freebsd/").unwrap_or(14).clamp(10, 14);
        return (78, format!("freebsd{n}_64Guest"));
    }
    if id.contains("linux") || id.contains("archlinux") || id.contains("gentoo") {
        return (101, "other5xLinux64Guest".into());
    }
    (102, "otherGuest64".into())
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// An adapter as VMware and VirtualBox name it. virtio has no VMware
/// counterpart: Linux guests get vmxnet3 (which a re-import turns back
/// into virtio), others the e1000e every OS has a driver for.
fn nic_subtype(model: Option<&str>, linux: bool) -> &'static str {
    match model.unwrap_or("virtio") {
        "e1000" | "e1000-82545em" => "E1000",
        "pcnet" | "rtl8139" | "ne2k_pci" => "PCNet32",
        "vmxnet3" => "VmxNet3",
        "virtio" | "virtio-net-pci" if linux => "VmxNet3",
        _ => "E1000e",
    }
}

/// The `.ovf` descriptor for the VM in `domain_xml`, its hard disks
/// exported as `disks` (in [`source_disks`] order).
pub fn descriptor(domain_xml: &str, disks: &[ExportDisk]) -> Result<String, String> {
    let d = Domain::parse(domain_xml).map_err(|e| e.to_string())?;
    let name = esc(d.name());
    let os_id = libosinfo_id(&d);
    let (cim, vmw_os) = guest_os(os_id.as_deref());
    let linux = vmw_os.to_ascii_lowercase().contains("linux")
        || [
            "debian", "ubuntu", "rhel", "centos", "rocky", "alma", "fedora", "sles", "opensuse",
        ]
        .iter()
        .any(|p| vmw_os.starts_with(p));
    let memory_mib = (d.memory_kib() / 1024).max(1);
    let vcpus = d.vcpus();

    let mut out = String::new();
    let mut push = |s: &str| {
        out.push_str(s);
        out.push('\n');
    };
    push(r#"<?xml version="1.0" encoding="UTF-8"?>"#);
    push(&format!(
        "<!--Generated by virt-oxide {}-->",
        env!("CARGO_PKG_VERSION_MAJOR")
    ));
    push(
        r#"<Envelope xmlns="http://schemas.dmtf.org/ovf/envelope/1" xmlns:cim="http://schemas.dmtf.org/wbem/wscim/1/common" xmlns:ovf="http://schemas.dmtf.org/ovf/envelope/1" xmlns:rasd="http://schemas.dmtf.org/wbem/wscim/1/cim-schema/2/CIM_ResourceAllocationSettingData" xmlns:vmw="http://www.vmware.com/schema/ovf" xmlns:vssd="http://schemas.dmtf.org/wbem/wscim/1/cim-schema/2/CIM_VirtualSystemSettingData" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">"#,
    );
    push("  <References>");
    for (i, disk) in disks.iter().enumerate() {
        push(&format!(
            r#"    <File ovf:href="{}" ovf:id="file{}" ovf:size="{}"/>"#,
            esc(&disk.file),
            i + 1,
            disk.size
        ));
    }
    push("  </References>");
    push("  <DiskSection>");
    push("    <Info>Virtual disk information</Info>");
    for (i, disk) in disks.iter().enumerate() {
        push(&format!(
            r#"    <Disk ovf:capacity="{}" ovf:capacityAllocationUnits="byte" ovf:diskId="vmdisk{n}" ovf:fileRef="file{n}" ovf:format="http://www.vmware.com/interfaces/specifications/vmdk.html#streamOptimized"/>"#,
            disk.capacity,
            n = i + 1
        ));
    }
    push("  </DiskSection>");

    let nics = d.interfaces();
    let connection = |s: &NetSource| match s {
        NetSource::Network(n) if n == "default" => "nat".to_owned(),
        NetSource::Network(n) => n.clone(),
        NetSource::Bridge(_) | NetSource::Direct(_) => "bridged".into(),
        _ => "nat".into(),
    };
    let mut networks: Vec<String> = Vec::new();
    for n in &nics {
        let c = connection(&n.source);
        if !networks.contains(&c) {
            networks.push(c);
        }
    }
    push("  <NetworkSection>");
    push("    <Info>The list of logical networks</Info>");
    for n in &networks {
        push(&format!(r#"    <Network ovf:name="{}">"#, esc(n)));
        push(&format!(
            "      <Description>The {} network</Description>",
            esc(n)
        ));
        push("    </Network>");
    }
    push("  </NetworkSection>");

    push(&format!(r#"  <VirtualSystem ovf:id="{name}">"#));
    push("    <Info>A virtual machine</Info>");
    push(&format!("    <Name>{name}</Name>"));
    if let Some(desc) = d.description().filter(|t| !t.trim().is_empty()) {
        push("    <AnnotationSection>");
        push("      <Info>A human-readable annotation</Info>");
        push(&format!("      <Annotation>{}</Annotation>", esc(desc)));
        push("    </AnnotationSection>");
    }
    push(&format!(
        r#"    <OperatingSystemSection ovf:id="{cim}" vmw:osType="{vmw_os}">"#
    ));
    push("      <Info>The kind of installed guest operating system</Info>");
    push("    </OperatingSystemSection>");
    push("    <VirtualHardwareSection>");
    push("      <Info>Virtual hardware requirements</Info>");
    push("      <System>");
    push("        <vssd:ElementName>Virtual Hardware Family</vssd:ElementName>");
    push("        <vssd:InstanceID>0</vssd:InstanceID>");
    push(&format!(
        "        <vssd:VirtualSystemIdentifier>{name}</vssd:VirtualSystemIdentifier>"
    ));
    // Hardware version 14: Workstation 15 and ESXi 6.7 on.
    push("        <vssd:VirtualSystemType>vmx-14</vssd:VirtualSystemType>");
    push("      </System>");
    let mut id = 0;
    let mut item = |lines: &[String]| {
        id += 1;
        let mut s = String::from("      <Item>\n");
        for l in lines {
            s.push_str("        ");
            s.push_str(l);
            s.push('\n');
        }
        s.push_str(&format!(
            "        <rasd:InstanceID>{id}</rasd:InstanceID>\n"
        ));
        s.push_str("      </Item>");
        (id, s)
    };
    let (_, cpu) = item(&[
        "<rasd:AllocationUnits>hertz * 10^6</rasd:AllocationUnits>".into(),
        "<rasd:Description>Number of Virtual CPUs</rasd:Description>".into(),
        format!("<rasd:ElementName>{vcpus} virtual CPU(s)</rasd:ElementName>"),
        "<rasd:ResourceType>3</rasd:ResourceType>".into(),
        format!("<rasd:VirtualQuantity>{vcpus}</rasd:VirtualQuantity>"),
    ]);
    push(&cpu);
    let (_, mem) = item(&[
        "<rasd:AllocationUnits>byte * 2^20</rasd:AllocationUnits>".into(),
        "<rasd:Description>Memory Size</rasd:Description>".into(),
        format!("<rasd:ElementName>{memory_mib}MB of memory</rasd:ElementName>"),
        "<rasd:ResourceType>4</rasd:ResourceType>".into(),
        format!("<rasd:VirtualQuantity>{memory_mib}</rasd:VirtualQuantity>"),
    ]);
    push(&mem);
    // SATA (AHCI): every OS since Windows Vista has a driver, and VMware,
    // VirtualBox and vSphere all offer it.
    let (sata, ctl) = item(&[
        "<rasd:Address>0</rasd:Address>".into(),
        "<rasd:Description>SATA Controller</rasd:Description>".into(),
        "<rasd:ElementName>SATA Controller 0</rasd:ElementName>".into(),
        "<rasd:ResourceSubType>vmware.sata.ahci</rasd:ResourceSubType>".into(),
        "<rasd:ResourceType>20</rasd:ResourceType>".into(),
    ]);
    push(&ctl);
    for i in 0..disks.len() {
        let (_, disk) = item(&[
            format!("<rasd:AddressOnParent>{i}</rasd:AddressOnParent>"),
            format!("<rasd:ElementName>Hard Disk {}</rasd:ElementName>", i + 1),
            format!(
                "<rasd:HostResource>ovf:/disk/vmdisk{}</rasd:HostResource>",
                i + 1
            ),
            format!("<rasd:Parent>{sata}</rasd:Parent>"),
            "<rasd:ResourceType>17</rasd:ResourceType>".into(),
        ]);
        push(&disk);
    }
    for (i, nic) in nics.iter().enumerate() {
        let sub = nic_subtype(nic.model.as_deref(), linux);
        let c = esc(&connection(&nic.source));
        let (_, line) = item(&[
            format!("<rasd:AddressOnParent>{}</rasd:AddressOnParent>", i + 2),
            "<rasd:AutomaticAllocation>true</rasd:AutomaticAllocation>".into(),
            format!("<rasd:Connection>{c}</rasd:Connection>"),
            format!(
                "<rasd:Description>{sub} ethernet adapter on &quot;{c}&quot;</rasd:Description>"
            ),
            format!(
                "<rasd:ElementName>Network adapter {}</rasd:ElementName>",
                i + 1
            ),
            format!("<rasd:ResourceSubType>{sub}</rasd:ResourceSubType>"),
            "<rasd:ResourceType>10</rasd:ResourceType>".into(),
        ]);
        push(&line);
    }
    if let Firmware::Uefi { secure_boot } = d.firmware() {
        push(r#"      <vmw:Config ovf:required="false" vmw:key="firmware" vmw:value="efi"/>"#);
        push(&format!(
            r#"      <vmw:Config ovf:required="false" vmw:key="uefi.secureBoot.enabled" vmw:value="{secure_boot}"/>"#
        ));
    }
    push("    </VirtualHardwareSection>");
    push("  </VirtualSystem>");
    push("</Envelope>");
    Ok(out)
}

/// Turns a disk image into a stream-optimized `.vmdk`.
pub trait DiskConverter {
    /// Writes `src` (in QEMU format `format`) to `out` and returns its
    /// virtual size in bytes.
    fn to_vmdk(&self, src: &Path, format: &str, out: &Path) -> std::io::Result<u64>;
}

/// [`DiskConverter`] with QEMU's `qemu-img`, on this computer.
pub struct QemuImg;

impl QemuImg {
    pub(crate) fn run(args: &[&std::ffi::OsStr]) -> std::io::Result<String> {
        let out = std::process::Command::new("qemu-img")
            .args(args)
            .output()
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    std::io::Error::new(
                        e.kind(),
                        "qemu-img isn't installed on this computer. It comes with QEMU \
                         (the qemu-utils or qemu-img package) and copies the disks.",
                    )
                } else {
                    e
                }
            })?;
        if !out.status.success() {
            return Err(std::io::Error::other(format!(
                "qemu-img: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

impl DiskConverter for QemuImg {
    fn to_vmdk(&self, src: &Path, format: &str, out: &Path) -> std::io::Result<u64> {
        use std::ffi::OsStr;
        Self::run(&[
            OsStr::new("convert"),
            OsStr::new("-q"),
            OsStr::new("-f"),
            OsStr::new(format),
            OsStr::new("-O"),
            OsStr::new("vmdk"),
            OsStr::new("-o"),
            OsStr::new("subformat=streamOptimized"),
            src.as_os_str(),
            out.as_os_str(),
        ])?;
        let info = Self::run(&[
            OsStr::new("info"),
            OsStr::new("--output=json"),
            OsStr::new("-f"),
            OsStr::new("vmdk"),
            out.as_os_str(),
        ])?;
        virtual_size(&info).ok_or_else(|| {
            std::io::Error::other(format!("qemu-img didn't say how big {} is", out.display()))
        })
    }
}

/// The image's `virtual-size` from `qemu-img info --output=json` (the
/// top-level one: `children` and extents have their own).
pub fn virtual_size(json: &str) -> Option<u64> {
    serde_json::from_str::<serde_json::Value>(json)
        .ok()?
        .get("virtual-size")?
        .as_u64()
}

/// Whether `path` names an `.ova` (one file) rather than an `.ovf` (a
/// descriptor with its files beside it).
pub fn is_ova(path: &Path) -> bool {
    !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ovf"))
}

/// `path` as the export will write it: `.ova` added unless it ends in
/// `.ova` or `.ovf`.
pub fn export_path(path: &Path) -> PathBuf {
    match path.extension().map(|e| e.to_ascii_lowercase()) {
        Some(e) if e == "ova" || e == "ovf" => path.to_path_buf(),
        _ => {
            let mut p = path.as_os_str().to_owned();
            p.push(".ova");
            PathBuf::from(p)
        }
    }
}

fn io_err(e: std::io::Error) -> HypervisorError {
    HypervisorError::Libvirt(e.to_string())
}

/// Exports the powered-off VM `name` to `dest` (`.ova`, or `.ovf` with its
/// disks and manifest beside it). Disks virt-oxide can read itself (`local`
/// hosts) are converted where they are; others are downloaded through
/// libvirt first. `progress` hears what's happening.
pub fn export(
    hv: &mut dyn Hypervisor,
    local: bool,
    name: &str,
    dest: &Path,
    convert: &dyn DiskConverter,
    progress: &dyn Fn(String),
) -> vo_libvirt::Result<()> {
    if hv.state(name)? != PowerState::ShutOff {
        return Err(HypervisorError::Libvirt(format!(
            "{name} is running. Shut it down first: a running VM's disks change while they're copied."
        )));
    }
    let xml = hv.domain_xml(name)?;
    let domain = Domain::parse(&xml).map_err(|e| HypervisorError::InvalidXml(e.to_string()))?;
    let sources = source_disks(&domain);
    let ova = is_ova(dest);
    let dir = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .to_path_buf();
    let base = dest
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| name.to_owned());
    // An .ova is put together in a folder beside it; an .ovf's files go
    // straight where they belong.
    let work = if ova {
        dir.join(format!(".{base}.export"))
    } else {
        dir.clone()
    };
    let mut made: Vec<PathBuf> = Vec::new();
    let result = (|| {
        std::fs::create_dir_all(&work).map_err(io_err)?;
        let mut disks = Vec::new();
        let mut members: Vec<(String, PathBuf)> = Vec::new();
        for (i, src) in sources.iter().enumerate() {
            progress(format!(
                "Exporting {name}: disk {} of {}…",
                i + 1,
                sources.len()
            ));
            let file = format!("{base}-disk{}.vmdk", i + 1);
            let out = work.join(&file);
            let readable = local && std::fs::File::open(&src.path).is_ok();
            let size = if readable {
                made.push(out.clone());
                convert.to_vmdk(Path::new(&src.path), &src.format, &out)
            } else {
                if src.layered {
                    return Err(HypervisorError::Libvirt(format!(
                        "{} has snapshots layered on it, which can only be exported on the computer that has it. \
                         Delete {name}'s snapshots, or export it from that computer.",
                        src.path
                    )));
                }
                let download = work.join(format!(".{file}.download"));
                made.push(download.clone());
                hv.download_volume_at(&src.path, &download)?;
                made.push(out.clone());
                let r = convert.to_vmdk(&download, &src.format, &out);
                let _ = std::fs::remove_file(&download);
                r
            }
            .map_err(io_err)?;
            disks.push(ExportDisk {
                file: file.clone(),
                capacity: size,
                size: std::fs::metadata(&out).map_err(io_err)?.len(),
            });
            members.push((file, out));
        }
        progress(format!("Exporting {name}: writing the package…"));
        let ovf_name = format!("{base}.ovf");
        let ovf_path = work.join(&ovf_name);
        let text = descriptor(&xml, &disks).map_err(HypervisorError::InvalidXml)?;
        made.push(ovf_path.clone());
        std::fs::write(&ovf_path, text).map_err(io_err)?;
        let mut manifest = crate::ova::Manifest::default();
        for (n, p) in
            std::iter::once((&ovf_name, &ovf_path)).chain(members.iter().map(|(n, p)| (n, p)))
        {
            let hex = crate::ova::sha256_file(p).map_err(io_err)?;
            manifest
                .0
                .insert(n.clone(), (crate::ova::Algorithm::Sha256, hex));
        }
        let mf_name = format!("{base}.mf");
        let mf_path = work.join(&mf_name);
        made.push(mf_path.clone());
        std::fs::write(&mf_path, manifest.to_text()).map_err(io_err)?;
        if ova {
            let mut all = vec![(ovf_name, ovf_path), (mf_name, mf_path)];
            all.extend(members);
            crate::ova::write_ova(dest, &all).map_err(io_err)?;
        }
        Ok(())
    })();
    if ova {
        let _ = std::fs::remove_dir_all(&work);
    } else if result.is_err() {
        for f in &made {
            let _ = std::fs::remove_file(f);
        }
    }
    result
}
