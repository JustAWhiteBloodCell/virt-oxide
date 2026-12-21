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
/// `vulkaninfo` if it's installed.
fn vulkan_report() -> Vec<String> {
    let Ok(o) = std::process::Command::new("vulkaninfo").output() else {
        return vec!["vulkaninfo isn't installed (vulkan-tools); can't check dmabuf import".into()];
    };
    let text = String::from_utf8_lossy(&o.stdout);
    let mut out = Vec::new();
    let mut gpu = None;
    for line in text.lines() {
        let l = line.trim();
        if let Some(name) = l
            .strip_prefix("deviceName")
            .and_then(|r| r.split('=').nth(1))
        {
            gpu = Some(name.trim().to_owned());
        }
    }
    let has = |ext: &str| text.contains(ext);
    out.push(format!(
        "Vulkan ({}): VK_EXT_external_memory_dma_buf {}, VK_EXT_image_drm_format_modifier {}",
        gpu.unwrap_or_else(|| "device unknown".into()),
        if has("VK_EXT_external_memory_dma_buf") {
            "yes"
        } else {
            "no"
        },
        if has("VK_EXT_image_drm_format_modifier") {
            "yes"
        } else {
            "no"
        },
    ));
    out
}
