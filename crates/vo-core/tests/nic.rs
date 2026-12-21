//! Network adapter models: every one the host's QEMU emulates, read from
//! `qemu-system-x86_64 -device help` (Will: "i need to be able to choose any
//! available network adapter for my qemu-kvm version").

use vo_core::connection::Driver;
use vo_core::nic::{NicModel, models_for, parse_device_help};

const QEMU_8_2: &str = include_str!("fixtures/qemu/device-help-8.2.txt");

fn ids(models: &[NicModel]) -> Vec<&str> {
    models.iter().map(|m| m.model.as_str()).collect()
}

#[test]
fn every_pci_adapter_the_host_qemu_has_is_offered() {
    let models = parse_device_help(QEMU_8_2);
    let ids = ids(&models);
    for m in ["virtio", "e1000e", "e1000", "rtl8139"] {
        assert!(ids.contains(&m), "{m} in {ids:?}");
    }
    for m in [
        "igb",
        "vmxnet3",
        "pcnet",
        "ne2k_pci",
        "tulip",
        "i82559er",
        "e1000-82545em",
        "virtio-transitional",
        "virtio-non-transitional",
    ] {
        assert!(ids.contains(&m), "{m} in {ids:?}");
    }
    // Not something a libvirt <model> can be: other buses, a switch.
    for m in [
        "ne2k_isa",
        "usb-net",
        "virtio-net-device",
        "xen-net-device",
        "rocker",
    ] {
        assert!(!ids.contains(&m), "{m} left out");
    }
    assert!(!ids.contains(&"virtio-net-pci"), "virtio is libvirt's name");
    let vmx = models.iter().find(|m| m.model == "vmxnet3").unwrap();
    assert_eq!(
        vmx.description.as_deref(),
        Some("VMWare Paravirtualized Ethernet v3")
    );
}

#[test]
fn without_the_hosts_list_the_driver_defaults_are_offered() {
    assert_eq!(
        ids(&models_for(Driver::Qemu, &[])),
        ["e1000e", "rtl8139", "virtio"]
    );
    assert_eq!(ids(&models_for(Driver::Bhyve, &[])), ["e1000", "virtio"]);
    let probed = parse_device_help(QEMU_8_2);
    assert_eq!(models_for(Driver::Qemu, &probed), probed);
    // bhyve has its own few, whatever QEMU says.
    assert_eq!(
        ids(&models_for(Driver::Bhyve, &probed)),
        ["e1000", "virtio"]
    );
}

#[test]
fn output_without_network_devices_gives_nothing() {
    assert!(parse_device_help("").is_empty());
    assert!(parse_device_help("Storage devices:\nname \"ide-hd\", bus IDE\n").is_empty());
}

#[test]
fn adapters_are_listed_in_alphabetical_order() {
    // Will: "i want a drop down, lexicographical". By the name shown,
    // ignoring case (RTL8139 between pcnet and tulip).
    for models in [
        parse_device_help(QEMU_8_2),
        models_for(Driver::Qemu, &[]),
        models_for(Driver::Bhyve, &[]),
    ] {
        let labels: Vec<String> = models.iter().map(|m| m.label().to_lowercase()).collect();
        let mut sorted = labels.clone();
        sorted.sort();
        assert_eq!(labels, sorted);
    }
    let probed = ids(&parse_device_help(QEMU_8_2))
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let at = |m: &str| probed.iter().position(|p| p == m).unwrap();
    assert!(at("e1000") < at("e1000e"));
    assert!(at("pcnet") < at("rtl8139") && at("rtl8139") < at("tulip"));
    assert!(at("virtio") < at("vmxnet3"));
}
