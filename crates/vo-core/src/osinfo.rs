//! The OS database behind the New VM wizard: reads libosinfo's osinfo-db,
//! detects the OS on an installer ISO, and turns an OS into the defaults a
//! new VM gets (firmware, TPM, buses, memory, CPUs, disk size).
//!
//! osinfo-db is plain XML (`/usr/share/osinfo/os/<vendor>/<os>.xml`), so we
//! read it directly instead of linking libosinfo. Hosts without it get a
//! small built-in database of the common installers.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use regex::Regex;
use vo_model::{DiskBus, Firmware};
use xmltree::{Element, XMLNode};

const MIB: u64 = 1024 * 1024;
const GIB: u64 = 1024 * MIB;

/// Resource figures from `<resources>`, in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Resources {
    pub ram: Option<u64>,
    pub n_cpus: Option<u32>,
    pub storage: Option<u64>,
}

/// One `<os>` entry, as written (nothing inherited yet).
#[derive(Debug, Clone)]
pub struct OsInfo {
    pub id: String,
    pub short_id: String,
    /// Every `<short-id>`, the first being [`OsInfo::short_id`].
    pub aliases: Vec<String>,
    pub name: String,
    pub vendor: String,
    pub family: String,
    pub distro: String,
    pub version: Option<String>,
    pub release_date: Option<String>,
    pub derives_from: Option<String>,
    /// x86_64 firmware listed by `<firmware>`: `Some(true)` supported,
    /// `Some(false)` explicitly unsupported.
    pub efi: Option<bool>,
    pub bios: Option<bool>,
    pub minimum: Resources,
    pub recommended: Resources,
    /// `<device id>` URIs, such as `http://pcisig.com/pci/1af4/1001`.
    pub devices: Vec<String>,
    volume_ids: Vec<Regex>,
}

/// What a new VM for an OS gets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OsProfile {
    pub id: String,
    pub short_id: String,
    pub name: String,
    pub family: String,
    pub firmware: Firmware,
    pub tpm: bool,
    pub disk_bus: DiskBus,
    /// libvirt `<model type>` for the network adapter.
    pub nic_model: String,
    pub memory_mib: u64,
    pub vcpus: u32,
    pub disk_gib: u64,
}

impl OsProfile {
    pub fn is_windows(&self) -> bool {
        self.family == "winnt"
    }
}

#[derive(Debug, thiserror::Error)]
pub enum OsDbError {
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("{path}: {message}")]
    Xml { path: PathBuf, message: String },
}

#[derive(Debug, Clone, Default)]
pub struct OsDb {
    oses: Vec<OsInfo>,
    by_id: HashMap<String, usize>,
}

/// Where distributions install osinfo-db.
const SYSTEM_DIRS: &[&str] = &[
    "/usr/share/osinfo",
    "/usr/local/share/osinfo",
    "/etc/osinfo",
];

impl OsDb {
    /// Reads every `os/**/*.xml` under `dir` (an osinfo-db root).
    pub fn load_dir(dir: &Path) -> Result<Self, OsDbError> {
        let mut db = Self::default();
        let mut files = Vec::new();
        collect_xml(&dir.join("os"), &mut files)?;
        files.sort();
        for path in files {
            let xml = std::fs::read(&path).map_err(|source| OsDbError::Io {
                path: path.clone(),
                source,
            })?;
            db.add_xml(&xml)
                .map_err(|message| OsDbError::Xml { path, message })?;
        }
        Ok(db)
    }

    /// The host's osinfo-db, or the built-in database when it has none.
    pub fn system() -> Self {
        let env = std::env::var_os("OSINFO_DATA_DIR").map(PathBuf::from);
        env.into_iter()
            .chain(SYSTEM_DIRS.iter().map(PathBuf::from))
            .filter(|d| d.join("os").is_dir())
            .find_map(|d| Self::load_dir(&d).ok().filter(|db| !db.oses.is_empty()))
            .unwrap_or_else(Self::builtin)
    }

    /// The common installers, for hosts without osinfo-db.
    pub fn builtin() -> Self {
        let mut db = Self::default();
        db.add_xml(include_bytes!("osinfo-builtin.xml"))
            .expect("built-in osinfo XML parses");
        db
    }

