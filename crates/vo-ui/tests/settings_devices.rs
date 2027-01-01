//! VM Settings: hard disks, CD/DVD drives and network adapters.

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use vo_model::{DiskBus, Domain, FolderDriver, NetSource};
use vo_snap::{SnapContext, assert_snapshot};
use vo_ui::settings::{SettingsDialog, SettingsEvent, SettingsPage};
use vo_ui::{fixtures, theme::UI_FONT};

fn dialog(cx: &mut TestAppContext) -> (Entity<SettingsDialog>, &mut VisualTestContext) {
    cx.update(vo_ui::init_components);
    let (view, cx) = cx.add_window_view(|_, cx| {
        SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
    });
    cx.run_until_parked();
    (view, cx)
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    cx.run_until_parked();
    let b = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} is drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

/// Opens the dropdown `menu` (unless it is open), scrolls its list until
/// `item` shows and clicks it.
fn pick(cx: &mut VisualTestContext, menu: &'static str, item: &str) {
    let list: &'static str = Box::leak(format!("{menu}-list").into_boxed_str());
    let item: &'static str = Box::leak(item.to_owned().into_boxed_str());
    cx.run_until_parked();
    if cx.debug_bounds(list).is_none() {
        click(cx, menu);
    }
    for _ in 0..60 {
        let l = cx.debug_bounds(list).expect("the list is open");
        let i = cx
            .debug_bounds(item)
            .unwrap_or_else(|| panic!("{item} listed"));
        if i.center().y < l.bottom() && i.center().y > l.top() {
            break;
        }
        let dy = if i.center().y >= l.bottom() {
            -40.
        } else {
            40.
        };
        cx.simulate_event(gpui::ScrollEvent {
            position: l.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(dy))),
            ..Default::default()
        });
        cx.run_until_parked();
    }
    click(cx, item);
}

fn saved(view: &Entity<SettingsDialog>, cx: &mut VisualTestContext) -> Domain {
    let xml = view
        .read_with(cx, |d, _| d.pending_xml())
        .expect("there are changes to save");
    Domain::parse(&xml).unwrap()
}

#[gpui::test]
fn disks_and_adapters_are_in_the_hardware_list(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    // arch-gpu: a virtio disk, an IDE CD drive, one NAT adapter.
    click(cx, "hardware-disk-1");
    assert_eq!(view.read_with(cx, |d, _| d.page()), SettingsPage::Disk(1));
    assert!(
        cx.debug_bounds("cd-iso").is_some(),
        "CD page has the ISO field"
    );
    click(cx, "hardware-network-0");
    assert_eq!(
        view.read_with(cx, |d, _| d.page()),
        SettingsPage::Network(0)
    );
    assert_eq!(view.read_with(cx, |d, _| d.pending_xml()), None);
}

#[gpui::test]
fn ejecting_and_inserting_an_iso(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    click(cx, "hardware-disk-1");
    click(cx, "cd-eject");
    assert_eq!(saved(&view, cx).disks()[1].source, None);
    click(cx, "cd-iso");
    cx.simulate_input("/isos/fedora-41.iso");
    cx.run_until_parked();
    assert_eq!(
        saved(&view, cx).disks()[1].source.as_deref(),
        Some("/isos/fedora-41.iso")
    );
}

#[gpui::test]
fn moving_a_disk_to_sata(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    click(cx, "hardware-disk-0");
    click(cx, "disk-bus-sata");
    let d = saved(&view, cx);
    assert_eq!(d.disks()[0].bus, DiskBus::Sata);
    assert_eq!(d.disks()[0].target, "sda");
}

#[gpui::test]
fn adding_and_removing_hardware(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    click(cx, "add-network");
    assert_eq!(
        view.read_with(cx, |d, _| d.page()),
        SettingsPage::Network(1)
    );
    click(cx, "add-cdrom");
    let d = saved(&view, cx);
    assert_eq!(d.interfaces().len(), 2);
    assert_eq!(d.disks().len(), 3);
    assert_eq!(d.disks()[2].target, "hda", "i440fx: next free IDE slot");

    click(cx, "device-remove");
    assert_eq!(view.read_with(cx, |d, _| d.page()), SettingsPage::Memory);
    assert_eq!(saved(&view, cx).disks().len(), 2);
    click(cx, "hardware-network-0");
    click(cx, "device-remove");
    assert_eq!(view.read_with(cx, |d, _| d.interfaces().len()), 1);
    // What's left equals the original adapter: nothing to save.
    assert_eq!(view.read_with(cx, |d, _| d.pending_xml()), None);
}

/// On aarch64, + CD/DVD adds a SCSI drive, as New VM does.
#[gpui::test]
fn adding_a_cd_dvd_drive_on_aarch64_puts_it_on_scsi(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let (view, cx) = cx.add_window_view(|_, cx| {
        SettingsDialog::new(fixtures::aarch64_vm(), fixtures::aarch64_caps(), cx)
    });
    click(cx, "add-cdrom");
    let d = saved(&view, cx);
    let cd = d.disks().into_iter().last().unwrap();
    assert_eq!(cd.device, vo_model::DiskDevice::Cdrom);
    assert_eq!(cd.bus, DiskBus::Scsi);
    assert!(cd.target.starts_with("sd"), "{}", cd.target);
}

#[gpui::test]
fn bridging_an_adapter_and_naming_the_bridge(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    click(cx, "hardware-network-0");
    click(cx, "net-bridge");
    assert_eq!(
        saved(&view, cx).interfaces()[0].source,
        NetSource::Bridge("br0".into())
    );
    click(cx, "nic-name");
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input("virbr-lan");
    cx.run_until_parked();
    assert_eq!(
        saved(&view, cx).interfaces()[0].source,
        NetSource::Bridge("virbr-lan".into())
    );
    pick(cx, "nic-model", "nic-model-e1000e");
    click(cx, "nic-connected");
    let nic = saved(&view, cx).interfaces()[0].clone();
    assert_eq!(nic.model.as_deref(), Some("e1000e"));
    assert!(!nic.link_up);
    click(cx, "net-nat");
    assert_eq!(
        saved(&view, cx).interfaces()[0].source,
        NetSource::Network("default".into())
    );
}

