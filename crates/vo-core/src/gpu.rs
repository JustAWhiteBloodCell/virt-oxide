//! Host GPUs for VM Settings' Display page: which can be passed through
//! and what stands in the way, and which render node virgl or Venus should
//! use.

use vo_libvirt::PciDevice;
use vo_model::Accel;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// Something to know that can't be checked.
    Note,
    Ok,
    Warn,
    Fail,
}

/// One line of a readiness checklist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub level: Level,
    pub text: String,
}

impl Check {
    fn new(level: Level, text: impl Into<String>) -> Self {
        Self {
            level,
            text: text.into(),
        }
    }
}

/// A display-class PCI device and the other functions of its card (HDMI
/// audio, USB-C), which go to a VM with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostGpu {
    pub device: PciDevice,
    /// On the root bus, as integrated graphics are.
    pub integrated: bool,
    pub functions: Vec<PciDevice>,
}

fn is_display(d: &PciDevice) -> bool {
    d.class >> 16 == 0x03
}

fn is_bridge(d: &PciDevice) -> bool {
    d.class >> 16 == 0x06
}

/// `0000:03:00` of `0000:03:00.1`.
fn slot(address: &str) -> &str {
    address.rsplit_once('.').map(|(s, _)| s).unwrap_or(address)
}

/// The host's GPUs, in address order.
pub fn gpus(devices: &[PciDevice]) -> Vec<HostGpu> {
    devices
        .iter()
        .filter(|d| is_display(d))
        .map(|d| HostGpu {
            device: d.clone(),
            integrated: d.address.split(':').nth(1) == Some("00"),
            functions: devices
                .iter()
                .filter(|f| {
                    f.address != d.address && !is_display(f) && slot(&f.address) == slot(&d.address)
                })
                .cloned()
                .collect(),
        })
        .collect()
}

/// Every address that goes to the VM when `gpu` is passed through.
pub fn passthrough_addresses(gpu: &HostGpu) -> Vec<String> {
    std::iter::once(&gpu.device)
        .chain(&gpu.functions)
        .map(|d| d.address.clone())
        .collect()
}

/// "AMD Radeon RX 7800 XT" rather than libvirt's "Advanced Micro Devices,
/// Inc. [AMD/ATI]" and "Navi 32 [Radeon RX 7700 XT / 7800 XT]".
pub fn gpu_name(d: &PciDevice) -> String {
    let Some(model) = d
        .product
        .split_once('[')
        .and_then(|(_, rest)| rest.split_once(']'))
        .map(|(m, _)| m.trim())
    else {
        return d.product.clone();
    };
    let vendor = if d.vendor.starts_with("Intel") {
        "Intel"
    } else if d.vendor.starts_with("Advanced Micro Devices") || d.vendor.starts_with("AMD") {
        "AMD"
    } else if d.vendor.starts_with("NVIDIA") {
        "NVIDIA"
    } else {
        return model.to_owned();
    };
    if model.starts_with(vendor) {
        model.to_owned()
    } else {
        format!("{vendor} {model}")
    }
}

