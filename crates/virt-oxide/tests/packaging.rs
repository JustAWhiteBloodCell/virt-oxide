//! The files in `packaging/` agree with each other and with the app.

use std::fs;
use std::path::PathBuf;

const ID: &str = "io.github.justawhitebloodcell.VirtOxide";

fn packaging(file: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../packaging")
        .join(file);
    fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

#[test]
fn the_window_desktop_file_icon_and_metainfo_share_one_id() {
    let main = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/main.rs")).unwrap();
    assert!(main.contains(&format!("const APP_ID: &str = \"{ID}\";")));
    let desktop = packaging(&format!("{ID}.desktop"));
    assert!(desktop.contains(&format!("\nIcon={ID}\n")));
    assert!(desktop.contains(&format!("\nStartupWMClass={ID}\n")));
    assert!(desktop.contains("\nExec=virt-oxide\n"));
    let meta = packaging(&format!("{ID}.metainfo.xml"));
    assert!(meta.contains(&format!("<id>{ID}</id>")));
    assert!(meta.contains(&format!(
        "<launchable type=\"desktop-id\">{ID}.desktop</launchable>"
    )));
    assert!(packaging(&format!("{ID}.svg")).starts_with("<svg"));
}

#[test]
fn the_rpm_is_the_crate_version_and_ships_every_file() {
    let spec = packaging("rpm/virt-oxide.spec");
    let version = spec
        .lines()
        .find_map(|l| l.strip_prefix("Version:"))
        .expect("a Version line")
        .trim();
    assert_eq!(version, env!("CARGO_PKG_VERSION"));
    let meta = packaging(&format!("{ID}.metainfo.xml"));
    assert!(
        meta.contains(&format!("<release version=\"{version}\"")),
        "metainfo lists this release"
    );
    assert!(spec.contains(&format!("%global app_id {ID}\n")));
    for f in ["desktop", "metainfo.xml", "svg"] {
        let installed = format!("packaging/%{{app_id}}.{f}");
        assert!(spec.contains(&installed), "spec installs {installed}");
    }
}

#[test]
fn version_prints_without_opening_a_window() {
    // The RPM's %check runs this on a build machine with no display.
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_virt-oxide"))
        .arg("--version")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DISPLAY")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        format!("virt-oxide {}\n", env!("CARGO_PKG_VERSION"))
    );
}
