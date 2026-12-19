//! A history of each VM's definition, kept on this machine.
//!
//! Before and after every definition virt-oxide saves, the host's copy is
//! written to `$XDG_DATA_HOME/virt-oxide/xml-history/<host>/<vm uuid>/`, one
//! file per version, so a bad edit can be undone by defining an earlier one
//! again. Identical definitions are kept once; past [`DEFAULT_LIMIT`]
//! versions the oldest go. It is on unless switched off, and the choice is
//! remembered in `$XDG_CONFIG_HOME/virt-oxide/settings` as
//! `xml-history = off`.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Versions kept per VM.
pub const DEFAULT_LIMIT: usize = 100;

const PREF_KEY: &str = "xml-history";

/// The store, shared by every host. Cloning shares the on/off switch.
#[derive(Debug, Clone)]
pub struct XmlHistory {
    root: PathBuf,
    limit: usize,
    enabled: Arc<AtomicBool>,
    prefs: Option<PathBuf>,
}

/// One host's part of the store.
#[derive(Debug, Clone)]
pub struct HostXmlHistory {
    dir: PathBuf,
    limit: usize,
    enabled: Arc<AtomicBool>,
}

/// A saved definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlVersion {
    /// Stable within the VM's history; pass back to [`HostXmlHistory::get`].
    pub id: String,
    /// When it was saved, in milliseconds since the Unix epoch.
    pub saved_ms: u64,
    /// Why it was saved ("Settings saved", "Original"…).
    pub reason: String,
    pub xml: String,
}

impl XmlHistory {
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            limit: DEFAULT_LIMIT,
            enabled: Arc::new(AtomicBool::new(true)),
            prefs: None,
        }
    }

    /// `$XDG_DATA_HOME/virt-oxide/xml-history`, else
    /// `~/.local/share/virt-oxide/xml-history`, with the on/off choice in
    /// the config folder's `settings` file.
    pub fn default_location() -> Option<Self> {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let root = Self::default_path_from(
            std::env::var_os("XDG_DATA_HOME").map(PathBuf::from),
            home.clone(),
        )?;
        let history = Self::at(root);
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| home.map(|h| h.join(".config")));
        Some(match config {
            Some(c) => history.remember_choice_in(c.join("virt-oxide").join("settings")),
            None => history,
        })
    }

    pub fn default_path_from(xdg_data: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
        let base = xdg_data
            .filter(|p| p.is_absolute())
            .or_else(|| home.map(|h| h.join(".local").join("share")))?;
        Some(base.join("virt-oxide").join("xml-history"))
    }

    pub fn with_limit(mut self, limit: usize) -> Self {
        self.limit = limit.max(1);
        self
    }

    /// Reads the on/off choice from `settings` and writes it back there
    /// when it changes.
    pub fn remember_choice_in(mut self, settings: impl Into<PathBuf>) -> Self {
        let settings = settings.into();
        let off = std::fs::read_to_string(&settings)
            .ok()
            .and_then(|text| pref(&text, PREF_KEY).map(|v| v == "off"))
            .unwrap_or(false);
        self.enabled.store(!off, Ordering::Relaxed);
        self.prefs = Some(settings);
        self
    }

    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    /// Switches recording on or off for every host, and remembers it.
    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::Relaxed);
        if let Some(path) = &self.prefs {
            let text = std::fs::read_to_string(path).unwrap_or_default();
            let text = set_pref(&text, PREF_KEY, if on { "on" } else { "off" });
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(path, text);
        }
    }

    pub fn host(&self, uri: &str) -> HostXmlHistory {
        HostXmlHistory {
            dir: self.root.join(safe_name(uri)),
            limit: self.limit,
            enabled: self.enabled.clone(),
        }
    }
}

impl HostXmlHistory {
    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    /// Saves `xml` as the VM's newest version, unless recording is off or
    /// it matches the newest already kept. Returns whether it was saved.
    pub fn record(&self, xml: &str, reason: &str) -> io::Result<bool> {
        if !self.enabled() {
            return Ok(false);
        }
        let dir = self.vm_dir(xml);
        if let Some(newest) = self.files(&dir).last()
            && let Ok(v) = read_version(newest)
            && same_definition(&v.xml, xml)
        {
            return Ok(false);
        }
        std::fs::create_dir_all(&dir)?;
        let ms = now_ms();
        let mut seq = 0;
        let path = loop {
            let p = dir.join(format!("{ms:013}-{seq:03}.xml"));
            if !p.exists() {
                break p;
            }
            seq += 1;
        };
        let reason = reason.replace("--", "-").replace('\n', " ");
        std::fs::write(&path, format!("<!-- virt-oxide: {reason} -->\n{xml}"))?;
        let files = self.files(&dir);
        for old in files.iter().take(files.len().saturating_sub(self.limit)) {
            let _ = std::fs::remove_file(old);
        }
        Ok(true)
    }

