//! The command palette (Ctrl+K): every VM on every host and every command,
//! found by typing a few letters of it.

use vo_core::library::{HostKind, HostNode, HostStatus, VmNode};
use vo_core::palette::{Command, PaletteAction, items, search};
use vo_model::PowerState;

fn vm(name: &str, state: PowerState) -> VmNode {
    VmNode {
        name: name.into(),
        state,
        gpu: false,
        autostart: false,
    }
}

fn hosts() -> Vec<HostNode> {
    vec![
        HostNode {
            label: "This computer".into(),
            kind: HostKind::System,
            status: HostStatus::Connected,
            vms: vec![
                vm("arch-gpu", PowerState::ShutOff),
                vm("win11-dev", PowerState::Running),
            ],
        },
        HostNode {
            label: "homelab".into(),
            kind: HostKind::Ssh,
            status: HostStatus::Connected,
            vms: vec![vm("k3s-node-1", PowerState::Running)],
        },
        HostNode {
            label: "nas-box".into(),
            kind: HostKind::Ssh,
            status: HostStatus::Offline,
            vms: vec![],
        },
    ]
}

fn labels(q: &str, active: Option<(usize, &str)>) -> Vec<String> {
    let all = items(&hosts(), active);
    search(&all, q)
        .into_iter()
        .map(|i| all[i].label.clone())
        .collect()
}

#[test]
fn every_vm_is_listed_with_its_host() {
    let all = items(&hosts(), None);
    let k3s = all.iter().find(|i| i.label == "k3s-node-1").unwrap();
    assert_eq!(k3s.detail, "homelab · running");
    assert_eq!(
        k3s.action,
        PaletteAction::OpenVm {
            host: 1,
            name: "k3s-node-1".into()
        }
    );
}

#[test]
fn global_commands_are_always_there() {
    let all = items(&hosts(), None);
    for c in [
        Command::NewVm,
        Command::OpenVm,
        Command::ConnectHost,
        Command::ConnectionManager,
        Command::NetworkEditor,
        Command::StorageManager,
    ] {
        assert!(
            all.iter().any(|i| i.action == PaletteAction::Run(c)),
            "{c:?}"
        );
    }
    assert!(
        !all.iter()
            .any(|i| i.action == PaletteAction::Run(Command::PowerOn)),
        "no VM, no power commands"
    );
}

#[test]
fn the_open_vm_gets_the_commands_its_state_allows() {
    let off = labels("", Some((0, "arch-gpu")));
    assert!(off.contains(&"Power on arch-gpu".to_owned()), "{off:?}");
    assert!(!off.iter().any(|l| l.starts_with("Shut down")), "{off:?}");
    assert!(off.contains(&"Settings of arch-gpu".to_owned()));
    assert!(off.contains(&"Configuration history of arch-gpu".to_owned()));

    let on = labels("", Some((0, "win11-dev")));
    assert!(on.contains(&"Shut down win11-dev".to_owned()), "{on:?}");
    assert!(
        on.contains(&"Open console of win11-dev".to_owned()),
        "{on:?}"
    );
    assert!(!on.iter().any(|l| l.starts_with("Power on")), "{on:?}");
    // VM commands come first when nothing is typed.
    assert!(on[0].ends_with("win11-dev"), "{on:?}");
}

#[test]
fn letters_in_order_match_and_better_matches_come_first() {
    assert_eq!(labels("k3s", None), vec!["k3s-node-1"]);
    // Word starts beat letters scattered inside words.
    let r = labels("nvm", None);
    assert_eq!(r.first().map(String::as_str), Some("New virtual machine…"));
    // Case doesn't matter; the host in the detail matches too.
    assert_eq!(labels("HOMELAB", None), vec!["k3s-node-1"]);
    assert!(labels("zzz", None).is_empty());
}

#[test]
fn a_name_prefix_beats_a_match_elsewhere() {
    let r = labels("win", None);
    assert_eq!(r[0], "win11-dev");
}

#[test]
fn the_theme_can_be_switched_from_the_palette() {
    assert_eq!(
        labels("light", None),
        vec!["Switch between light and dark theme"]
    );
}
