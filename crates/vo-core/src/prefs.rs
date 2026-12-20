//! virt-oxide's settings file: `key = value` lines in
//! `$XDG_CONFIG_HOME/virt-oxide/settings` (else `~/.config/...`). Unknown
//! keys and comments are kept when a value is written.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prefs {
    path: PathBuf,
}

impl Prefs {
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn default_location() -> Option<Self> {
        Self::default_path_from(
            std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from),
            std::env::var_os("HOME").map(PathBuf::from),
        )
        .map(Self::at)
    }

    pub fn default_path_from(xdg: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
        let base = xdg
            .filter(|p| p.is_absolute())
            .or_else(|| home.map(|h| h.join(".config")))?;
        Some(base.join("virt-oxide").join("settings"))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The value of `key`, if the file has it.
    pub fn get(&self, key: &str) -> Option<String> {
        let text = std::fs::read_to_string(&self.path).ok()?;
        text.lines().find_map(|l| {
            let (k, v) = l.split_once('=')?;
            (k.trim() == key).then(|| v.trim().to_owned())
        })
    }

    /// Sets `key`, keeping the rest of the file. Failing to write a
    /// preference is not worth an error: the choice holds until quit.
    pub fn set(&self, key: &str, value: &str) {
        let text = std::fs::read_to_string(&self.path).unwrap_or_default();
        let mut found = false;
        let mut out: String = text
            .lines()
            .map(|l| match l.split_once('=') {
                Some((k, _)) if k.trim() == key => {
                    found = true;
                    format!("{key} = {value}\n")
                }
                _ => format!("{l}\n"),
            })
            .collect();
        if !found {
            out.push_str(&format!("{key} = {value}\n"));
        }
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&self.path, out);
    }
}
