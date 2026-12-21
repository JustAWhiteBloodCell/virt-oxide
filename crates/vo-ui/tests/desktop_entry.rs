//! A copy run outside a package installs its own launcher entry and icon,
//! so the desktop shows virt-oxide's icon for its windows.

use std::path::{Path, PathBuf};

use vo_ui::APP_ID;
use vo_ui::desktop_entry::install_for_user;

fn temp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("vo-desktop-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn a_build_outside_a_package_gets_an_entry_and_icon() {
    let root = temp("user");
    let home = root.join("share");
    let exe = Path::new("/home/will/src/virt-oxide/target/release/virt-oxide");
    assert!(install_for_user(&home, exe, &[root.join("usr")]).unwrap());
    let desktop =
        std::fs::read_to_string(home.join(format!("applications/{APP_ID}.desktop"))).unwrap();
    assert!(
        desktop.contains(&format!("\nExec={}\n", exe.display())),
        "{desktop}"
    );
    assert!(desktop.contains(&format!("\nIcon={APP_ID}\n")));
    let icon = home.join(format!("icons/hicolor/scalable/apps/{APP_ID}.svg"));
    assert!(std::fs::read_to_string(icon).unwrap().starts_with("<svg"));
    // The tray's glyph goes where panels look up symbolic icons.
    let glyph = home.join(format!(
        "icons/hicolor/symbolic/apps/{}.svg",
        vo_ui::TRAY_ICON
    ));
    assert_eq!(
        std::fs::read_to_string(glyph).unwrap(),
        vo_ui::desktop_entry::TRAY_GLYPH
    );
    // Up to date: nothing to write next time.
    assert!(!install_for_user(&home, exe, &[]).unwrap());
    // A path with a space is quoted.
    assert!(install_for_user(&home, Path::new("/opt/my vms/virt-oxide"), &[]).unwrap());
    let desktop =
        std::fs::read_to_string(home.join(format!("applications/{APP_ID}.desktop"))).unwrap();
    assert!(
        desktop.contains("\nExec=\"/opt/my vms/virt-oxide\"\n"),
        "{desktop}"
    );
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_packaged_install_is_left_to_the_package() {
    let root = temp("pkg");
    let usr = root.join("usr/share");
    std::fs::create_dir_all(usr.join("applications")).unwrap();
    std::fs::write(usr.join(format!("applications/{APP_ID}.desktop")), "").unwrap();
    let home = root.join("home");
    assert!(!install_for_user(&home, Path::new("/usr/bin/virt-oxide"), &[usr]).unwrap());
    assert!(!home.exists());
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn an_appimage_launches_the_appimage_not_its_mount() {
    use vo_ui::desktop_entry::launcher;
    assert_eq!(
        launcher(
            PathBuf::from("/tmp/.mount_virt-oxAbc/usr/bin/virt-oxide"),
            Some(PathBuf::from(
                "/home/will/Apps/virt-oxide-0.1.0-x86_64.AppImage"
            ))
        ),
        PathBuf::from("/home/will/Apps/virt-oxide-0.1.0-x86_64.AppImage")
    );
    assert_eq!(
        launcher(
            PathBuf::from("/home/will/src/target/release/virt-oxide"),
            None
        ),
        PathBuf::from("/home/will/src/target/release/virt-oxide")
    );
}
