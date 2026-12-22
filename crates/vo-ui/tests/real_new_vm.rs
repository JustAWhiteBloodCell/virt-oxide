//! New VM, end to end on a real host: the main window with its host worker
//! on a real libvirtd, the wizard clicked through as a user would, the VM
//! powered on, its console showing the guest. Then what libvirt actually
//! made of it is checked against what was asked for: libvirt resolves
//! firmware and storage on its own, and that is where Will's VMs broke
//! (Ubuntu's AMD SEV firmware picked for plain UEFI, a ZFS volume attached
//! as a file).
//!
//! Runs when `VO_REAL_LIBVIRT` names a libvirt URI, for each storage pool
//! in `VO_REAL_POOLS` (comma-separated, default `default`). CI's real-host
//! jobs run it on Ubuntu 24.04 and 26.04 (AppArmor) and Fedora (SELinux),
//! with directory, ZFS and LVM pools. Without it, it passes without doing
//! anything. VMs are called `vo-ui-real-*` and removed afterwards.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use vo_core::library::{HostKind, HostNode, HostStatus};
use vo_core::osinfo::OsDb;
use vo_libvirt::{Hypervisor, LibvirtHypervisor};
use vo_model::PowerState;
use vo_ui::main_window::MainWindow;
use vo_ui::wizard::WizardStep;

/// Guests whose defaults differ in what libvirt has to resolve: UEFI with
/// Secure Boot and a TPM, UEFI without (where libvirt 12 picked the SEV
/// build), BIOS on an emulated i440fx PC with IDE, and "Other" (Will's MINIX VM).
const GUESTS: [Option<&str>; 5] = [
    Some("win11"),
    Some("fedora41"),
    Some("debian13"),
    Some("win98"),
    None,
];

fn uri() -> Option<String> {
    std::env::var("VO_REAL_LIBVIRT").ok()
}

fn pools() -> Vec<String> {
    std::env::var("VO_REAL_POOLS")
        .unwrap_or_else(|_| "default".into())
        .split(',')
        .map(|p| p.trim().to_owned())
        .filter(|p| !p.is_empty())
        .collect()
}