fn snap() -> SnapContext {
    SnapContext::new(vo_ui::assets::fonts(), UI_FONT)
}

#[test]
fn settings_network_page() {
    let mut s = snap();
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx);
        d.show(SettingsPage::Network(0), cx);
        d
    });
    assert_snapshot!("settings_network_page", image);
}

#[test]
fn settings_cd_page() {
    let mut s = snap();
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx);
        d.show(SettingsPage::Disk(1), cx);
        d
    });
    assert_snapshot!("settings_cd_page", image);
}

fn resources() -> vo_core::host::HostResources {
    vo_core::host::HostResources {
        networks: vec![
            vo_libvirt::NetworkInfo {
                name: "default".into(),
                active: true,
            },
            vo_libvirt::NetworkInfo {
                name: "isolated".into(),
                active: true,
            },
            vo_libvirt::NetworkInfo {
                name: "lab".into(),
                active: false,
            },
        ],
        pools: vec![
            vo_libvirt::PoolInfo {
                name: "default".into(),
                active: true,
                path: Some("/var/lib/libvirt/images".into()),
                available: 300 << 30,
                ..Default::default()
            },
            vo_libvirt::PoolInfo {
                name: "nvme".into(),
                active: true,
                path: Some("/mnt/nvme/vms".into()),
                available: 900 << 30,
                ..Default::default()
            },
            vo_libvirt::PoolInfo {
                name: "ceph".into(),
                active: true,
                path: None,
                available: 0,
                ..Default::default()
            },
        ],
        pci: vec![],
        usb: vec![],
        ..Default::default()
    }
}

fn dialog_with_host(cx: &mut TestAppContext) -> (Entity<SettingsDialog>, &mut VisualTestContext) {
    cx.update(vo_ui::init_components);
    let (view, cx) = cx.add_window_view(|_, cx| {
        SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
            .with_resources(resources())
    });
    cx.run_until_parked();
    (view, cx)
}

#[gpui::test]
fn a_new_hard_disk_is_created_in_a_pool_on_ok(cx: &mut TestAppContext) {
    let (view, cx) = dialog_with_host(cx);
    click(cx, "add-disk");
    assert_eq!(view.read_with(cx, |d, _| d.page()), SettingsPage::Disk(2));
    let d = saved(&view, cx);
    assert_eq!(
        d.disks()[2].source.as_deref(),
        Some("/var/lib/libvirt/images/arch-gpu-1.qcow2")
    );
    assert_eq!(d.disks()[2].target, "vdb");

    click(cx, "disk-size-plus");
    click(cx, "disk-pool-nvme");
    assert!(
        cx.debug_bounds("disk-pool-ceph").is_none(),
        "no directory, no new files"
    );
    let vols = view.read_with(cx, |d, _| d.new_volumes());
    assert_eq!(vols.len(), 1);
    assert_eq!(vols[0].pool, "nvme");
    assert_eq!(vols[0].name, "arch-gpu-1.qcow2");
    assert_eq!(vols[0].capacity, 48 << 30);
    assert_eq!(vols[0].format, "qcow2");
    assert_eq!(
        saved(&view, cx).disks()[2].source.as_deref(),
        Some("/mnt/nvme/vms/arch-gpu-1.qcow2")
    );

    // A second new disk gets the next name; removing one forgets its image.
    click(cx, "add-disk");
    assert_eq!(
        view.read_with(cx, |d, _| d.new_volumes()[1].name.clone()),
        "arch-gpu-2.qcow2"
    );
    click(cx, "device-remove");
    assert_eq!(view.read_with(cx, |d, _| d.new_volumes().len()), 1);
}

#[gpui::test]
fn without_a_pool_there_is_no_new_disk(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    click(cx, "add-disk");
    assert_eq!(view.read_with(cx, |d, _| d.disks().len()), 2);
    assert_eq!(view.read_with(cx, |d, _| d.pending_xml()), None);
}

#[gpui::test]
fn virtual_networks_come_from_the_host(cx: &mut TestAppContext) {
    let (view, cx) = dialog_with_host(cx);
    click(cx, "hardware-network-0");
    click(cx, "net-network");
    assert_eq!(
        saved(&view, cx).interfaces()[0].source,
        NetSource::Network("isolated".into())
    );
    assert!(
        cx.debug_bounds("nic-name").is_none(),
        "a picker, not a text field"
    );
    click(cx, "net-name-lab");
    assert_eq!(
        saved(&view, cx).interfaces()[0].source,
        NetSource::Network("lab".into())
    );
}

#[test]
fn settings_new_disk_page() {
    let mut s = snap();
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
            .with_resources(resources());
        d.add_hard_disk(cx);
        d
    });
    assert_snapshot!("settings_new_disk_page", image);
}

fn usb_dialog(cx: &mut TestAppContext) -> (Entity<SettingsDialog>, &mut VisualTestContext) {
    cx.update(vo_ui::init_components);
    let (view, cx) = cx.add_window_view(|_, cx| {
        SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
            .with_resources(fixtures::local_resources())
    });
    cx.run_until_parked();
    (view, cx)
}

#[gpui::test]
fn host_usb_devices_can_be_passed_through(cx: &mut TestAppContext) {
    let (view, cx) = usb_dialog(cx);
    click(cx, "hardware-usb");
    assert_eq!(view.read_with(cx, |d, _| d.page()), SettingsPage::Usb);
    click(cx, "settings-usb-046d-c52b");
    assert_eq!(saved(&view, cx).usb_hostdevs(), [(0x046d, 0xc52b)]);
    click(cx, "settings-usb-1050-0407");
    click(cx, "settings-usb-046d-c52b");
    assert_eq!(saved(&view, cx).usb_hostdevs(), [(0x1050, 0x0407)]);
}

#[gpui::test]
fn a_passed_through_device_that_is_unplugged_still_shows(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let mut d = Domain::parse(fixtures::ARCH_GPU_XML).unwrap();
    d.add_usb_hostdev(0x0951, 0x1666);
    let xml = d.to_xml();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut s = SettingsDialog::new(Domain::parse(&xml).unwrap(), fixtures::modern_caps(), cx)
            .with_resources(fixtures::local_resources());
        s.show(SettingsPage::Usb, cx);
        s
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-usb-0951-1666").is_some());
    click(cx, "settings-usb-0951-1666");
    assert!(saved(&view, cx).usb_hostdevs().is_empty());
}