/// Whether `gpu` can go to a VM, and what will happen to the host.
pub fn passthrough_checks(gpu: &HostGpu, devices: &[PciDevice]) -> Vec<Check> {
    let mut out = Vec::new();
    let own = passthrough_addresses(gpu);
    match gpu.device.iommu_group {
        None => out.push(Check::new(
            Level::Fail,
            "The IOMMU is off, so no device can be passed through. Turn on VT-d or AMD-Vi in the host's firmware settings; Intel hosts also need intel_iommu=on on the kernel command line.",
        )),
        Some(n) => {
            let others: Vec<&str> = gpu
                .device
                .group
                .iter()
                .filter(|a| !own.contains(a))
                .filter(|a| {
                    !devices
                        .iter()
                        .any(|d| &d.address == *a && is_bridge(d))
                })
                .map(String::as_str)
                .collect();
            if others.is_empty() {
                let with = if gpu.functions.is_empty() {
                    String::new()
                } else {
                    format!(
                        ", with its {} other function{}",
                        gpu.functions.len(),
                        if gpu.functions.len() == 1 { "" } else { "s" }
                    )
                };
                out.push(Check::new(
                    Level::Ok,
                    format!("Alone in IOMMU group {n}{with}."),
                ));
            } else {
                out.push(Check::new(
                    Level::Fail,
                    format!(
                        "IOMMU group {n} also holds {}, which would have to go to the VM too. Try another PCIe slot.",
                        others.join(", ")
                    ),
                ));
            }
        }
    }
    let drivers: Vec<&str> = std::iter::once(&gpu.device)
        .chain(&gpu.functions)
        .filter_map(|d| d.driver.as_deref())
        .filter(|d| *d != "vfio-pci")
        .collect();
    if drivers.is_empty() {
        out.push(Check::new(Level::Ok, "Bound to vfio-pci, ready for a VM."));
    } else {
        out.push(Check::new(
            Level::Warn,
            format!(
                "The host uses it now ({}). virt-oxide rebinds it to vfio-pci at power on and back after shutdown.",
                drivers.join(", ")
            ),
        ));
    }
    if gpus(devices).len() == 1 {
        out.push(Check::new(
            Level::Warn,
            "This is the host's only GPU: its screen goes dark while the VM runs.",
        ));
    }
    out
}

/// The render node for virgl or Venus: an integrated GPU the VM doesn't
/// take, else any GPU it doesn't take.
pub fn pick_render_node(gpus: &[HostGpu], passed: &[String]) -> Option<String> {
    let free = |g: &&HostGpu| !passed.contains(&g.device.address) && g.device.render_node.is_some();
    gpus.iter()
        .filter(free)
        .find(|g| g.integrated)
        .or_else(|| gpus.iter().find(free))
        .and_then(|g| g.device.render_node.clone())
}

/// Whether 3D acceleration `accel` can work on render node `node`, given
/// the PCI devices the VM takes.
pub fn render_checks(
    accel: Accel,
    node: Option<&str>,
    gpus: &[HostGpu],
    passed: &[String],
) -> Vec<Check> {
    if accel == Accel::Basic {
        return Vec::new();
    }
    let mut out = Vec::new();
    match node {
        None => out.push(Check::new(
            Level::Fail,
            "No render node to draw with: the host has no GPU left under /dev/dri.",
        )),
        Some(n) => match gpus
            .iter()
            .find(|g| g.device.render_node.as_deref() == Some(n))
        {
            Some(g) if passed.contains(&g.device.address) => out.push(Check::new(
                Level::Fail,
                format!(
                    "{} is passed through to this VM, so it can't also render for it. Pick another GPU.",
                    gpu_name(&g.device)
                ),
            )),
            Some(g) => out.push(Check::new(
                Level::Ok,
                format!("Renders on {} ({n}).", gpu_name(&g.device)),
            )),
            None => out.push(Check::new(
                Level::Warn,
                format!("The host doesn't list {n} as a GPU; the VM won't start without it."),
            )),
        },
    }
    out
}

/// Whether the host's QEMU has the display device 3D needs (`qemu`: what
/// it listed, `None` if it couldn't be asked). Without `virtio-vga-gl`
/// libvirt quietly gives a 3D VM a 2D `virtio-vga`, and QEMU then refuses
/// What Venus costs in security, said wherever it is turned on (Settings,
/// Set Up 3D, the user guide).
pub const VENUS_SECURITY: &str = "Venus lowers this VM's security, for now. Its QEMU's seccomp sandbox is loosened so it can start Venus's render server (spawn and elevateprivileges are allowed), and the render server runs the host's GPU driver on what the guest sends it. Don't use Venus for security research or with guests you don't trust.";

/// The wiki's page on why QEMU's seccomp sandbox matters and what Venus
/// gives up (`docs/wiki/Venus-and-the-QEMU-sandbox.md`), linked beside
/// [`VENUS_SECURITY`].
pub const SECCOMP_DOCS_URL: &str =
    "https://github.com/justawhitebloodcell/virt-oxide/wiki/Venus-and-the-QEMU-sandbox";

