//! Connect to Host: the form builds the libvirt URI, and saved hosts live in
//! a plain file, one URI per line.

use vo_core::connection::{FormError, HostForm, HostsFile, Transport};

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
