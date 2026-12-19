//! Host PCI devices and render nodes, read from libvirt's node devices.

use vo_libvirt::{PciDevice, parse_node_devices};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/fixtures/nodedev/{name}.xml",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

#[test]
fn pci_devices_carry_their_group_driver_and_render_node() {
    let xmls: Vec<String> = [
        "igpu",
        "dgpu",
        "dgpu-audio",
        "render-igpu",
        "render-dgpu",
        "card-igpu",
    ]
    .iter()
    .map(|n| fixture(n))
    .collect();
    let devs = parse_node_devices(&xmls);
    assert_eq!(devs.len(), 3, "DRM nodes are folded into their PCI device");
    let dgpu = devs.iter().find(|d| d.address == "0000:03:00.0").unwrap();
    assert_eq!(
        dgpu,
        &PciDevice {
            address: "0000:03:00.0".into(),
            class: 0x030000,
            vendor: "Advanced Micro Devices, Inc. [AMD/ATI]".into(),
            product: "Navi 32 [Radeon RX 7700 XT / 7800 XT]".into(),
            driver: Some("amdgpu".into()),
            iommu_group: Some(14),
            group: vec!["0000:03:00.0".into(), "0000:03:00.1".into()],
            render_node: Some("/dev/dri/renderD129".into()),
        }
    );
    let igpu = devs.iter().find(|d| d.address == "0000:00:02.0").unwrap();
    assert_eq!(igpu.render_node.as_deref(), Some("/dev/dri/renderD128"));
    let audio = devs.iter().find(|d| d.address == "0000:03:00.1").unwrap();
    assert_eq!(
        (audio.class, audio.render_node.as_deref()),
        (0x040300, None)
    );
    assert_eq!(devs[0].address, "0000:00:02.0", "sorted by address");
}

#[test]
fn a_host_without_iommu_reports_no_groups() {
    let xml = fixture("igpu").replace(
        "<iommuGroup number='0'>\n      <address domain='0x0000' bus='0x00' slot='0x02' function='0x0'/>\n    </iommuGroup>\n",
        "",
    );
    let devs = parse_node_devices(&[xml]);
    assert_eq!(devs[0].iommu_group, None);
    assert!(devs[0].group.is_empty());
}