    /// Defaults for an OS we know nothing about.
    pub fn generic() -> OsProfile {
        OsProfile {
            id: "generic".into(),
            short_id: "generic".into(),
            name: "Other OS".into(),
            family: String::new(),
            firmware: Firmware::Uefi { secure_boot: false },
            tpm: false,
            disk_bus: DiskBus::Sata,
            nic_model: "e1000e".into(),
            memory_mib: 2048,
            vcpus: 2,
            disk_gib: 20,
        }
    }

    pub fn len(&self) -> usize {
        self.oses.len()
    }

    pub fn is_empty(&self) -> bool {
        self.oses.is_empty()
    }

    /// Looks an OS up by its full id or any of its short ids.
    pub fn get(&self, id: &str) -> Option<&OsInfo> {
        self.by_id.get(id).map(|&i| &self.oses[i])
    }

    /// The OS whose x86_64 installer media has this ISO volume ID. When
    /// several match (Windows 10 and 11 share a pattern) the newest wins.
    pub fn detect(&self, volume_id: &str) -> Option<&OsInfo> {
        self.oses
            .iter()
            .filter(|os| os.volume_ids.iter().any(|re| re.is_match(volume_id)))
            .max_by_key(|os| self.recency(os))
    }

    /// Best guess from an installer's file name, for ISOs we can't read
    /// (they live on a remote host): the distribution named in it, and the
    /// version among its numbers.
    pub fn guess_from_file_name(&self, file_name: &str) -> Option<&OsInfo> {
        let lower = file_name.to_ascii_lowercase();
        let distro = self
            .oses
            .iter()
            .map(|os| os.distro.as_str())
            .filter(|d| d.len() >= 3 && lower.contains(d))
            .max_by_key(|d| d.len())?;
        let numbers: Vec<&str> = lower
            .split(|c: char| !(c.is_ascii_digit() || c == '.'))
            .map(|t| t.trim_matches('.'))
            .filter(|t| !t.is_empty())
            .collect();
        let version_matches = |v: &str| {
            numbers.iter().any(|n| {
                *n == v
                    || v.strip_prefix(n).is_some_and(|r| r.starts_with('.'))
                    || n.strip_prefix(v).is_some_and(|r| r.starts_with('.'))
            })
        };
        let candidates = || self.oses.iter().filter(|os| os.distro == distro);
        candidates()
            .filter(|os| os.version.as_deref().is_some_and(version_matches))
            .max_by_key(|os| self.recency(os))
            .or_else(|| candidates().max_by_key(|os| self.recency(os)))
    }