/// `venus` ("Property 'virtio-vga.venus' not found").
pub fn display_device_checks(accel: Accel, qemu: Option<&crate::host::Qemu3d>) -> Vec<Check> {
    let Some(q) = qemu else {
        return Vec::new();
    };
    if accel == Accel::Basic {
        return Vec::new();
    }
    if q.gl.is_empty() {
        return vec![Check::new(
            Level::Fail,
            "This host's QEMU has no 3D display device (virtio-vga-gl): it comes in a package of its own. Without it the VM gets a 2D display. Set up 3D on the host to install it.",
        )];
    }
    if accel == Accel::Venus && !q.venus {
        return vec![Check::new(
            Level::Fail,
            "This host's QEMU can't run Venus: it needs QEMU 9.2 or newer built with virglrenderer 1.0 or newer. virgl (OpenGL) works.",
        )];
    }
    if accel == Accel::Venus && !q.wrapper {
        return vec![Check::new(
            Level::Fail,
            "libvirt's seccomp sandbox stops QEMU starting Venus's render server. Venus VMs run QEMU through a small wrapper that allows just that for them, and this host doesn't have it yet. Set up 3D on the host to install it.",
        )];
    }
    Vec::new()
}

/// What Venus needs beyond virgl: QEMU 9.2 or newer (libvirt's version
/// number, `None` if unknown) and a Vulkan driver on the host (`None` if
/// the host's files can't be read from here), plus Mesa in the guest,
/// which can only be said.
pub fn venus_checks(qemu: Option<u64>, vulkan: Option<&[String]>) -> Vec<Check> {
    let mut out = Vec::new();
    let v = |n: u64| format!("{}.{}.{}", n / 1_000_000, n / 1000 % 1000, n % 1000);
    out.push(match qemu {
        Some(n) if n >= 9_002_000 => {
            Check::new(Level::Ok, format!("QEMU {} supports Venus.", v(n)))
        }
        Some(n) => Check::new(
            Level::Fail,
            format!(
                "QEMU {} is too old for Venus, which needs 9.2 or newer.",
                v(n)
            ),
        ),
        None => Check::new(
            Level::Warn,
            "Couldn't read the host's QEMU version. Venus needs 9.2 or newer.",
        ),
    });
    out.push(match vulkan {
        None => Check::new(
            Level::Warn,
            "Can't check this host's Vulkan drivers from here. Venus needs one.",
        ),
        Some([]) => Check::new(
            Level::Fail,
            "No Vulkan driver on the host. Install Mesa's Vulkan drivers (mesa-vulkan-drivers).",
        ),
        Some(d) if d.iter().all(|d| d == "lvp") => Check::new(
            Level::Warn,
            "Only the software Vulkan driver (lavapipe) is on the host, so Venus will be slow.",
        ),
        Some(d) => {
            let hw: Vec<&str> = d
                .iter()
                .map(String::as_str)
                .filter(|d| *d != "lvp")
                .collect();
            Check::new(
                Level::Ok,
                format!(
                    "Vulkan driver{} on the host: {}.",
                    if hw.len() == 1 { "" } else { "s" },
                    hw.join(", ")
                ),
            )
        }
    });
    out.push(Check::new(
        Level::Note,
        "The guest needs Mesa 24.2 or newer.",
    ));
    out
}

/// Vulkan drivers installed on this computer, by their ICD file names.
pub fn vulkan_drivers() -> Vec<String> {
    vulkan_drivers_in(&[
        std::path::Path::new("/usr/share/vulkan/icd.d"),
        std::path::Path::new("/etc/vulkan/icd.d"),
        std::path::Path::new("/usr/local/share/vulkan/icd.d"),
    ])
}

/// Driver names ("radeon" of `radeon_icd.x86_64.json`) in ICD folders,
/// sorted, each once.
pub fn vulkan_drivers_in(dirs: &[&std::path::Path]) -> Vec<String> {
    let mut out: Vec<String> = dirs
        .iter()
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flatten()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.ends_with(".json"))
        .map(|n| {
            let stem = n.split('.').next().unwrap_or(&n);
            stem.strip_suffix("_icd").unwrap_or(stem).to_owned()
        })
        .collect();
    out.sort();
    out.dedup();
    out
}