#[test]
fn settings_usb_page() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
            .with_resources(fixtures::local_resources());
        d.toggle_usb(0x046d, 0xc52b, cx);
        d.show(SettingsPage::Usb, cx);
        d
    });
    assert_snapshot!("settings_usb_page", image);
}

#[gpui::test]
fn folders_are_shared_and_unshared(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    click(cx, "hardware-folders");
    assert_eq!(view.read_with(cx, |d, _| d.page()), SettingsPage::Folders);
    view.update(cx, |d, cx| d.set_new_folder("/home/will/projects", cx));
    click(cx, "folder-add");
    let folders = saved(&view, cx).shared_folders();
    assert_eq!(folders.len(), 1);
    assert_eq!(folders[0].tag, "projects");
    assert!(cx.debug_bounds("folder-remove-projects").is_some());
    click(cx, "folder-remove-projects");
    assert_eq!(view.read_with(cx, |d, _| d.pending_xml()), None);
}

/// A folder can go over 9p instead: picked before Add, shown on its row,
/// and without the shared memory virtiofs needs.
#[gpui::test]
fn a_folder_can_be_shared_over_9p(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    click(cx, "hardware-folders");
    // virtiofs is the default on QEMU: it's the faster one.
    assert!(cx.debug_bounds("folder-driver-virtiofs").is_some());
    click(cx, "folder-driver-9p");
    view.update(cx, |d, cx| d.set_new_folder("/home/will/projects", cx));
    click(cx, "folder-add");
    let d = saved(&view, cx);
    let folders = d.shared_folders();
    assert_eq!(folders.len(), 1);
    assert_eq!(folders[0].tag, "projects");
    assert_eq!(folders[0].driver, FolderDriver::NineP);
    assert!(!d.to_xml().contains("memoryBacking"), "{}", d.to_xml());
    // The next folder goes the same way unless changed back.
    view.update(cx, |d, cx| d.set_new_folder("/srv/media", cx));
    click(cx, "folder-add");
    assert_eq!(
        saved(&view, cx).shared_folders()[1].driver,
        FolderDriver::NineP
    );
    click(cx, "folder-driver-virtiofs");
    view.update(cx, |d, cx| d.set_new_folder("/srv/iso", cx));
    click(cx, "folder-add");
    assert_eq!(
        saved(&view, cx).shared_folders()[2].driver,
        FolderDriver::Virtiofs
    );
}

/// A folder can be given the name the guest mounts it by when it's added;
/// left blank, it's named after the folder.
#[gpui::test]
fn a_folder_is_named_when_it_is_added(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    click(cx, "hardware-folders");
    assert!(cx.debug_bounds("folder-name").is_some());
    view.update(cx, |d, cx| {
        d.set_new_folder("/home/will/projects", cx);
        d.set_new_folder_name("work", cx);
    });
    click(cx, "folder-add");
    assert_eq!(saved(&view, cx).shared_folders()[0].tag, "work");
    // A name the guest can't use is explained and nothing is added.
    view.update(cx, |d, cx| {
        d.set_new_folder("/srv/media", cx);
        d.set_new_folder_name("my media", cx);
    });
    click(cx, "folder-add");
    assert!(cx.debug_bounds("folder-name-problem").is_some());
    assert_eq!(saved(&view, cx).shared_folders().len(), 1);
    view.update(cx, |d, cx| d.set_new_folder_name("", cx));
    click(cx, "folder-add");
    assert!(cx.debug_bounds("folder-name-problem").is_none());
    assert_eq!(saved(&view, cx).shared_folders()[1].tag, "media");
}

/// What OK sent, newest last.
fn events(
    view: &Entity<SettingsDialog>,
    cx: &mut VisualTestContext,
) -> std::rc::Rc<std::cell::RefCell<Vec<SettingsEvent>>> {
    let events = std::rc::Rc::<std::cell::RefCell<Vec<SettingsEvent>>>::default();
    let seen = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(view, move |_, ev: &SettingsEvent, _| {
            seen.borrow_mut().push(ev.clone())
        })
        .detach()
    });
    events
}

/// A folder typed but never added isn't lost without a word: OK goes to
/// the Shared folders page and says it hasn't been added, and saves
/// nothing until it's added or the boxes are cleared.
#[gpui::test]
fn ok_with_a_folder_typed_but_not_added_says_to_add_it(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    let sent = events(&view, cx);
    click(cx, "hardware-folders");
    view.update(cx, |d, cx| d.set_new_folder("/home/will/projects", cx));
    click(cx, "hardware-memory");
    click(cx, "settings-ok");
    assert!(
        sent.borrow().is_empty(),
        "OK doesn't close: {:?}",
        sent.borrow()
    );
    assert_eq!(view.read_with(cx, |d, _| d.page()), SettingsPage::Folders);
    assert!(cx.debug_bounds("folder-not-added").is_some());
    // Added, the warning goes and OK saves the folder.
    click(cx, "folder-add");
    assert!(cx.debug_bounds("folder-not-added").is_none());
    click(cx, "settings-ok");
    assert!(
        matches!(sent.borrow().last(), Some(SettingsEvent::Save { .. })),
        "{:?}",
        sent.borrow()
    );
}

/// A name typed with no folder warns too; clearing it lets OK through.
#[gpui::test]
fn ok_with_only_a_folder_name_typed_warns_until_it_is_cleared(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    let sent = events(&view, cx);
    click(cx, "hardware-folders");
    view.update(cx, |d, cx| d.set_new_folder_name("work", cx));
    click(cx, "settings-ok");
    assert!(sent.borrow().is_empty());
    assert!(cx.debug_bounds("folder-not-added").is_some());
    view.update(cx, |d, cx| d.set_new_folder_name("  ", cx));
    assert!(cx.debug_bounds("folder-not-added").is_none());
    click(cx, "settings-ok");
    assert!(matches!(sent.borrow().last(), Some(SettingsEvent::Close)));
}

