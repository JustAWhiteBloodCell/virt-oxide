//! `virt-oxide --probe-gl <vm>`: what a VM's SPICE OpenGL display hands
//! over, and whether this host's Vulkan could show it without copying.
//! Will ran it before we decided on zero-copy GPU drawing.

use std::time::Duration;

use vo_libvirt::{Graphics, Hypervisor};
use vo_model::Domain;

/// Runs the probe on `vm` for `seconds` and returns the report.
pub fn run(
    hv: &mut dyn Hypervisor,
    vm: &str,
    seconds: u64,
    multi_plane: bool,
) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let xml = hv.domain_xml(vm).map_err(|e| e.to_string())?;
    let d = Domain::parse(&xml).map_err(|e| e.to_string())?;
    let d3 = d.display3d();
    out.push(format!(
        "{vm}: displays {:?}, SPICE OpenGL {}, 3D {:?}, render node {}",
        d.displays(),
        if d.spice_gl() { "on" } else { "off" },
        d3.accel,
        d3.render_node.as_deref().unwrap_or("(libvirt picks)")
    ));
    let Graphics::Spice(s) = hv.open_graphics(vm).map_err(|e| e.to_string())? else {
        return Err(format!("{vm} has no SPICE display to probe"));
    };
    if !s.local {
        out.push("note: a remote host can't pass GPU buffers; run this on the VM's host".into());
    }
    let sockets = vo_spice::Sockets {
        main: s.main,
        display: s.display,
        inputs: s.inputs,
        cursor: Some(s.cursor),
        playback: None,
    };
    let opts = vo_spice::gl_probe::Options {
        duration: Duration::from_secs(seconds),
        multi_plane,
    };
    out.extend(vo_spice::gl_probe::probe(sockets, opts).map_err(|e| e.to_string())?);
    out.extend(vulkan_report());
    Ok(out)
}

/// Whether the host's Vulkan drivers can take a dmabuf in, from
/// `vulkaninfo` if it's installed: one line per device.
fn vulkan_report() -> Vec<String> {
    let Ok(o) = std::process::Command::new("vulkaninfo").output() else {
        return vec!["vulkaninfo isn't installed (vulkan-tools); can't check dmabuf import".into()];
    };
    let devices = vulkan_devices(&String::from_utf8_lossy(&o.stdout));
    if devices.is_empty() {
        return vec!["vulkaninfo listed no devices".into()];
    }
    let yes = |b: bool| if b { "yes" } else { "no" };
    devices
        .into_iter()
        .map(|d| {
            format!(
                "Vulkan {} ({}): VK_EXT_external_memory_dma_buf {}, VK_EXT_image_drm_format_modifier {}",
                d.name,
                d.kind,
                yes(d.dma_buf),
                yes(d.modifiers)
            )
        })
        .collect()
}

/// A device in `vulkaninfo`'s output and what it can import.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VulkanDevice {
    pub name: String,
    /// `PHYSICAL_DEVICE_TYPE_DISCRETE_GPU` and so on, shortened.
    pub kind: String,
    pub dma_buf: bool,
    pub modifiers: bool,
}

/// Every device in `vulkaninfo`'s full output, each section starting at
/// a `GPUn:` line.
pub fn vulkan_devices(text: &str) -> Vec<VulkanDevice> {
    let mut out: Vec<VulkanDevice> = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        let is_header = line.starts_with("GPU")
            && t.trim_end_matches(':').len() > 3
            && t.ends_with(':')
            && t[3..t.len() - 1].chars().all(|c| c.is_ascii_digit());
        if is_header {
            out.push(VulkanDevice::default());
            continue;
        }
        let Some(d) = out.last_mut() else { continue };
        if let Some(v) = t
            .strip_prefix("deviceName")
            .and_then(|r| r.split('=').nth(1))
            && d.name.is_empty()
        {
            d.name = v.trim().to_owned();
        } else if let Some(v) = t
            .strip_prefix("deviceType")
            .and_then(|r| r.split('=').nth(1))
            && d.kind.is_empty()
        {
            d.kind = v
                .trim()
                .trim_start_matches("PHYSICAL_DEVICE_TYPE_")
                .to_lowercase()
                .replace('_', " ");
        } else if t.starts_with("VK_EXT_external_memory_dma_buf") {
            d.dma_buf = true;
        } else if t.starts_with("VK_EXT_image_drm_format_modifier") {
            d.modifiers = true;
        }
    }
    out
}
