//! Connect to Host: the form builds the libvirt URI, and saved hosts live in
//! a plain file, one URI per line.

use vo_core::connection::{Driver, FormError, HostForm, HostsFile, SavedHost, Transport};

fn ssh(user: &str, host: &str) -> HostForm {
    HostForm {
        transport: Transport::Ssh,
        user: user.into(),
        host: host.into(),
        ..HostForm::default()
    }
}

#[test]
fn local_hosts() {
    let mut f = HostForm::default();
    assert_eq!(f.transport, Transport::LocalSystem);
    assert_eq!(f.uri().unwrap(), "qemu:///system");
    f.transport = Transport::LocalSession;
    assert_eq!(f.uri().unwrap(), "qemu:///session");
}

#[test]
fn ssh_uri_from_fields() {
    assert_eq!(
        ssh("will", "homelab.lan").uri().unwrap(),
        "qemu+ssh://will@homelab.lan/system"
    );
    // No user: ssh uses ~/.ssh/config or the local user, like `ssh host`.
    assert_eq!(
        ssh("", "nas-box").uri().unwrap(),
        "qemu+ssh://nas-box/system"
    );
    let mut f = ssh("root", "10.0.0.5");
    f.port = Some(2222);
    f.keyfile = Some("/home/will/.ssh/id_ed25519".into());
    f.session = true;
    assert_eq!(
        f.uri().unwrap(),
        "qemu+ssh://root@10.0.0.5:2222/session?keyfile=/home/will/.ssh/id_ed25519"
    );
}

#[test]
fn ipv6_hosts_are_bracketed() {
    assert_eq!(
        ssh("", "fd00::5").uri().unwrap(),
        "qemu+ssh://[fd00::5]/system"
    );
}

#[test]
fn bad_input_is_explained() {
    assert_eq!(ssh("will", "").uri(), Err(FormError::NoHost));
    assert_eq!(ssh("will", " home lab").uri(), Err(FormError::BadHost));
    assert_eq!(ssh("wi ll", "homelab").uri(), Err(FormError::BadUser));
    let mut f = ssh("", "homelab");
    f.port = Some(0);
    assert_eq!(f.uri(), Err(FormError::BadPort));
    assert!(!FormError::NoHost.to_string().is_empty());
}

#[test]
fn round_trips_from_uri() {
    for uri in [
        "qemu:///system",
        "qemu:///session",
        "qemu+ssh://will@homelab.lan/system",
        "qemu+ssh://root@10.0.0.5:2222/session?keyfile=/k/id",
        "qemu+ssh://[fd00::5]/system",
    ] {
        let f = HostForm::from_uri(uri).unwrap_or_else(|| panic!("{uri} parses"));
        assert_eq!(f.uri().unwrap(), uri);
    }
    assert_eq!(HostForm::from_uri("test:///default"), None);
}

