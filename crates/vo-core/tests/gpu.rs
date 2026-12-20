//! Host GPUs: what can be passed through, what can render, and why not.

use vo_core::gpu::{
    Level, gpu_name, gpus, passthrough_addresses, passthrough_checks, pick_render_node,
    render_checks, venus_checks, vulkan_drivers_in,
};
use vo_libvirt::PciDevice;
use vo_model::Accel;

fn dev(address: &str, class: u32, group: Option<(u32, &[&str])>) -> PciDevice {
    PciDevice {
        address: address.into(),
        class,
        iommu_group: group.map(|g| g.0),
        group: group
            .map(|g| g.1.iter().map(|s| s.to_string()).collect())
            .unwrap_or_default(),
        ..Default::default()
    }
}

/// A laptop-ish host: Intel iGPU on bus 0 and an AMD card in its own group
/// with its HDMI audio.
fn host() -> Vec<PciDevice> {
    let mut igpu = dev("0000:00:02.0", 0x030000, Some((0, &["0000:00:02.0"])));
    igpu.vendor = "Intel Corporation".into();
    igpu.product = "Meteor Lake-P [Intel Arc Graphics]".into();
    igpu.driver = Some("i915".into());
    igpu.render_node = Some("/dev/dri/renderD128".into());
    let group = Some((14, &["0000:03:00.0", "0000:03:00.1"][..]));
    let mut dgpu = dev("0000:03:00.0", 0x030000, group);
    dgpu.vendor = "Advanced Micro Devices, Inc. [AMD/ATI]".into();
    dgpu.product = "Navi 32 [Radeon RX 7700 XT / 7800 XT]".into();
    dgpu.driver = Some("amdgpu".into());
    dgpu.render_node = Some("/dev/dri/renderD129".into());
    let mut audio = dev("0000:03:00.1", 0x040300, group);
    audio.driver = Some("snd_hda_intel".into());
    let usb = dev("0000:00:14.0", 0x0c0330, Some((5, &["0000:00:14.0"])));
    vec![igpu, usb, dgpu, audio]
}

#[test]
fn gpus_are_display_class_devices_with_their_sibling_functions() {
    let g = gpus(&host());
    assert_eq!(g.len(), 2);
    assert_eq!(g[0].device.address, "0000:00:02.0");
    assert!(g[0].integrated);
    assert!(g[0].functions.is_empty());
    assert_eq!(g[1].device.address, "0000:03:00.0");
    assert!(!g[1].integrated);
    assert_eq!(g[1].functions.len(), 1, "the HDMI audio function");
    assert_eq!(
        passthrough_addresses(&g[1]),
        vec!["0000:03:00.0", "0000:03:00.1"]
    );
}

#[test]
fn gpu_names_are_short_and_readable() {
    let g = gpus(&host());
    assert_eq!(gpu_name(&g[0].device), "Intel Arc Graphics");
    assert_eq!(gpu_name(&g[1].device), "AMD Radeon RX 7700 XT / 7800 XT");
    let nv = PciDevice {
        vendor: "NVIDIA Corporation".into(),
        product: "AD104 [GeForce RTX 4070]".into(),
        ..Default::default()
    };
    assert_eq!(gpu_name(&nv), "NVIDIA GeForce RTX 4070");
    let plain = PciDevice {
        vendor: "Red Hat, Inc.".into(),
        product: "Virtio 1.0 GPU".into(),
        ..Default::default()
    };
    assert_eq!(gpu_name(&plain), "Virtio 1.0 GPU");
}

#[test]
fn a_cleanly_grouped_card_passes_with_a_rebind_note() {
    let devs = host();
    let g = gpus(&devs);
    let checks = passthrough_checks(&g[1], &devs);
    assert!(checks.iter().all(|c| c.level != Level::Fail), "{checks:?}");
    let texts: Vec<&str> = checks.iter().map(|c| c.text.as_str()).collect();
    assert!(
        texts.iter().any(|t| t.contains("IOMMU group 14")),
        "{texts:?}"
    );
    assert!(
        checks
            .iter()
            .any(|c| c.level == Level::Warn && c.text.contains("amdgpu")),
        "{texts:?}"
    );
}

#[test]
fn vfio_bound_cards_need_no_rebind() {
    let mut devs = host();
    devs[2].driver = Some("vfio-pci".into());
    devs[3].driver = Some("vfio-pci".into());
    let g = gpus(&devs);
    let checks = passthrough_checks(&g[1], &devs);
    assert!(checks.iter().all(|c| c.level == Level::Ok), "{checks:?}");
    assert!(checks.iter().any(|c| c.text.contains("vfio-pci")));
}

#[test]
fn no_iommu_fails_and_says_how_to_turn_it_on() {
    let mut devs = host();
    for d in &mut devs {
        d.iommu_group = None;
        d.group.clear();
    }
    let g = gpus(&devs);
    let checks = passthrough_checks(&g[1], &devs);
    let fail = checks.iter().find(|c| c.level == Level::Fail).unwrap();
    assert!(fail.text.contains("IOMMU"), "{fail:?}");
    // The GPU doesn't say which CPU the host has, so name both switches.
    assert!(fail.text.contains("AMD-Vi"), "{fail:?}");
    assert!(fail.text.contains("intel_iommu=on"), "{fail:?}");
}