/// A folder typed without its full path can't be added as it is, so the
/// warning doesn't just say to click Add.
#[gpui::test]
fn ok_with_a_folder_that_isnt_a_full_path_says_it_needs_one(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    let sent = events(&view, cx);
    click(cx, "hardware-folders");
    view.update(cx, |d, cx| d.set_new_folder("projects", cx));
    click(cx, "settings-ok");
    assert!(sent.borrow().is_empty());
    assert!(cx.debug_bounds("folder-not-added").is_some());
    let text = view
        .read_with(cx, |d, _| d.folder_not_added_text())
        .expect("a warning");
    assert!(text.contains("starting with /"), "{text}");
}

/// A shared folder's name can be changed afterwards, from its row.
#[gpui::test]
fn a_shared_folder_is_renamed_from_its_row(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    click(cx, "hardware-folders");
    view.update(cx, |d, cx| d.set_new_folder("/home/will/projects", cx));
    click(cx, "folder-add");
    click(cx, "folder-rename-projects");
    assert!(cx.debug_bounds("folder-rename-field").is_some());
    view.update(cx, |d, cx| d.set_folder_rename("my work", cx));
    click(cx, "folder-rename-done");
    // Refused, explained, and still being renamed.
    assert!(cx.debug_bounds("folder-name-problem").is_some());
    assert_eq!(saved(&view, cx).shared_folders()[0].tag, "projects");
    view.update(cx, |d, cx| d.set_folder_rename("work", cx));
    click(cx, "folder-rename-done");
    assert!(cx.debug_bounds("folder-rename-field").is_none());
    let folders = saved(&view, cx).shared_folders();
    assert_eq!(folders[0].tag, "work");
    assert_eq!(folders[0].source, "/home/will/projects");
    assert!(cx.debug_bounds("folder-remove-work").is_some());
}

/// virtiofs can't start without shared memory: adding a virtiofs folder
/// turns it on, the page says so, and the Memory page shows it ticked and
/// held on while a folder needs it.
#[gpui::test]
fn a_virtiofs_folder_turns_on_shared_memory_and_says_so(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    click(cx, "hardware-folders");
    assert!(cx.debug_bounds("folders-shared-memory").is_none());
    view.update(cx, |d, cx| d.set_new_folder("/home/will/projects", cx));
    click(cx, "folder-add");
    assert!(saved(&view, cx).shared_memory());
    assert!(cx.debug_bounds("folders-shared-memory").is_some());
    click(cx, "hardware-memory");
    assert!(view.read_with(cx, |d, _| d.shared_memory_ticked()));
    // Held on: unticking it would stop the folder working.
    click(cx, "memory-shared");
    assert!(saved(&view, cx).shared_memory());
    assert!(cx.debug_bounds("memory-shared-needed").is_some());
}

/// A VM that already has a virtiofs folder but not shared memory (made
/// with virsh or another tool) is put right when its settings open, and
/// told so, rather than failing at its next start.
#[gpui::test]
fn a_vm_whose_virtiofs_folder_lacks_shared_memory_gets_it(cx: &mut TestAppContext) {
    let mut vm = fixtures::arch_gpu();
    vm.add_shared_folder("/srv/media", "media", FolderDriver::Virtiofs);
    vm.set_shared_memory(false);
    assert!(vm.needs_shared_memory() && !vm.shared_memory());
    cx.update(vo_ui::init_components);
    let (view, cx) =
        cx.add_window_view(|_, cx| SettingsDialog::new(vm, fixtures::modern_caps(), cx));
    cx.run_until_parked();
    assert!(saved(&view, cx).shared_memory(), "OK saves the fix");
    click(cx, "hardware-folders");
    assert!(cx.debug_bounds("folders-shared-memory-fixed").is_some());
}

/// Shared memory can be ticked on and off by hand when nothing needs it.
#[gpui::test]
fn shared_memory_is_ticked_on_the_memory_page(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    click(cx, "hardware-memory");
    assert!(!view.read_with(cx, |d, _| d.shared_memory_ticked()));
    click(cx, "memory-shared");
    assert!(saved(&view, cx).shared_memory());
    click(cx, "memory-shared");
    assert_eq!(view.read_with(cx, |d, _| d.pending_xml()), None);
}

/// bhyve has no virtiofs: its folders are 9p, and virtiofs isn't offered.
#[gpui::test]
fn bhyve_shares_folders_over_9p(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let (view, cx) = cx.add_window_view(|_, cx| {
        SettingsDialog::new(fixtures::bhyve_vm(), fixtures::bhyve_caps(), cx)
    });
    cx.run_until_parked();
    click(cx, "hardware-folders");
    assert!(cx.debug_bounds("folder-driver-virtiofs").is_none());
    view.update(cx, |d, cx| d.set_new_folder("/usr/home/will/src", cx));
    click(cx, "folder-add");
    let d = saved(&view, cx);
    assert_eq!(d.shared_folders()[0].driver, FolderDriver::NineP);
    assert!(
        d.to_xml().contains("accessmode=\"passthrough\""),
        "{}",
        d.to_xml()
    );
}

#[test]
fn settings_folders_page() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx);
        d.set_new_folder("/home/will/projects", cx);
        d.add_new_folder(cx);
        d.set_new_folder_driver(vo_model::FolderDriver::NineP, cx);
        d.set_new_folder("/srv/media", cx);
        d.add_new_folder(cx);
        d.show(SettingsPage::Folders, cx);
        d
    });
    assert_snapshot!("settings_folders_page", image);
}

/// OK pressed with a folder typed but not added.
#[test]
fn settings_folders_not_added() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx);
        d.set_new_folder("/home/will/projects", cx);
        d.ok(cx);
        d
    });
    assert_snapshot!("settings_folders_not_added", image);
}

#[test]
fn settings_folders_renaming() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx);
        d.set_new_folder("/home/will/projects", cx);
        d.add_new_folder(cx);
        d.set_new_folder("/srv/media", cx);
        d.set_new_folder_name("films", cx);
        d.add_new_folder(cx);
        d.show(SettingsPage::Folders, cx);
        d.start_renaming_folder("projects", cx);
        d.set_folder_rename("films", cx);
        d.finish_renaming_folder(cx);
        d
    });
    assert_snapshot!("settings_folders_renaming", image);
}