    /// Detects the OS on an ISO file: its volume ID when the file can be
    /// read, otherwise its name.
    pub fn detect_iso(&self, path: &Path) -> Option<&OsInfo> {
        let from_contents = File::open(path)
            .ok()
            .and_then(|f| iso_volume_id(f).ok().flatten())
            .and_then(|id| self.detect(&id));
        from_contents.or_else(|| {
            path.file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| self.guess_from_file_name(n))
        })
    }

    /// OSes whose name or short id contains every word of `query`, newest
    /// first.
    pub fn search<'a>(&'a self, query: &str) -> impl Iterator<Item = &'a OsInfo> + 'a {
        let words: Vec<String> = query.split_whitespace().map(|w| w.to_lowercase()).collect();
        let mut hits: Vec<&OsInfo> = self
            .oses
            .iter()
            .filter(|os| {
                let hay = format!("{} {}", os.name, os.aliases.join(" ")).to_lowercase();
                words.iter().all(|w| hay.contains(w.as_str()))
            })
            .collect();
        hits.sort_by(|a, b| {
            self.recency(b)
                .cmp(&self.recency(a))
                .then_with(|| a.name.cmp(&b.name))
        });
        hits.into_iter()
    }

    /// The defaults for an OS, following `derives-from` for anything it
    /// doesn't say itself.
    pub fn profile(&self, id: &str) -> Option<OsProfile> {
        let os = self.get(id)?;
        let chain = self.chain(os);
        let nearest = |f: &dyn Fn(&OsInfo) -> Option<u64>| chain.iter().find_map(|o| f(o));

        let family = os.family.clone();
        let windows = family == "winnt";
        let linux = family == "linux";
        let release = chain.iter().find_map(|o| o.release_date.clone());
        let efi = chain.iter().find_map(|o| o.efi);
        let bios = chain.iter().find_map(|o| o.bios);
        let modern = release.as_deref().is_some_and(|d| d >= "2012");
        let uefi = efi == Some(true) || bios == Some(false) || ((windows || linux) && modern);
        let needs_tpm = windows && bios == Some(false);
        let firmware = if uefi {
            Firmware::Uefi {
                secure_boot: needs_tpm,
            }
        } else {
            Firmware::Bios
        };

        let has = |ids: &[&str]| {
            chain.iter().any(|o| {
                o.devices
                    .iter()
                    .any(|d| ids.iter().any(|id| d.ends_with(id)))
            })
        };
        // osinfo-db lists Haiku's virtio-blk driver, but Haiku can't boot
        // from it reliably (no boot partition found, lockups), so it gets
        // SATA like an OS with no virtio driver.
        let virtio_blk_unbootable = family == "haiku";
        let virtio_disk =
            !virtio_blk_unbootable && (linux || has(&["pci/1af4/1001", "pci/1af4/1042"]));
        let nic_model = if linux || has(&["pci/1af4/1000", "pci/1af4/1041"]) {
            "virtio"
        } else if (windows && modern) || has(&["pci/8086/10d3"]) {
            "e1000e"
        } else {
            // The oldest Intel adapter QEMU has: the one nearly every OS
            // without virtio has a driver for (Haiku, the BSDs, DOS, XP).
            "e1000"
        };

        let ram = nearest(&|o| o.recommended.ram)
            .or_else(|| nearest(&|o| o.minimum.ram))
            .unwrap_or(0)
            .max(if windows { 4 * GIB } else { 2 * GIB });
        let vcpus = chain
            .iter()
            .find_map(|o| o.recommended.n_cpus)
            .or_else(|| chain.iter().find_map(|o| o.minimum.n_cpus))
            .unwrap_or(0)
            .max(2);
        let storage = nearest(&|o| o.recommended.storage)
            .or_else(|| nearest(&|o| o.minimum.storage))
            .unwrap_or(0)
            .max(if windows { 64 * GIB } else { 20 * GIB });

        Some(OsProfile {
            id: os.id.clone(),
            short_id: os.short_id.clone(),
            name: os.name.clone(),
            family,
            firmware,
            tpm: needs_tpm,
            disk_bus: if virtio_disk {
                DiskBus::Virtio
            } else {
                DiskBus::Sata
            },
            nic_model: nic_model.into(),
            memory_mib: ram / MIB,
            vcpus,
            disk_gib: storage.div_ceil(GIB),
        })
    }

    /// How new an OS is, for "newest first": its release date (or, before
    /// osinfo-db records one, its nearest ancestor's), then its version.
    fn recency(&self, os: &OsInfo) -> (Option<String>, Vec<u64>) {
        let date = self.chain(os).iter().find_map(|o| o.release_date.clone());
        let version = os
            .version
            .as_deref()
            .unwrap_or_default()
            .split('.')
            .map_while(|p| p.parse().ok())
            .collect();
        (date, version)
    }

    /// The OS and its ancestors, nearest first.
    fn chain<'a>(&'a self, os: &'a OsInfo) -> Vec<&'a OsInfo> {
        let mut chain = vec![os];
        while let Some(parent) = chain
            .last()
            .and_then(|o| o.derives_from.as_deref())
            .and_then(|id| self.get(id))
        {
            if chain.iter().any(|o| o.id == parent.id) || chain.len() > 64 {
                break;
            }
            chain.push(parent);
        }
        chain
    }

    fn add_xml(&mut self, xml: &[u8]) -> Result<(), String> {
        let root = Element::parse(xml).map_err(|e| e.to_string())?;
        for el in elements(&root).filter(|e| e.name == "os") {
            if let Some(os) = parse_os(el) {
                let index = self.oses.len();
                self.by_id.insert(os.id.clone(), index);
                for alias in &os.aliases {
                    self.by_id.entry(alias.clone()).or_insert(index);
                }
                self.oses.push(os);
            }
        }
        Ok(())
    }
}

fn collect_xml(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), OsDbError> {
    let entries = std::fs::read_dir(dir).map_err(|source| OsDbError::Io {
        path: dir.to_owned(),
        source,
    })?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_xml(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "xml") {
            out.push(path);
        }
    }
    Ok(())
}