#[test]
fn a_shared_group_fails_naming_the_other_devices() {
    let mut devs = host();
    let shared = vec![
        "0000:00:01.0".to_string(),
        "0000:00:14.0".into(),
        "0000:03:00.0".into(),
        "0000:03:00.1".into(),
    ];
    for d in &mut devs {
        if d.iommu_group == Some(14) || d.address == "0000:00:14.0" {
            d.iommu_group = Some(14);
            d.group = shared.clone();
        }
    }
    // The root port is a bridge, which is fine to leave behind.
    let mut port = dev("0000:00:01.0", 0x060400, Some((14, &[])));
    port.group = shared.clone();
    devs.push(port);
    let g = gpus(&devs);
    let checks = passthrough_checks(&g[1], &devs);
    let fail = checks.iter().find(|c| c.level == Level::Fail).unwrap();
    assert!(fail.text.contains("0000:00:14.0"), "{fail:?}");
    assert!(
        !fail.text.contains("0000:00:01.0"),
        "bridges are ok: {fail:?}"
    );
}

#[test]
fn the_only_gpu_warns_that_the_host_screen_goes_dark() {
    let devs: Vec<PciDevice> = host().into_iter().skip(1).collect();
    let g = gpus(&devs);
    assert_eq!(g.len(), 1);
    let checks = passthrough_checks(&g[0], &devs);
    assert!(
        checks
            .iter()
            .any(|c| c.level == Level::Warn && c.text.contains("only GPU")),
        "{checks:?}"
    );
}

#[test]
fn render_node_prefers_the_integrated_gpu_not_passed_through() {
    let g = gpus(&host());
    assert_eq!(
        pick_render_node(&g, &[]).as_deref(),
        Some("/dev/dri/renderD128")
    );
    // With the iGPU passed through, the card renders instead.
    assert_eq!(
        pick_render_node(&g, &["0000:00:02.0".into()]).as_deref(),
        Some("/dev/dri/renderD129")
    );
    assert_eq!(
        pick_render_node(&g, &["0000:00:02.0".into(), "0000:03:00.0".into()]),
        None
    );
}

#[test]
fn render_checks_name_the_gpu_and_catch_conflicts() {
    let g = gpus(&host());
    assert!(render_checks(Accel::Basic, None, &g, &[]).is_empty());

    let ok = render_checks(Accel::Virgl, Some("/dev/dri/renderD128"), &g, &[]);
    assert!(ok.iter().all(|c| c.level == Level::Ok), "{ok:?}");
    assert!(ok[0].text.contains("Intel Arc Graphics"), "{ok:?}");

    let clash = render_checks(
        Accel::Virgl,
        Some("/dev/dri/renderD129"),
        &g,
        &["0000:03:00.0".into()],
    );
    assert!(
        clash
            .iter()
            .any(|c| c.level == Level::Fail && c.text.contains("passed through")),
        "{clash:?}"
    );

    // Venus's own needs are venus_checks'.
    let venus = render_checks(Accel::Venus, Some("/dev/dri/renderD128"), &g, &[]);
    assert_eq!(venus.len(), 1, "{venus:?}");

    let missing = render_checks(Accel::Virgl, Some("/dev/dri/renderD140"), &g, &[]);
    assert!(
        missing.iter().any(|c| c.level == Level::Warn),
        "{missing:?}"
    );

    let none = render_checks(Accel::Virgl, None, &[], &[]);
    assert!(
        none.iter()
            .any(|c| c.level == Level::Fail && c.text.contains("render node")),
        "{none:?}"
    );
}

#[test]
fn venus_checks_the_hosts_qemu_and_vulkan() {
    let radeon = vec!["radeon".to_owned()];
    let good = venus_checks(Some(10_001_000), Some(&radeon));
    assert_eq!(good[0].level, Level::Ok, "{good:?}");
    assert_eq!(good[0].text, "QEMU 10.1.0 supports Venus.");
    assert_eq!(good[1].level, Level::Ok);
    assert_eq!(good[1].text, "Vulkan driver on the host: radeon.");
    assert_eq!(good[2].level, Level::Note);
    assert!(
        good[2].text.contains("Mesa 24.2"),
        "the guest can't be checked"
    );

    let old = venus_checks(Some(8_002_000), Some(&radeon));
    assert_eq!(old[0].level, Level::Fail);
    assert_eq!(
        old[0].text,
        "QEMU 8.2.0 is too old for Venus, which needs 9.2 or newer."
    );

    let none = venus_checks(Some(9_002_000), Some(&[]));
    assert_eq!(none[1].level, Level::Fail);
    assert!(none[1].text.contains("No Vulkan driver"), "{none:?}");

    let software = vec!["lvp".to_owned()];
    let lvp = venus_checks(Some(9_002_000), Some(&software));
    assert_eq!(lvp[1].level, Level::Warn, "only lavapipe: {lvp:?}");

    // A remote host's drivers can't be read from here.
    let remote = venus_checks(None, None);
    assert_eq!(remote[0].level, Level::Warn);
    assert_eq!(remote[1].level, Level::Warn);
}

#[test]
fn vulkan_drivers_are_read_from_icd_files() {
    let dir = std::env::temp_dir().join(format!("vo-icd-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for f in [
        "radeon_icd.x86_64.json",
        "radeon_icd.i686.json",
        "lvp_icd.x86_64.json",
        "nvidia_icd.json",
        "README",
    ] {
        std::fs::write(dir.join(f), "{}").unwrap();
    }
    assert_eq!(
        vulkan_drivers_in(&[dir.as_path(), std::path::Path::new("/nonexistent")]),
        ["lvp", "nvidia", "radeon"]
    );
    std::fs::remove_dir_all(&dir).ok();
}