#[test]
fn hosts_file_adds_removes_and_keeps_comments_out() {
    let dir = std::env::temp_dir().join(format!("vo-hosts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let file = HostsFile::at(dir.join("virt-oxide/hosts"));
    assert_eq!(
        file.load().unwrap(),
        Vec::<String>::new(),
        "missing file is empty"
    );
    file.add("qemu:///system").unwrap();
    file.add("qemu+ssh://will@homelab.lan/system").unwrap();
    file.add("qemu:///system").unwrap();
    assert_eq!(
        file.load().unwrap(),
        ["qemu:///system", "qemu+ssh://will@homelab.lan/system"]
    );
    std::fs::write(
        dir.join("virt-oxide/hosts"),
        "# my hosts\nqemu:///system\n\n  qemu+ssh://nas/system  \n",
    )
    .unwrap();
    assert_eq!(
        file.load().unwrap(),
        ["qemu:///system", "qemu+ssh://nas/system"]
    );
    file.remove("qemu:///system").unwrap();
    assert_eq!(file.load().unwrap(), ["qemu+ssh://nas/system"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn remote_hosts_wait_to_be_connected_unless_told_otherwise() {
    assert!(SavedHost::new("qemu:///system").autoconnect);
    assert!(SavedHost::new("qemu:///session").autoconnect);
    assert!(SavedHost::new("bhyve:///system").autoconnect);
    assert!(!SavedHost::new("qemu+ssh://will@nas/system").autoconnect);
    assert!(!SavedHost::new("qemu+tcp://nas/system").autoconnect);
    let dir = std::env::temp_dir().join(format!("vo-hosts-auto-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("hosts");
    std::fs::create_dir_all(&dir).unwrap();
    // A file from before autoconnect: plain URIs.
    std::fs::write(&path, "qemu:///system\nqemu+ssh://nas/system\n").unwrap();
    let file = HostsFile::at(&path);
    assert_eq!(
        file.entries().unwrap(),
        [
            SavedHost::new("qemu:///system"),
            SavedHost::new("qemu+ssh://nas/system"),
        ]
    );
    let mut nas = SavedHost::new("qemu+ssh://nas/system");
    nas.autoconnect = true;
    let mut local = SavedHost::new("qemu:///system");
    local.autoconnect = false;
    file.set_entries(&[local.clone(), nas.clone()]).unwrap();
    assert_eq!(file.entries().unwrap(), [local, nas.clone()]);
    assert_eq!(
        file.load().unwrap(),
        ["qemu:///system", "qemu+ssh://nas/system"],
        "the URIs read as before"
    );
    // Reordering by URI keeps each host's choice.
    file.set(&["qemu+ssh://nas/system".into(), "qemu:///system".into()])
        .unwrap();
    assert_eq!(file.entries().unwrap()[0], nas);
    assert!(!file.entries().unwrap()[1].autoconnect);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn default_location_follows_xdg() {
    let p = HostsFile::default_path_from(Some("/x/config".into()), Some("/home/will".into()));
    assert_eq!(
        p.unwrap(),
        std::path::PathBuf::from("/x/config/virt-oxide/hosts")
    );
    let p = HostsFile::default_path_from(None, Some("/home/will".into()));
    assert_eq!(
        p.unwrap(),
        std::path::PathBuf::from("/home/will/.config/virt-oxide/hosts")
    );
    assert_eq!(HostsFile::default_path_from(None, None), None);
}

#[test]
fn bhyve_hosts() {
    let mut f = HostForm {
        driver: Driver::Bhyve,
        ..HostForm::default()
    };
    assert_eq!(f.uri().unwrap(), "bhyve:///system");
    // bhyve has no per-user daemon.
    f.transport = Transport::LocalSession;
    assert_eq!(f.uri(), Err(FormError::NoBhyveSession));
    let mut f = ssh("will", "freebsd.lan");
    f.driver = Driver::Bhyve;
    assert_eq!(f.uri().unwrap(), "bhyve+ssh://will@freebsd.lan/system");
    f.session = true;
    assert_eq!(f.uri(), Err(FormError::NoBhyveSession));
    for uri in [
        "bhyve:///system",
        "bhyve+ssh://will@freebsd.lan/system",
        "bhyve+ssh://root@10.2.0.108:2222/system?keyfile=/k/id",
    ] {
        let f = HostForm::from_uri(uri).unwrap_or_else(|| panic!("{uri} parses"));
        assert_eq!(f.driver, Driver::Bhyve);
        assert_eq!(f.uri().unwrap(), uri);
    }
    assert_eq!(HostForm::from_uri("bhyve:///session"), None);
    assert_eq!(
        HostForm::from_uri("qemu:///system").unwrap().driver,
        Driver::Qemu
    );
}

#[test]
fn driver_from_uri() {
    assert_eq!(Driver::from_uri("qemu:///system"), Some(Driver::Qemu));
    assert_eq!(Driver::from_uri("qemu+ssh://h/system"), Some(Driver::Qemu));
    assert_eq!(Driver::from_uri("bhyve:///system"), Some(Driver::Bhyve));
    assert_eq!(
        Driver::from_uri("bhyve+ssh://h/system"),
        Some(Driver::Bhyve)
    );
    assert_eq!(Driver::from_uri("test:///default"), None);
    assert_eq!(Driver::Bhyve.label(), "bhyve");
    assert_eq!(Driver::Qemu.label(), "QEMU/KVM");
    assert!(Driver::Qemu.can_pause() && Driver::Qemu.has_snapshots());
    assert!(!Driver::Bhyve.can_pause() && !Driver::Bhyve.has_snapshots());
}

/// FreeBSD has no macvtap, and bhyve emulates only virtio-net and e1000;
/// its bridges are `bridgeN`, not Linux's `br0`.
#[test]
fn what_each_driver_can_network() {
    assert!(Driver::Qemu.has_macvtap());
    assert!(!Driver::Bhyve.has_macvtap());
    let models = |d: Driver| d.nic_models().iter().map(|(m, _)| *m).collect::<Vec<_>>();
    assert_eq!(models(Driver::Qemu), ["virtio", "e1000e", "rtl8139"]);
    assert_eq!(models(Driver::Bhyve), ["virtio", "e1000"]);
    assert_eq!(Driver::Qemu.example_bridge(), "br0");
    assert_eq!(Driver::Bhyve.example_bridge(), "bridge0");
}