fn elements(e: &Element) -> impl Iterator<Item = &Element> {
    e.children.iter().filter_map(XMLNode::as_element)
}

fn text(e: &Element) -> Option<String> {
    e.get_text()
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty())
}

/// Text of the first `name` child without attributes (the untranslated one).
fn child_text(e: &Element, name: &str) -> Option<String> {
    elements(e)
        .find(|c| c.name == name && c.attributes.is_empty())
        .and_then(text)
}

fn x86_64(e: &Element) -> bool {
    e.attributes
        .get("arch")
        .is_none_or(|a| a == "x86_64" || a == "all")
}

fn resources(e: &Element) -> Resources {
    let num = |name: &str| child_text(e, name).and_then(|t| t.parse::<u64>().ok());
    Resources {
        ram: num("ram"),
        n_cpus: num("n-cpus").map(|n| n as u32),
        storage: num("storage"),
    }
}

fn merge(into: &mut Resources, from: Resources) {
    into.ram = into.ram.or(from.ram);
    into.n_cpus = into.n_cpus.or(from.n_cpus);
    into.storage = into.storage.or(from.storage);
}

fn parse_os(el: &Element) -> Option<OsInfo> {
    let id = el.attributes.get("id")?.clone();
    let aliases: Vec<String> = elements(el)
        .filter(|c| c.name == "short-id")
        .filter_map(text)
        .collect();
    let mut os = OsInfo {
        short_id: aliases.first().cloned().unwrap_or_else(|| id.clone()),
        aliases,
        name: child_text(el, "name").unwrap_or_else(|| id.clone()),
        vendor: child_text(el, "vendor").unwrap_or_default(),
        family: child_text(el, "family").unwrap_or_default(),
        distro: child_text(el, "distro").unwrap_or_default(),
        version: child_text(el, "version"),
        release_date: child_text(el, "release-date"),
        derives_from: elements(el)
            .find(|c| c.name == "derives-from")
            .and_then(|c| c.attributes.get("id").cloned()),
        id,
        efi: None,
        bios: None,
        minimum: Resources::default(),
        recommended: Resources::default(),
        devices: Vec::new(),
        volume_ids: Vec::new(),
    };
    for child in elements(el) {
        match child.name.as_str() {
            "firmware" if child.attributes.get("arch").is_some_and(|a| a == "x86_64") => {
                let supported = child
                    .attributes
                    .get("supported")
                    .is_none_or(|s| s != "false");
                match child.attributes.get("type").map(String::as_str) {
                    Some("efi") => os.efi = Some(supported),
                    Some("bios") => os.bios = Some(supported),
                    _ => {}
                }
            }
            "media" if child.attributes.get("arch").is_some_and(|a| a == "x86_64") => {
                let patterns = elements(child)
                    .filter(|c| c.name == "iso")
                    .flat_map(elements)
                    .filter(|c| c.name == "volume-id")
                    .filter_map(text);
                // A pattern Rust's regex can't compile just never matches.
                os.volume_ids
                    .extend(patterns.filter_map(|p| Regex::new(&p).ok()));
            }
            "resources" if x86_64(child) => {
                for level in elements(child) {
                    match level.name.as_str() {
                        "minimum" => merge(&mut os.minimum, resources(level)),
                        "recommended" => merge(&mut os.recommended, resources(level)),
                        _ => {}
                    }
                }
            }
            "devices" => os.devices.extend(
                elements(child)
                    .filter(|c| c.name == "device")
                    .filter_map(|c| c.attributes.get("id").cloned()),
            ),
            _ => {}
        }
    }
    Some(os)
}

/// The volume ID of an ISO 9660 image, from its primary volume descriptor
/// (sector 16). `None` when the data isn't an ISO.
pub fn iso_volume_id(mut reader: impl Read + Seek) -> io::Result<Option<String>> {
    let mut pvd = [0u8; 72];
    reader.seek(SeekFrom::Start(0x8000))?;
    match reader.read_exact(&mut pvd) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    if pvd[0] != 1 || &pvd[1..6] != b"CD001" {
        return Ok(None);
    }
    let id = String::from_utf8_lossy(&pvd[40..72]).trim().to_owned();
    Ok((!id.is_empty()).then_some(id))
}