    /// The VM's versions, newest first. `xml` is any of its definitions;
    /// the VM is found by UUID, so renaming it keeps its history.
    pub fn list(&self, xml: &str) -> Vec<XmlVersion> {
        let mut out: Vec<XmlVersion> = self
            .files(&self.vm_dir(xml))
            .iter()
            .filter_map(|p| read_version(p).ok())
            .collect();
        out.reverse();
        out
    }

    pub fn get(&self, xml: &str, id: &str) -> Option<XmlVersion> {
        if id.contains(['/', '\\']) || id.starts_with('.') {
            return None;
        }
        read_version(&self.vm_dir(xml).join(format!("{id}.xml"))).ok()
    }

    fn vm_dir(&self, xml: &str) -> PathBuf {
        let d = vo_model::Domain::parse(xml).ok();
        let key = match d.as_ref().and_then(|d| d.uuid().map(str::to_owned)) {
            Some(uuid) => safe_name(&uuid),
            None => format!(
                "name-{}",
                safe_name(d.as_ref().map(|d| d.name()).unwrap_or("unknown"))
            ),
        };
        self.dir.join(key)
    }

    /// Version files, oldest first.
    fn files(&self, dir: &Path) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "xml"))
            .collect();
        v.sort();
        v
    }
}

fn read_version(path: &Path) -> io::Result<XmlVersion> {
    let text = std::fs::read_to_string(path)?;
    let id = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_owned();
    let saved_ms = id
        .split('-')
        .next()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let (reason, xml) = match text
        .strip_prefix("<!-- virt-oxide: ")
        .and_then(|rest| rest.split_once(" -->\n"))
    {
        Some((reason, xml)) => (reason.to_owned(), xml.to_owned()),
        None => (String::new(), text),
    };
    Ok(XmlVersion {
        id,
        saved_ms,
        reason,
        xml,
    })
}

/// Equal but for indentation and blank lines.
pub fn same_definition(a: &str, b: &str) -> bool {
    let lines = |s: &str| {
        s.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    lines(a) == lines(b)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn safe_name(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect::<String>()
        .trim_start_matches('.')
        .to_owned()
}

/// `key = value` from a settings file.
fn pref<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim() == key).then(|| v.trim())
    })
}

fn set_pref(text: &str, key: &str, value: &str) -> String {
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
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Same,
    Removed,
    Added,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub change: Change,
    pub text: String,
}

impl DiffLine {
    pub fn new(change: Change, text: impl Into<String>) -> Self {
        Self {
            change,
            text: text.into(),
        }
    }
}

/// Line by line, what turns `old` into `new` (longest common subsequence;
/// definitions are a few hundred lines).
pub fn diff_lines(old: &str, new: &str) -> Vec<DiffLine> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let (n, m) = (a.len(), b.len());
    // lcs[i][j]: common lines of a[i..] and b[j..].
    let mut lcs = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if a[i].trim_end() == b[j].trim_end() {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::with_capacity(n.max(m));
    while i < n || j < m {
        if i < n && j < m && a[i].trim_end() == b[j].trim_end() {
            out.push(DiffLine::new(Change::Same, b[j]));
            i += 1;
            j += 1;
        } else if i < n && (j == m || lcs[i + 1][j] >= lcs[i][j + 1]) {
            out.push(DiffLine::new(Change::Removed, a[i]));
            i += 1;
        } else {
            out.push(DiffLine::new(Change::Added, b[j]));
            j += 1;
        }
    }
    out
}

/// The changed parts of [`diff_lines`], each with up to `context` unchanged
/// lines around it. Empty when nothing changed.
pub fn diff_hunks(old: &str, new: &str, context: usize) -> Vec<Vec<DiffLine>> {
    let lines = diff_lines(old, new);
    let changed: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.change != Change::Same)
        .map(|(i, _)| i)
        .collect();
    let mut hunks: Vec<(usize, usize)> = Vec::new();
    for i in changed {
        let (lo, hi) = (
            i.saturating_sub(context),
            (i + context + 1).min(lines.len()),
        );
        match hunks.last_mut() {
            Some(last) if lo <= last.1 => last.1 = hi,
            _ => hunks.push((lo, hi)),
        }
    }
    hunks
        .into_iter()
        .map(|(lo, hi)| lines[lo..hi].to_vec())
        .collect()
}
