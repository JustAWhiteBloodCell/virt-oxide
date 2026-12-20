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

#[test]
fn usb_devices_are_read_from_node_devices_without_root_hubs() {
    let xmls = [
        "<device><name>usb_1_3</name><parent>usb_usb1</parent>\
         <capability type='usb_device'><bus>1</bus><device>3</device>\
         <product id='0xc52b'>Unifying Receiver</product>\
         <vendor id='0x046d'>Logitech, Inc.</vendor></capability></device>"
            .to_owned(),
        "<device><name>usb_usb1</name><capability type='usb_device'><bus>1</bus>\
         <device>1</device><product id='0x0002'>2.0 root hub</product>\
         <vendor id='0x1d6b'>Linux Foundation</vendor></capability></device>"
            .to_owned(),
        "<device><name>usb_2_5</name><capability type='usb_device'><bus>2</bus>\
         <device>5</device><product id='0x0407'/><vendor id='0x1050'/></capability></device>"
            .to_owned(),
    ];
    assert_eq!(
        vo_libvirt::parse_usb_devices(&xmls),
        [
            vo_libvirt::UsbDevice {
                vendor_id: 0x046d,
                product_id: 0xc52b,
                vendor: "Logitech, Inc.".into(),
                product: "Unifying Receiver".into(),
                bus: 1,
                device: 3,
            },
            vo_libvirt::UsbDevice {
                vendor_id: 0x1050,
                product_id: 0x0407,
                vendor: String::new(),
                product: String::new(),
                bus: 2,
                device: 5,
            },
        ]
    );
    assert_eq!(
        vo_libvirt::UsbDevice {
            vendor_id: 0x1050,
            product_id: 0x0407,
            vendor: String::new(),
            product: String::new(),
            bus: 2,
            device: 5
        }
        .label(),
        "USB device 1050:0407"
    );
}