#[test]
fn settings_memory_shared_for_folders() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx);
        d.set_new_folder("/home/will/projects", cx);
        d.add_new_folder(cx);
        d.show(SettingsPage::Memory, cx);
        d
    });
    assert_snapshot!("settings_memory_shared_for_folders", image);
}

#[gpui::test]
fn guest_integration_devices_are_ticked_on_and_off(cx: &mut TestAppContext) {
    use vo_model::Extra;
    let (view, cx) = dialog(cx);
    click(cx, "hardware-integration");
    assert_eq!(
        view.read_with(cx, |d, _| d.page()),
        SettingsPage::Integration
    );
    let had = fixtures::arch_gpu().has_extra(Extra::Tablet);
    click(cx, "settings-extra-tablet");
    assert_eq!(saved(&view, cx).has_extra(Extra::Tablet), !had);
    click(cx, "settings-extra-spice-agent");
    assert!(saved(&view, cx).has_extra(Extra::SpiceAgent));
}

#[gpui::test]
fn clipboard_sharing_is_switched_off_for_this_vm(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    click(cx, "hardware-integration");
    assert!(fixtures::arch_gpu().clipboard_shared());
    click(cx, "settings-clipboard");
    let d = saved(&view, cx);
    assert!(!d.clipboard_shared());
    assert!(d.to_xml().contains("copypaste=\"no\""), "{}", d.to_xml());
    click(cx, "settings-clipboard");
    assert_eq!(
        view.read_with(cx, |d, _| d.pending_xml()),
        None,
        "back on is as it was"
    );
}

#[gpui::test]
fn a_vm_without_spice_cannot_switch_clipboard_sharing(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let vnc = fixtures::ARCH_GPU_XML.replace(
        "<graphics type='spice' autoport='yes'/>",
        "<graphics type='vnc' port='-1'/>",
    );
    let domain = Domain::parse(&vnc).unwrap();
    let (view, cx) =
        cx.add_window_view(move |_, cx| SettingsDialog::new(domain, fixtures::modern_caps(), cx));
    view.update(cx, |d, cx| d.show(SettingsPage::Integration, cx));
    click(cx, "settings-clipboard");
    assert_eq!(view.read_with(cx, |d, _| d.pending_xml()), None);
}

#[test]
fn settings_integration_page() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx);
        d.show(SettingsPage::Integration, cx);
        d
    });
    assert_snapshot!("settings_integration_page", image);
}

#[gpui::test]
fn boot_order_is_ticked_and_moved(cx: &mut TestAppContext) {
    let (view, cx) = dialog(cx);
    click(cx, "hardware-boot");
    assert_eq!(view.read_with(cx, |d, _| d.page()), SettingsPage::Boot);
    // arch-gpu boots from its disk only; put the CD first, as for an
    // install.
    click(cx, "boot-hdc");
    click(cx, "boot-up-hdc");
    let order: Vec<(String, bool)> = saved(&view, cx)
        .boot_order()
        .into_iter()
        .map(|b| (b.id, b.enabled))
        .collect();
    assert_eq!(
        order,
        [
            ("hdc".into(), true),
            ("vda".into(), true),
            ("net0".into(), false)
        ]
    );
    click(cx, "boot-down-hdc");
    assert_eq!(saved(&view, cx).boot_order()[0].id, "vda");
    click(cx, "boot-menu");
    assert!(saved(&view, cx).boot_menu());
}

#[test]
fn settings_boot_page() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx);
        d.show(SettingsPage::Boot, cx);
        d
    });
    assert_snapshot!("settings_boot_page", image);
}

#[gpui::test]
fn help_explains_the_page_that_is_open(cx: &mut TestAppContext) {
    let (_view, cx) = dialog(cx);
    assert!(cx.debug_bounds("settings-help-panel").is_none());
    click(cx, "settings-help");
    assert!(cx.debug_bounds("settings-help-panel").is_some());
    // It stays open while you move between pages, and Help hides it.
    click(cx, "hardware-boot");
    assert!(cx.debug_bounds("settings-help-panel").is_some());
    click(cx, "settings-help");
    assert!(cx.debug_bounds("settings-help-panel").is_none());
}

/// On bhyve an adapter can't be macvtap, its models are virtio and e1000,
/// and a bridge is called bridge0.
#[gpui::test]
fn bhyve_adapters_offer_what_bhyve_has(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let (view, cx) = cx.add_window_view(|_, cx| {
        SettingsDialog::new(fixtures::bhyve_vm(), fixtures::bhyve_caps(), cx)
    });
    cx.run_until_parked();
    click(cx, "add-network");
    assert!(cx.debug_bounds("net-direct").is_none());
    click(cx, "nic-model");
    assert!(cx.debug_bounds("nic-model-e1000e").is_none());
    assert!(cx.debug_bounds("nic-model-rtl8139").is_none());
    pick(cx, "nic-model", "nic-model-e1000");
    click(cx, "net-bridge");
    let nic = saved(&view, cx).interfaces()[0].clone();
    assert_eq!(nic.source, NetSource::Bridge("bridge0".into()));
    assert_eq!(nic.model.as_deref(), Some("e1000"));
}

#[gpui::test]
fn an_adapter_can_be_any_model_the_hosts_qemu_has(cx: &mut TestAppContext) {
    let mut res = resources();
    res.nic_models = vo_core::nic::parse_device_help(include_str!(
        "../../vo-core/tests/fixtures/qemu/device-help-8.2.txt"
    ));
    cx.update(vo_ui::init_components);
    let (view, cx) = cx.add_window_view(move |_, cx| {
        SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx).with_resources(res)
    });
    cx.run_until_parked();
    click(cx, "hardware-network-0");
    click(cx, "nic-model");
    assert!(cx.debug_bounds("nic-model-igb").is_some());
    pick(cx, "nic-model", "nic-model-vmxnet3");
    assert_eq!(
        saved(&view, cx).interfaces()[0].model.as_deref(),
        Some("vmxnet3")
    );
}

