//! The app's launcher entry and icon for a copy run outside a package
//! (cargo run, a downloaded binary): without them the desktop shows a
//! generic icon, since it finds the icon through the desktop file named
//! by the window's app id. Packages ship both themselves.

use std::path::{Path, PathBuf};

use crate::{APP_ID, TRAY_ICON};

const DESKTOP: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../packaging/io.github.justawhitebloodcell.VirtOxide.desktop"
));
const ICON: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../packaging/io.github.justawhitebloodcell.VirtOxide.svg"
));
/// The tray's one-colour glyph, installed as [`TRAY_ICON`].
pub const TRAY_GLYPH: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../packaging/io.github.justawhitebloodcell.VirtOxide-symbolic.svg"
));

/// Writes the launcher entry (running `exe`), icon and tray glyph under `data_home`
/// (`~/.local/share`), unless a package installed them in one of
/// `system_dirs`. Files already up to date are left alone. Whether
/// anything was written.
pub fn install_for_user(
    data_home: &Path,
    exe: &Path,
    system_dirs: &[PathBuf],
) -> std::io::Result<bool> {
    let name = format!("{APP_ID}.desktop");
    if system_dirs
        .iter()
        .any(|d| d.join("applications").join(&name).exists())
    {
        return Ok(false);
    }
    let exec = exe.to_string_lossy();
    let exec = if exec.contains([' ', '"', '\\']) {
        format!("\"{}\"", exec.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        exec.into_owned()
    };
    let desktop = DESKTOP.replace("\nExec=virt-oxide\n", &format!("\nExec={exec}\n"));
    let mut wrote = false;
    for (path, content) in [
        (data_home.join("applications").join(&name), desktop.as_str()),
        (
            data_home
                .join("icons/hicolor/scalable/apps")
                .join(format!("{APP_ID}.svg")),
            ICON,
        ),
        (
            data_home
                .join("icons/hicolor/symbolic/apps")
                .join(format!("{TRAY_ICON}.svg")),
            TRAY_GLYPH,
        ),
    ] {
        if std::fs::read_to_string(&path).ok().as_deref() == Some(content) {
            continue;
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&path, content)?;
        wrote = true;
    }
    Ok(wrote)
}

/// [`install_for_user`] with the XDG base directories.
pub fn install_for_user_here() -> std::io::Result<bool> {
    let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty());
    let data_home = env("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| env("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .ok_or_else(|| std::io::Error::other("no home folder"))?;
    let appimage = env("APPIMAGE").map(PathBuf::from);
    // An AppImage's own share folder is on XDG_DATA_DIRS, but it isn't
    // installed anywhere: the entry is ours to write.
    let system: Vec<PathBuf> = match &appimage {
        Some(_) => Vec::new(),
        None => env("XDG_DATA_DIRS")
            .map(|v| std::env::split_paths(&v).collect())
            .unwrap_or_else(|| vec!["/usr/local/share".into(), "/usr/share".into()]),
    };
    let exe = launcher(std::env::current_exe()?, appimage);
    install_for_user(&data_home, &exe, &system)
}

/// What the launcher should run: the AppImage file itself when running
/// from one (the binary inside lives in a mount that goes away), else
/// this binary.
pub fn launcher(exe: PathBuf, appimage: Option<PathBuf>) -> PathBuf {
    appimage.unwrap_or(exe)
}
