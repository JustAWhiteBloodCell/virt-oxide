//! Detection against a real collection of installer discs (Will's: "opensuse
//! is picked up as mageia", XP as Windows 3.1, NT 4 as Server 2012), read
//! from the discs' own metadata, against a snapshot of the full osinfo-db.

mod common;

use std::path::PathBuf;

use common::iso_corpus::{DISCS, Disc};
use vo_core::osinfo::{IsoInfo, OsDb};

fn db() -> OsDb {
    OsDb::load_dir(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/osinfo-db"))
        .expect("osinfo-db snapshot loads")
}

/// The disc as `read_iso_info` gives it.
fn info(d: &Disc) -> IsoInfo {
    IsoInfo {
        volume_id: d
            .volume_id
            .trim_matches(|c: char| c == '\0' || c.is_whitespace())
            .to_owned(),
        system_id: d.system_id.trim_matches('\0').to_owned(),
        publisher: d.publisher.to_owned(),
        root: d
            .root
            .iter()
            .map(|r| r.trim_end_matches('/').to_ascii_uppercase())
            .collect(),
    }
}

/// What each disc is detected as. `None`: osinfo-db has nothing like it,
/// so the wizard asks.
const EXPECTED: &[(&str, Option<&str>)] = &[
    ("OI-hipster-gui-20261030.iso", Some("openindiana")), // by its volume name
    ("archlinux-2026.12.01-x86_64.iso", Some("archlinux")),
    ("bsd-dragonflybsd-6.4.0.amd64.iso", Some("dragonflybsd5.6")), // osinfo-db stops at 5.6
    ("bsd-freebsd-14.0-full.amd64.iso", Some("freebsd14.0")),
    ("bsd-ghostbsd-24.01.1.amd64.iso", Some("freebsd15.2")), // FreeBSD derivative: newest FreeBSD
    ("bsd-hello-0.8.1.amd64.iso", Some("freebsd15.2")),      // FreeBSD derivative: newest FreeBSD
    ("bsd-netbsd-10.0-rc1.amd64.iso", Some("netbsd10.0")),
    ("bsd-netbsd-10.0.amd64.iso", Some("netbsd10.0")),
    ("bsd-netbsd-9.3.amd64.iso", Some("netbsd9.3")),
    ("bsd-openbsd-install74.amd64.iso", Some("openbsd7.4")),
    ("bsd-openbsd-install75.amd64.iso", Some("openbsd7.5")),
    ("bsd-opnsense-24.1.amd64.iso", Some("freebsd15.2")), // FreeBSD derivative: newest FreeBSD
    ("bsd-pfsense-ce-2.7.1.amd64.iso", Some("freebsd15.2")), // FreeBSD derivative: newest FreeBSD
    ("bsd-truenas-13.0-u6.amd64.iso", Some("freebsd15.2")), // FreeBSD derivative: newest FreeBSD
    ("debian-13.8.0-amd64-netinst.iso", Some("debian13")),
    ("dos-freedos-1.3.i386.iso", Some("freedos1.3")),
    ("haiku-r1beta4.amd64.iso", Some("haikur1beta4")),
    ("haiku-r1beta6-x86_64-anyboot.iso", Some("haikur1beta4")), // osinfo-db stops at beta4
    ("helenos-0.14.1.amd64.iso", None),
    (
        "nix-alpine-3.18.4-extended.amd64.iso",
        Some("alpinelinux3.18"),
    ),
    ("nix-alpine-3.18.4.amd64.iso", Some("alpinelinux3.18")),
    ("nix-archlinux-2024.02.01.amd64.iso", Some("archlinux")),
    ("nix-archlinux-2024.05.01.amd64.iso", Some("archlinux")),
    ("nix-centos-stream-9.amd64.iso", Some("centos-stream9")),
    ("nix-clear-40550-live-desktop.amd64.iso", Some("clearlinux")),
    ("nix-clear-desktop-41760.amd64.iso", Some("clearlinux")),
    ("nix-coreos-2024-05-04.amd64.iso", Some("fedora40")), // was Endless OS ("eos" in "coreos")
    ("nix-darwinx86-801.iso", None), // was Windows Server 2025 ("win" in "darwinx86")
    ("nix-debian-12.2.0-full.mips64el.iso", Some("debian12")),
    ("nix-debian-12.2.0-netinst.mips64el.iso", Some("debian12")),
    ("nix-debian-12.2.0-netinstall.amd64.iso", Some("debian12")),
    ("nix-deepin-community-20.9.amd64.iso", Some("linux2024")),
    ("nix-fedora-silverblue-38.amd64.iso", Some("silverblue38")),
    ("nix-fedora-workstation-40.amd64.iso", Some("fedora40")),
    (
        "nix-gnome-os-nightly-47.0.amd64.iso",
        Some("gnome-continuous-3.14"),
    ),
    ("nix-kali-2023-3.amd64.iso", Some("linux2024")),
    ("nix-kinoite-40-1.14.amd64.iso", Some("fedora40")),
    ("nix-kubuntu-23.10-desktop.amd64.iso", Some("ubuntu23.10")), // Ubuntu flavour
    ("nix-kubuntu-7.04-desktop.i386.iso", Some("ubuntu7.04")),    // Ubuntu flavour
    ("nix-linuxmint-21.3-cinnamon.amd64.iso", Some("linux2024")),
    ("nix-neon-user-20240514-1438.amd64.iso", Some("debian13")), // built with Debian Live
    ("nix-omnios-r151048.amd64.iso", Some("omnios")),
    ("nix-openindiana-20231027.amd64.iso", Some("openindiana")),
    ("nix-plan9.iso", None),
    ("nix-pop-os-22.04.amd64.iso", Some("linux2024")),
    ("nix-proxmox-ve-8.0-2.amd64.iso", Some("linux2024")),
    ("nix-qubes-r4.0.amd64.iso", Some("linux2024")),
    ("nix-redox-demo-2022-11-23.amd64.iso", None),
    ("nix-rocky-9.3-full.amd64.iso", Some("rocky9")),
    ("nix-tails-5.21.amd64.iso", Some("linux2024")),
    ("nix-tails-6.0-rc1.amd64.iso", Some("linux2024")),
    ("nix-ubuntu-20.04-desktop.amd64.iso", Some("ubuntu20.04")),
    ("nix-ubuntu-22.04.3-desktop.amd64.iso", Some("ubuntu22.04")),
    ("nix-ubuntu-22.04.3-server.amd64.iso", Some("ubuntu22.04")),
    ("nix-ubuntu-22.04.3-server.arm64.iso", Some("ubuntu22.04")),
    ("nix-ubuntu-24.04-desktop.amd64.iso", Some("ubuntu24.04")),
    ("nix-ubuntu-4.10-desktop.i386.iso", Some("ubuntu4.10")),
    ("nix-ubuntu-7.04-desktop.i386.iso", Some("ubuntu7.04")),
    (
        "opensus-Leap-16.1-online-installer-x86_64.install.iso",
        Some("opensuse-unknown"),
    ), // newer than osinfo-db: its publisher says openSUSE
    ("retro-debian-hurd-2021.i386.iso", Some("debian13")), // osinfo-db has no Debian GNU/Hurd
    ("retro-minix-R3.0.0.i386.iso", None),
    ("retro-netware-4.01.i386.iso", Some("netware4")),
    ("retro-netware-4.11.i386.iso", Some("netware4")),
    ("retro-nexenta-3.0.1.amd64.iso", None),
    ("retro-qnx-neutrino-6.3.0-sp3.i386.iso", None),
    ("retro-templeos.i386.iso", None), // was Endless OS
    ("vmw-esxi-8.amd64.iso", None),
    ("win-10-22h2.amd64.iso", Some("win10")), // shares its volume ID with 11: the name decides
    ("win-11.23h2.amd64.iso", Some("win11")),
    ("win-7-home.amd64.iso", Some("win7")),
    ("win-7-ultimate-sp1.i386.iso", Some("win7")),
    ("win-nt-4-sp6.i386.iso", Some("winnt4.0")),
    ("win-nt-4.i386.iso", Some("winnt4.0")),
    ("win-reactos-0.4.14.iso", None), // not in osinfo-db; was Windows Server 2025
    ("win-virtio-drivers-0.1.100.i386.iso", None), // a driver disc, not an OS
    ("win-virtio-drivers-0.1.240.iso", None), // a driver disc, not an OS
    ("win.xp-sp3.i386.iso", Some("winxp")),
];

#[test]
fn detects_the_iso_collection() {
    let db = db();
    assert_eq!(DISCS.len(), EXPECTED.len());
    let mut wrong = Vec::new();
    for (d, (file, want)) in DISCS.iter().zip(EXPECTED) {
        assert_eq!(d.file, *file);
        let got = db
            .detect_disc(Some(&info(d)), d.file)
            .map(|o| o.short_id.as_str());
        if got != *want {
            wrong.push(format!("{file}: got {got:?}, want {want:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The ones Will reported, by name, so a failure says what broke.
#[test]
fn the_reported_discs_are_what_they_say() {
    let db = db();
    let detect = |file: &str| {
        let d = DISCS
            .iter()
            .find(|d| d.file == file)
            .expect("in the collection");
        db.detect_disc(Some(&info(d)), d.file)
            .map(|o| o.short_id.clone())
    };
    assert_eq!(detect("win.xp-sp3.i386.iso").as_deref(), Some("winxp"));
    assert_eq!(detect("win-nt-4.i386.iso").as_deref(), Some("winnt4.0"));
    assert_eq!(detect("win-nt-4-sp6.i386.iso").as_deref(), Some("winnt4.0"));
    let suse = detect("opensus-Leap-16.1-online-installer-x86_64.install.iso").unwrap();
    assert!(suse.starts_with("opensuse"), "{suse}");
}

/// Labels disc tools write when nobody names the disc (xorriso's
/// `ISOIMAGE`, mkisofs's `CDROM`…). They say nothing about the OS.
const NAMELESS: &[&str] = &[
    "ISOIMAGE",
    "CDROM",
    "CD_ROM",
    "CDROM_IMAGE",
    "DVD",
    "DVD_ROM",
    "NEW_VOLUME",
    "UNTITLED",
];

#[test]
fn a_disc_nobody_named_is_not_guessed() {
    // Will's MINIX fork, built with xorriso: "ALT 8.2", because one ALT
    // disc kept xorriso's default label.
    let db = db();
    for &label in NAMELESS {
        assert_eq!(
            db.detect(label).map(|o| o.short_id.as_str()),
            None,
            "the bare label {label}"
        );
        let disc = IsoInfo {
            volume_id: label.into(),
            system_id: "LINUX".into(),
            publisher: String::new(),
            root: ["BOOT", "BOOT.CFG", "MINIX", "USR", "ETC"]
                .map(String::from)
                .into(),
        };
        assert_eq!(
            db.detect_disc(Some(&disc), "minix-fork-build-20261220.iso")
                .map(|o| o.short_id.as_str()),
            None,
            "a MINIX build labelled {label}"
        );
    }
}

#[test]
fn a_named_disc_with_a_default_label_goes_by_its_name() {
    let db = db();
    let disc = IsoInfo {
        volume_id: "ISOIMAGE".into(),
        ..Default::default()
    };
    assert_eq!(
        db.detect_disc(Some(&disc), "debian-13.2.0-amd64-netinst.iso")
            .map(|o| o.short_id.as_str()),
        Some("debian13")
    );
}