#[gpui::test]
fn the_adapter_model_is_an_alphabetical_dropdown(cx: &mut TestAppContext) {
    // Will: "i want a drop down, lexicographical".
    let mut res = resources();
    res.nic_models = vo_core::nic::parse_device_help(include_str!(
        "../../vo-core/tests/fixtures/qemu/device-help-8.2.txt"
    ));
    cx.update(vo_ui::init_components);
    let (view, cx) = cx.add_window_view(move |_, cx| {
        SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx).with_resources(res)
    });
    cx.run_until_parked();
    click(cx, "hardware-network-0");
    assert!(cx.debug_bounds("nic-model-list").is_none());
    assert!(cx.debug_bounds("nic-model-igb").is_none());
    click(cx, "nic-model");
    let y = |cx: &mut VisualTestContext, id: &'static str| cx.debug_bounds(id).unwrap().top();
    assert!(y(cx, "nic-model-e1000") < y(cx, "nic-model-igb"));
    assert!(y(cx, "nic-model-igb") < y(cx, "nic-model-pcnet"));
    assert!(y(cx, "nic-model-pcnet") < y(cx, "nic-model-rtl8139"));
    assert!(y(cx, "nic-model-rtl8139") < y(cx, "nic-model-virtio"));
    click(cx, "nic-model");
    assert!(cx.debug_bounds("nic-model-list").is_none());
    pick(cx, "nic-model", "nic-model-pcnet");
    assert_eq!(
        saved(&view, cx).interfaces()[0].model.as_deref(),
        Some("pcnet")
    );
    assert!(cx.debug_bounds("nic-model-list").is_none());
}

#[gpui::test]
fn a_serial_console_is_added_and_configured_in_settings(cx: &mut TestAppContext) {
    // Will: "we should be able to configure serial console in the edit
    // configuration".
    let (view, cx) = dialog(cx);
    click(cx, "hardware-serial");
    assert!(cx.debug_bounds("serial-type-isa").is_none(), "none yet");
    click(cx, "serial-enabled");
    assert_eq!(
        saved(&view, cx).serial_port(),
        Some(vo_model::SerialPort::Isa)
    );
    click(cx, "serial-type-pci");
    assert_eq!(
        saved(&view, cx).serial_port(),
        Some(vo_model::SerialPort::Pci)
    );
    click(cx, "serial-type-usb");
    assert_eq!(
        saved(&view, cx).serial_port(),
        Some(vo_model::SerialPort::Usb)
    );
    // Off again: back to how it was, nothing to save.
    click(cx, "serial-enabled");
    assert!(view.read_with(cx, |d, _| d.pending_xml()).is_none());
}

#[test]
fn settings_serial_page() {
    let mut s = snap();
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut d = SettingsDialog::new(fixtures::win11(), fixtures::modern_caps(), cx);
        d.show(SettingsPage::Serial, cx);
        d
    });
    assert_snapshot!("settings_serial_page", image);
}

/// A DOS VM's floppy drive takes a boot disk image and ejects it, like
/// the CD drive, and stays on the floppy controller.
fn dos_dialog(cx: &mut TestAppContext) -> (Entity<SettingsDialog>, &mut VisualTestContext) {
    cx.update(vo_ui::init_components);
    let (view, cx) =
        cx.add_window_view(|_, cx| SettingsDialog::new(dos_vm(), fixtures::modern_caps(), cx));
    cx.run_until_parked();
    (view, cx)
}

fn dos_vm() -> Domain {
    let db = vo_core::osinfo::OsDb::builtin();
    let mut vm = vo_core::new_vm::NewVm::new(
        &db.profile("msdos6.22").unwrap(),
        &fixtures::modern_caps(),
        &[],
    );
    vm.existing_disk = Some("/var/lib/libvirt/images/dos.qcow2".into());
    vm.floppy = Some("/isos/dos622-disk1.img".into());
    Domain::parse(&vm.to_xml()).unwrap()
}

#[gpui::test]
fn a_floppy_drive_takes_and_ejects_a_disk_image(cx: &mut TestAppContext) {
    let (view, cx) = dos_dialog(cx);
    // The hard disk, the CD drive, then the floppy drive.
    click(cx, "hardware-disk-2");
    assert!(cx.debug_bounds("disk-bus-sata").is_none(), "no bus to pick");
    click(cx, "cd-eject");
    assert_eq!(saved(&view, cx).disks()[2].source, None);
    click(cx, "cd-iso");
    cx.simulate_input("/isos/dos622-disk2.img");
    cx.run_until_parked();
    let d = saved(&view, cx);
    assert_eq!(
        d.disks()[2].source.as_deref(),
        Some("/isos/dos622-disk2.img")
    );
    assert_eq!(d.disks()[2].bus, DiskBus::Fdc);
}