fn click(cx: &mut VisualTestContext, id: &str) {
    cx.run_until_parked();
    let b = cx
        .debug_bounds(Box::leak(id.to_owned().into_boxed_str()))
        .unwrap_or_else(|| panic!("{id} is drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

/// Waits for the real host, failing with the window's notice if it shows
/// one (that is how errors reach the user).
fn wait_until(
    view: &Entity<MainWindow>,
    cx: &mut VisualTestContext,
    what: &str,
    secs: u64,
    f: impl Fn(&MainWindow, &gpui::App) -> bool,
) {
    let start = Instant::now();
    loop {
        cx.run_until_parked();
        if view.read_with(cx, |w, cx| f(w, cx)) {
            return;
        }
        if let Some(n) = view.read_with(cx, |w, _| w.notice().map(str::to_owned)) {
            panic!("waiting for {what}, the window said: {n}");
        }
        assert!(
            start.elapsed() < Duration::from_secs(secs),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Removes a VM and its disk however the test ends.
struct Cleanup {
    hv: LibvirtHypervisor,
    vms: Vec<String>,
    volumes: Vec<(String, String)>,
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        for name in &self.vms {
            let _ = self.hv.destroy(name);
            let _ = self.hv.undefine(name);
        }
        for (pool, vol) in &self.volumes {
            let _ = self.hv.delete_volume(pool, vol);
        }
    }
}

#[gpui::test]
fn new_vms_made_in_the_wizard_boot_on_this_hosts_firmware_and_storage(cx: &mut TestAppContext) {
    let Some(uri) = uri() else {
        eprintln!("VO_REAL_LIBVIRT unset: skipped");
        return;
    };
    cx.executor().allow_parking();
    cx.update(vo_ui::init_components);
    cx.update(vo_ui::bind_keys);
    let connect = uri.clone();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut w = MainWindow::new(
            vec![HostNode::connecting("This computer", HostKind::System)],
            cx,
        );
        w.set_os_db(Arc::new(OsDb::builtin()));
        w.attach_worker(
            0,
            move || LibvirtHypervisor::open(&connect).map(|h| Box::new(h) as Box<dyn Hypervisor>),
            Some(Duration::from_secs(1)),
            cx,
        );
        w
    });
    wait_until(&view, cx, "the host to connect", 30, |w, _| {
        w.hosts()[0].status == HostStatus::Connected
    });
    let pool_kinds: Vec<(String, String)> = LibvirtHypervisor::open(&uri)
        .unwrap()
        .storage_pools()
        .unwrap()
        .into_iter()
        .map(|p| (p.name, p.kind))
        .collect();

    let mut failures = Vec::new();
    for pool in pools() {
        let kind = pool_kinds
            .iter()
            .find(|(n, _)| *n == pool)
            .map(|(_, k)| k.clone())
            .unwrap_or_else(|| panic!("VO_REAL_POOLS names {pool}, which the host lacks"));
        for (i, os) in GUESTS.iter().enumerate() {
            let name = format!("vo-ui-real-{pool}-{i}");
            let mut c = Cleanup {
                hv: LibvirtHypervisor::open(&uri).unwrap(),
                vms: vec![name.clone()],
                volumes: Vec::new(),
            };
            if let Err(e) = make_and_boot(&view, cx, &mut c, &pool, *os, &name)
                .and_then(|()| check_what_libvirt_made(&c.hv, &name, &pool, &kind, *os))
            {
                failures.push(format!(
                    "{} in pool {pool} ({kind}): {e}",
                    os.unwrap_or("Other")
                ));
            }
            // Close the VM's tab, so the next one opens on its own.
            view.update(cx, |w, cx| w.close_all_tabs(cx));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// Clicks through New VM (no installer: the firmware's own screen is
/// enough of a guest), lets it power on, and waits for the console.
fn make_and_boot(
    view: &Entity<MainWindow>,
    cx: &mut VisualTestContext,
    c: &mut Cleanup,
    pool: &str,
    os: Option<&str>,
    name: &str,
) -> Result<(), String> {
    cx.update(|window, cx| {
        let focus = view.read(cx).focus_handle();
        window.focus(&focus, cx);
    });
    cx.simulate_keystrokes("ctrl-n");
    cx.run_until_parked();
    let wizard = view
        .read_with(cx, |w, _| w.new_vm_wizard())
        .ok_or("Ctrl+N opened no wizard")?;
    click(cx, "install-later");
    wizard.update(cx, |w, cx| w.pick_os(os.map(str::to_owned), cx));
    click(cx, "wizard-next");
    wizard.update(cx, |w, cx| w.set_name(name.to_owned(), cx));
    let chip = format!("pool-{pool}");
    let start = Instant::now();
    while cx
        .debug_bounds(Box::leak(chip.clone().into_boxed_str()))
        .is_none()
    {
        if start.elapsed() > Duration::from_secs(20) {
            return Err(format!("the wizard never offered pool {pool}"));
        }
        std::thread::sleep(Duration::from_millis(50));
        cx.run_until_parked();
    }
    click(cx, &chip);
    click(cx, "wizard-next");
    if wizard.read_with(cx, |w, _| w.step()) != WizardStep::Disk {
        return Err(format!(
            "stuck before the disk step: {:?}",
            wizard.read_with(cx, |w, _| w.error().map(str::to_owned))
        ));
    }
    // The smallest size: ZFS and LVM reserve all of it up front.
    click(cx, "disk-preset-20");
    let vm = wizard.read_with(cx, |w, _| w.vm().clone());
    for v in vm.volumes() {
        c.volumes.push((v.pool, v.name));
    }
    click(cx, "wizard-next");
    click(cx, "wizard-next");
    if wizard.read_with(cx, |w, _| w.step()) != WizardStep::Ready {
        return Err("didn't reach the Ready step".into());
    }
    click(cx, "wizard-finish");
    let n = name.to_owned();
    let start = Instant::now();
    loop {
        cx.run_until_parked();
        if let Some(note) = view.read_with(cx, |w, _| w.notice().map(str::to_owned)) {
            view.update(cx, |w, cx| w.dismiss_notice(cx));
            return Err(format!("the window said: {note}"));
        }
        let state = view.read_with(cx, |w, _| {
            w.hosts()[0]
                .vms
                .iter()
                .find(|v| v.name == n)
                .map(|v| v.state)
        });
        if state == Some(PowerState::Running)
            && view.read_with(cx, |w, cx| {
                w.active_console().is_some_and(|c| c.read(cx).has_picture())
            })
        {
            return Ok(());
        }
        if start.elapsed() > Duration::from_secs(120) {
            return Err(format!("no picture on the console; the VM is {state:?}"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// What libvirt resolved, against what the wizard asked for.
fn check_what_libvirt_made(
    hv: &LibvirtHypervisor,
    name: &str,
    pool: &str,
    kind: &str,
    os: Option<&str>,
) -> Result<(), String> {
    let xml = hv.domain_xml(name).map_err(|e| e.to_string())?;
    let root = xmltree::Element::parse(xml.as_bytes()).map_err(|e| e.to_string())?;
    let os_el = root.get_child("os").ok_or("no <os>")?;
    let mut problems = Vec::new();
    let profile = os
        .and_then(|id| OsDb::builtin().profile(id))
        .unwrap_or_else(OsDb::generic);
    if let vo_model::Firmware::Uefi { secure_boot } = profile.firmware {
        let loader = os_el.get_child("loader");
        let path = loader
            .and_then(|l| l.get_text())
            .map(|t| t.trim().to_owned())
            .unwrap_or_default();
        let attr = |k: &str| loader.and_then(|l| l.attributes.get(k)).map(String::as_str);
        let lower = path.to_ascii_lowercase();
        if lower.contains("sev") || lower.contains("tdx") {
            problems.push(format!(
                "firmware {path} is for confidential VMs (SEV/TDX), not ordinary UEFI"
            ));
        }
        if attr("stateless") == Some("yes") || os_el.get_child("nvram").is_none() {
            problems.push(format!(
                "firmware {path} is stateless: the guest's boot entries would be lost"
            ));
        }
        if attr("type") != Some("pflash") {
            problems.push(format!("firmware {path} is not flash ({:?})", attr("type")));
        }
        if (attr("secure") == Some("yes")) != secure_boot {
            problems.push(format!(
                "Secure Boot {} but {path} is {:?}",
                if secure_boot {
                    "asked for"
                } else {
                    "not asked for"
                },
                attr("secure")
            ));
        }
    } else if os_el.get_child("loader").is_some() {
        problems.push("a BIOS guest got a UEFI loader".into());
    }
    // Pools whose volumes are block devices: ZFS zvols, LVM volumes.
    let block = matches!(kind, "zfs" | "logical" | "disk" | "iscsi");
    let volumes = hv.volumes(pool).map_err(|e| e.to_string())?;
    let devices = root.get_child("devices").ok_or("no <devices>")?;
    for disk in devices
        .children
        .iter()
        .filter_map(|n| n.as_element())
        .filter(|e| e.name == "disk" && e.attributes.get("device").is_some_and(|d| d == "disk"))
    {
        let ty = disk.attributes.get("type").map(String::as_str);
        let source = disk.get_child("source");
        let path = source
            .and_then(|s| s.attributes.get(if block { "dev" } else { "file" }))
            .cloned()
            .unwrap_or_default();
        let driver = disk
            .get_child("driver")
            .and_then(|d| d.attributes.get("type"))
            .map(String::as_str);
        let want = if block { "block" } else { "file" };
        if ty != Some(want) {
            problems.push(format!(
                "disk {path:?} in a {kind} pool is type {ty:?}, not {want}"
            ));
        }
        match volumes.iter().find(|v| v.path == path) {
            None => problems.push(format!("disk {path:?} isn't a volume of {pool}")),
            Some(v) => {
                // libvirt reports block volumes as raw (or not at all).
                let format = if block || v.format.is_empty() {
                    "raw"
                } else {
                    v.format.as_str()
                };
                if driver != Some(format) {
                    problems.push(format!(
                        "disk {} holds {format} but is read as {driver:?}",
                        v.name
                    ));
                }
                if block && v.name.contains('.') {
                    problems.push(format!("block volume named like a file: {}", v.name));
                }
            }
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!("{}\n{xml}", problems.join("\n")))
    }
}