#[test]
fn settings_floppy_page() {
    let mut s = SnapContext::new(vo_ui::assets::fonts(), UI_FONT);
    let image = s.render_view(size(px(1040.), px(700.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut d = SettingsDialog::new(dos_vm(), fixtures::modern_caps(), cx);
        d.show(SettingsPage::Disk(2), cx);
        d
    });
    assert_snapshot!("settings_floppy_page", image);
}

#[gpui::test]
fn a_disk_added_on_zfs_is_a_raw_block_device(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let mut res = resources();
    res.pools.push(vo_libvirt::PoolInfo {
        name: "zvols".into(),
        active: true,
        path: Some("/dev/zvol/tank0/vms".into()),
        kind: "zfs".into(),
        ..Default::default()
    });
    let (view, cx) = cx.add_window_view(|_, cx| {
        let mut d = SettingsDialog::new(fixtures::arch_gpu(), fixtures::modern_caps(), cx)
            .with_resources(res);
        d.add_hard_disk(cx);
        d
    });
    cx.run_until_parked();
    let qcow2 = view.read_with(cx, |d, _| d.new_volumes()[0].clone());
    assert_eq!(qcow2.format, "qcow2");
    click(cx, "disk-pool-zvols");
    let v = view.read_with(cx, |d, _| d.new_volumes()[0].clone());
    assert_eq!((v.pool.as_str(), v.format.as_str()), ("zvols", "raw"));
    assert!(!v.name.contains('.'), "{}", v.name);
    let xml = saved(&view, cx).to_xml();
    let source = format!("<source dev=\"/dev/zvol/tank0/vms/{}\"", v.name);
    assert!(xml.contains(&source), "{xml}");
    // And back to a folder.
    click(cx, "disk-pool-default");
    assert_eq!(view.read_with(cx, |d, _| d.new_volumes()[0].clone()), qcow2);
    assert!(!saved(&view, cx).to_xml().contains("/dev/zvol"));
}

/// arch-gpu with the MAC address libvirt gave its NAT adapter.
fn vm_with_mac() -> Domain {
    let mut vm = fixtures::arch_gpu();
    vm.replace_device_xml(
        "interface",
        0,
        "<interface type='network'><mac address='52:54:00:12:34:56'/>\
         <source network='default'/><model type='virtio'/></interface>",
    )
    .unwrap();
    vm
}

/// A running VM with one NAT adapter that libvirt gave a MAC address.
fn running_dialog(cx: &mut TestAppContext) -> (Entity<SettingsDialog>, &mut VisualTestContext) {
    cx.update(vo_ui::init_components);
    let vm = vm_with_mac();
    let (view, cx) = cx.add_window_view(|_, cx| {
        SettingsDialog::new(vm, fixtures::modern_caps(), cx)
            .running(true)
            .tints(true)
    });
    cx.run_until_parked();
    (view, cx)
}

/// Moving a running VM's adapter to another network, or disconnecting it,
/// goes to the running VM; a new adapter model waits for the next power on.
#[gpui::test]
fn a_running_vms_network_change_says_it_applies_now(cx: &mut TestAppContext) {
    let (_view, cx) = running_dialog(cx);
    click(cx, "hardware-network-0");
    click(cx, "net-bridge");
    assert!(cx.debug_bounds("live-note").is_some());
    assert!(cx.debug_bounds("next-boot-note").is_none());
    click(cx, "nic-connected");
    assert!(cx.debug_bounds("live-note").is_some());
    pick(cx, "nic-model", "nic-model-e1000e");
    assert!(cx.debug_bounds("live-note").is_none());
    assert!(cx.debug_bounds("next-boot-note").is_some());
}

/// A VM that's off has nothing running to change.
#[gpui::test]
fn a_stopped_vms_network_change_waits_for_power_on(cx: &mut TestAppContext) {
    let (_view, cx) = dialog(cx);
    click(cx, "hardware-network-0");
    click(cx, "net-bridge");
    assert!(cx.debug_bounds("live-note").is_none());
    assert!(cx.debug_bounds("next-boot-note").is_some());
}

/// Settings a running VM takes at once are marked orange, those it takes
/// at its next power on blue: Connected, NAT, Bridged and Virtual network
/// and the bridge's name, against Direct, User mode and the adapter model.
#[gpui::test]
fn the_network_page_marks_what_changes_while_the_vm_runs(cx: &mut TestAppContext) {
    let (_view, cx) = running_dialog(cx);
    click(cx, "hardware-network-0");
    for hot in [
        "nic-connected-hot",
        "net-nat-hot",
        "net-bridge-hot",
        "net-network-hot",
        "nic-remove-hot",
    ] {
        assert!(cx.debug_bounds(hot).is_some(), "{hot}");
    }
    for cold in ["net-direct-cold", "net-user-cold", "nic-model-cold"] {
        assert!(cx.debug_bounds(cold).is_some(), "{cold}");
    }
    click(cx, "net-bridge");
    assert!(cx.debug_bounds("nic-name-hot").is_some());
}

/// Without the tints, an adapter the VM has still says when its change
/// lands: a new model waits for the next power on.
#[gpui::test]
fn without_tints_a_running_adapters_model_change_waits(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let (_view, cx) = cx.add_window_view(|_, cx| {
        SettingsDialog::new(vm_with_mac(), fixtures::modern_caps(), cx).running(true)
    });
    cx.run_until_parked();
    click(cx, "hardware-network-0");
    pick(cx, "nic-model", "nic-model-e1000e");
    assert!(cx.debug_bounds("live-note").is_none());
    assert!(cx.debug_bounds("next-boot-note").is_some());
}

/// Without the tints chosen in Preferences, the page has none.
#[gpui::test]
fn settings_are_not_tinted_unless_preferences_say(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let (_view, cx) = cx.add_window_view(|_, cx| {
        SettingsDialog::new(vm_with_mac(), fixtures::modern_caps(), cx).running(true)
    });
    cx.run_until_parked();
    click(cx, "hardware-network-0");
    assert!(cx.debug_bounds("nic-connected-hot").is_none());
    assert!(cx.debug_bounds("nic-model-cold").is_none());
    click(cx, "net-bridge");
    assert!(
        cx.debug_bounds("live-note").is_some(),
        "the note still says so"
    );
}

/// A new adapter has nothing running to change yet: no marks.
#[gpui::test]
fn adapters_nothing_running_can_change_have_no_marks(cx: &mut TestAppContext) {
    let (_view, cx) = running_dialog(cx);
    click(cx, "add-network");
    assert!(cx.debug_bounds("nic-connected-hot").is_none());
    assert!(cx.debug_bounds("nic-model-cold").is_none());
}

/// Every page is tinted: orange for what a running VM takes at once
/// (memory up to what it started with, CD/DVD media, USB devices,
/// removing a VirtIO disk), blue for the rest.
#[gpui::test]
fn every_settings_page_marks_what_changes_while_the_vm_runs(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let (_view, cx) = cx.add_window_view(|_, cx| {
        SettingsDialog::new(vm_with_mac(), fixtures::modern_caps(), cx)
            .with_resources(fixtures::local_resources())
            .running(true)
            .tints(true)
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("swap-legend").is_some());
    // arch-gpu has 16 GiB: less is taken at once, more waits.
    click(cx, "hardware-memory");
    assert!(cx.debug_bounds("memory-hot").is_some());
    assert!(cx.debug_bounds("memory-shared-cold").is_some());
    click(cx, "memory-preset-8");
    assert!(cx.debug_bounds("live-note").is_some());
    click(cx, "memory-preset-32");
    assert!(cx.debug_bounds("memory-cold").is_some());
    assert!(cx.debug_bounds("next-boot-note").is_some());
    assert!(cx.debug_bounds("live-note").is_none());

    // The VirtIO disk unplugs; its bus and image wait.
    click(cx, "hardware-disk-0");
    for id in ["device-remove-hot", "disk-bus-cold", "disk-image-cold"] {
        assert!(cx.debug_bounds(id).is_some(), "{id}");
    }
    // Moved to SATA, it's the same disk: that waits for the next power on.
    click(cx, "disk-bus-sata");
    assert!(cx.debug_bounds("live-note").is_none());
    assert!(cx.debug_bounds("next-boot-note").is_some());
    // An IDE CD drive changes media at once but doesn't unplug.
    click(cx, "hardware-disk-1");
    assert!(cx.debug_bounds("cd-iso-hot").is_some());
    assert!(cx.debug_bounds("device-remove-cold").is_some());
    click(cx, "cd-eject");
    assert!(cx.debug_bounds("live-note").is_some());

    click(cx, "hardware-usb");
    assert!(cx.debug_bounds("settings-usb-046d-c52b-hot").is_some());
    click(cx, "settings-usb-046d-c52b");
    assert!(cx.debug_bounds("live-note").is_some());

    click(cx, "hardware-processors");
    assert!(cx.debug_bounds("cpu-cold").is_some());
    click(cx, "hardware-boot");
    assert!(cx.debug_bounds("boot-order-cold").is_some());
    assert!(cx.debug_bounds("boot-menu-cold").is_some());
    // An adapter added is plugged in when there's a slot for it.
    click(cx, "add-network");
    assert!(cx.debug_bounds("live-note").is_some());
    assert!(cx.debug_bounds("next-boot-note").is_none());
}

/// A VM that's off takes everything at its next power on: no tints.
#[gpui::test]
fn a_stopped_vms_settings_have_no_tints(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let (_view, cx) = cx.add_window_view(|_, cx| {
        SettingsDialog::new(vm_with_mac(), fixtures::modern_caps(), cx).tints(true)
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("swap-legend").is_none());
    click(cx, "hardware-memory");
    assert!(cx.debug_bounds("memory-hot").is_none());
    assert!(cx.debug_bounds("memory-cold").is_none());
}

const NETWORK_MARKS: [&str; 8] = [
    "nic-connected-hot",
    "net-nat-hot",
    "net-bridge-hot",
    "net-network-hot",
    "nic-remove-hot",
    "net-direct-cold",
    "net-user-cold",
    "nic-model-cold",
];

/// The Network adapter page of a VM that's off has no tints either, and
/// they come and go as the VM starts and stops with its settings open.
#[gpui::test]
fn tints_show_only_while_the_vm_is_on(cx: &mut TestAppContext) {
    cx.update(vo_ui::init_components);
    let (view, cx) = cx.add_window_view(|_, cx| {
        SettingsDialog::new(vm_with_mac(), fixtures::modern_caps(), cx)
            .with_resources(fixtures::local_resources())
            .tints(true)
    });
    cx.run_until_parked();
    click(cx, "hardware-network-0");
    for id in NETWORK_MARKS {
        assert!(cx.debug_bounds(id).is_none(), "{id}");
    }
    view.update(cx, |d, cx| d.set_running(true, cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("swap-legend").is_some());
    for id in NETWORK_MARKS {
        assert!(cx.debug_bounds(id).is_some(), "{id}");
    }
    view.update(cx, |d, cx| d.set_running(false, cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("swap-legend").is_none());
    for id in NETWORK_MARKS {
        assert!(cx.debug_bounds(id).is_none(), "{id}");
    }
}

#[test]
fn settings_network_page_running() {
    let mut s = snap();
    let image = s.render_view(size(px(1040.), px(760.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut d = SettingsDialog::new(vm_with_mac(), fixtures::modern_caps(), cx)
            .running(true)
            .tints(true);
        d.show(SettingsPage::Network(0), cx);
        let nic = vo_model::Interface {
            source: NetSource::Bridge("br0".into()),
            ..d.interfaces()[0].clone()
        };
        d.set_interface(nic, cx);
        d
    });
    assert_snapshot!("settings_network_page_running", image);
}

/// A running VM's pages with the tints on: memory, the CD/DVD drive, the
/// hard disk and USB devices.
#[test]
fn settings_pages_running_tinted() {
    for (name, page) in [
        ("settings_memory_page_running", SettingsPage::Memory),
        ("settings_cd_page_running", SettingsPage::Disk(1)),
        ("settings_disk_page_running", SettingsPage::Disk(0)),
        ("settings_usb_page_running", SettingsPage::Usb),
        ("settings_display_page_running", SettingsPage::Display),
        (
            "settings_integration_page_running",
            SettingsPage::Integration,
        ),
        ("settings_boot_page_running", SettingsPage::Boot),
        ("settings_folders_page_running", SettingsPage::Folders),
        ("settings_serial_page_running", SettingsPage::Serial),
    ] {
        let mut s = snap();
        let image = s.render_view(size(px(1040.), px(760.)), move |_, cx| {
            vo_ui::init_components(cx);
            let mut d = SettingsDialog::new(vm_with_mac(), fixtures::modern_caps(), cx)
                .with_resources(fixtures::local_resources())
                .running(true)
                .tints(true);
            d.show(page, cx);
            d
        });
        assert_snapshot!(name, image);
    }
    // 3D on, so the render GPUs and SPICE OpenGL are drawn tinted.
    let mut s = snap();
    let image = s.render_view(size(px(1040.), px(900.)), |_, cx| {
        vo_ui::init_components(cx);
        let mut d = SettingsDialog::new(vm_with_mac(), fixtures::modern_caps(), cx)
            .with_resources(fixtures::local_resources())
            .running(true)
            .tints(true);
        d.show(SettingsPage::Display, cx);
        d.set_accel(vo_model::Accel::Virgl, cx);
        d
    });
    assert_snapshot!("settings_display_page_3d_running", image);
    {}
}
