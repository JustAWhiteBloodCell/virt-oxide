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
    /// Installer volume IDs, each with whether its media is 64-bit.
    volume_ids: Vec<(Regex, bool)>,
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
    /// Needs the i440fx `pc` machine: the OS has no SATA (AHCI) driver and
    /// q35 has no IDE.
    pub legacy_pc: bool,
    /// libvirt `<model type>` for the network adapter.
    pub nic_model: String,
    pub memory_mib: u64,
    pub vcpus: u32,
    pub disk_gib: u64,
    /// DOS, Windows 3.x or 9x: a period PC, emulated.
    pub retro: Option<RetroPc>,
}

/// The PCs DOS and Windows before 2000 were written for. They get one
/// Pentium-class CPU under QEMU's emulator (TCG) rather than KVM: under
/// KVM they see the host's real CPU, and its speed and features crash
/// them (Windows 95's "Windows protection error" past ~2 GHz, VxD
/// errors with `-cpu host`, Windows 98 hanging at its logo). Their
/// devices are ones they have drivers for out of the box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetroPc {
    /// MS-DOS, FreeDOS and other DOSes.
    Dos,
    /// Windows 1.0 to 3.11.
    Win16,
    Win95,
    /// Windows 98 and Me.
    Win98,
}

impl RetroPc {
    pub fn of(family: &str, short_id: &str) -> Option<Self> {
        match family {
            "dos" => Some(Self::Dos),
            "win16" => Some(Self::Win16),
            "win9x" if short_id.starts_with("win95") => Some(Self::Win95),
            "win9x" => Some(Self::Win98),
            _ => None,
        }
    }

    /// QEMU's CPU model: one the OS knew when it shipped.
    pub fn cpu_model(self) -> &'static str {
        match self {
            Self::Dos | Self::Win16 => "pentium",
            Self::Win95 => "pentium2",
            Self::Win98 => "pentium3",
        }
    }

    pub fn memory_mib(self) -> u64 {
        match self {
            Self::Dos | Self::Win16 => 64,
            Self::Win95 => 128,
            Self::Win98 => 256,
        }
    }

    /// Windows 9x won't start with more memory than this unless patched.
    pub fn memory_limit_mib(self) -> Option<u64> {
        match self {
            Self::Win95 => Some(480),
            Self::Win98 => Some(512),
            Self::Dos | Self::Win16 => None,
        }
    }

    /// FAT16 tops out at 2 GiB a partition; Windows 95 is often the
    /// original release, FAT16 too.
    pub fn disk_gib(self) -> u64 {
        match self {
            Self::Dos | Self::Win16 | Self::Win95 => 2,
            Self::Win98 => 8,
        }
    }

    /// Windows 95 and later ship a Cirrus Logic GD5446 driver (more
    /// colours and resolutions than plain VGA); DOS and 3.x get VGA.
    pub fn video(self) -> &'static str {
        match self {
            Self::Dos | Self::Win16 => "vga",
            Self::Win95 | Self::Win98 => "cirrus",
        }
    }

    /// Windows 9x ships an AMD PCnet driver; DOS packet drivers and
    /// Windows for Workgroups know the NE2000.
    pub fn nic_model(self) -> &'static str {
        match self {
            Self::Dos | Self::Win16 => "ne2k_pci",
            Self::Win95 | Self::Win98 => "pcnet",
        }
    }

    /// Windows 98 was the first with ACPI; the rest power off over APM,
    /// which SeaBIOS provides.
    pub fn acpi(self) -> bool {
        self == Self::Win98
    }
}

impl OsProfile {
    pub fn is_windows(&self) -> bool {
        self.family == "winnt"
    }
}

/// The type of OS, as New VM asks for it before the version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OsKind {
    Windows,
    Linux,
    Bsd,
    Other,
}

impl OsKind {
    pub const ALL: [Self; 4] = [Self::Windows, Self::Linux, Self::Bsd, Self::Other];

    /// The type an osinfo `<family>` belongs to.
    pub fn of(family: &str) -> Self {
        let family = family.to_ascii_lowercase();
        if family.starts_with("win") {
            Self::Windows
        } else if family == "linux" {
            Self::Linux
        } else if family.ends_with("bsd") {
            Self::Bsd
        } else {
            Self::Other
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Windows => "Windows",
            Self::Linux => "Linux",
            Self::Bsd => "BSD",
            Self::Other => "Other",
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Linux => "linux",
            Self::Bsd => "bsd",
            Self::Other => "other",
        }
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
            legacy_pc: false,
            memory_mib: 2048,
            vcpus: 2,
            disk_gib: 20,
            retro: None,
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

    /// The OS whose installer media has this ISO volume ID. 32-bit media
    /// count too (XP, 2000 and 9x only came that way; an x86_64 host runs
    /// them), but a 64-bit match wins, then the pattern that matches more
    /// of the ID (CentOS 6.10's bare `CentOS` loses to Stream 9's full
    /// name), then the newest (Windows 10 and 11 share a pattern).
    pub fn detect(&self, volume_id: &str) -> Option<&OsInfo> {
        self.oses
            .iter()
            .filter_map(|os| {
                let best = os
                    .volume_ids
                    .iter()
                    .filter_map(|(re, x64)| Some((*x64, re.find(volume_id)?.len())))
                    .max()?;
                Some((best, os))
            })
            .max_by_key(|((x64, len), os)| (*x64, *len, self.recency(os)))
            .map(|(_, os)| os)
    }

    /// Old Windows discs, by the tag files in their root directory: these
    /// name the product whatever the volume is called.
    pub fn detect_tag_files(&self, root: &[String]) -> Option<&OsInfo> {
        let has = |f: &dyn Fn(&str) -> bool| root.iter().any(|n| f(n));
        let id = if has(&|n| n.starts_with("WIN52")) {
            "win2k3"
        } else if has(&|n| n.starts_with("WIN51")) {
            "winxp"
        } else if has(&|n| n.starts_with("CDROM_") && n.ends_with(".5")) {
            "win2k"
        } else if has(&|n| n.starts_with("CDROM_") && n.ends_with(".40")) {
            "winnt4.0"
        } else if has(&|n| n == "WIN9X") {
            "winme"
        } else if has(&|n| n == "WIN98") {
            "win98"
        } else if has(&|n| n == "WIN95") {
            "win95"
        } else {
            return None;
        };
        self.get(id)
    }

    /// The OS whose product name is in a file name: every word of the name
    /// but the vendor's ("Windows XP" → `xp`; "Windows NT Server 4.0" →
    /// `nt` and `4.0`), the most specific match first ("Server 2012 R2"
    /// over "Server 2012").
    fn guess_from_product_name(&self, tokens: &[&str]) -> Option<&OsInfo> {
        const GENERIC: &[&str] = &["microsoft", "windows", "server", "edition", "linux", "gnu"];
        let has = |word: &str| {
            tokens.iter().any(|t| {
                *t == word
                    || word.strip_prefix(t).is_some_and(|r| r.starts_with('.'))
                    || t.strip_prefix(word).is_some_and(|r| r.starts_with('.'))
            })
        };
        let server = tokens.iter().any(|t| *t == "server" || *t == "srv");
        let windows = tokens.iter().any(|t| t.starts_with("win"));
        self.oses
            .iter()
            .filter_map(|os| {
                let name = os.name.to_ascii_lowercase();
                let words: Vec<&str> = name
                    .split(|c: char| !(c.is_ascii_alphanumeric() || c == '.'))
                    .filter(|w| !w.is_empty() && !GENERIC.contains(w))
                    .collect();
                // "Windows 98" is just `98`: only with "win" in the name too.
                let numbers_only = words
                    .iter()
                    .all(|w| !w.chars().any(|c| c.is_ascii_alphabetic()));
                if words.is_empty() || (numbers_only && !windows) {
                    return None;
                }
                words
                    .iter()
                    .all(|w| has(w) || (*w == "millennium" && has("me")))
                    .then(|| {
                        let says_server = name.split_whitespace().any(|w| w == "server");
                        (words.len(), says_server == server, os)
                    })
            })
            .max_by_key(|(n, server_match, os)| (*n, *server_match, self.recency(os)))
            .map(|(_, _, os)| os)
    }

    /// Best guess from an installer's file name, for ISOs we can't read
    /// (they live on a remote host): the distribution named in it, and the
    /// version among its numbers.
    pub fn guess_from_file_name(&self, file_name: &str) -> Option<&OsInfo> {
        let lower = file_name.to_ascii_lowercase();
        let stem = lower.strip_suffix(".iso").unwrap_or(&lower);
        let mut tokens: Vec<&str> = stem
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '.'))
            .map(|t| t.trim_matches('.'))
            .filter(|t| !t.is_empty())
            .collect();
        // "win2000pro" also as "win", "2000", "pro".
        let split: Vec<&str> = tokens
            .iter()
            .flat_map(|t| split_letters_and_digits(t))
            .collect();
        tokens.extend(split);
        // Ubuntu's flavours (Kubuntu, Xubuntu, Lubuntu) install as Ubuntu.
        if tokens.iter().any(|t| t.len() > 6 && t.ends_with("ubuntu")) {
            tokens.push("ubuntu");
        }
        if let Some(os) = self.guess_from_product_name(&tokens) {
            return Some(os);
        }
        // The distribution must be a whole word ("coreos" is not Endless
        // OS's "eos"; "darwinx86" is not Windows). Windows' internal
        // version numbers mean nothing in a name, so it needs its
        // product name, matched above.
        let distro = self
            .oses
            .iter()
            .map(|os| os.distro.as_str())
            .filter(|d| d.len() >= 3 && !d.starts_with("win") && tokens.contains(d))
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
        let info = File::open(path)
            .ok()
            .and_then(|f| read_iso_info(f).ok().flatten());
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        self.detect_disc(info.as_ref(), name)
    }

    /// What a disc is, from what it says about itself, else its file name:
    /// tag files first (old Windows), then the volume ID, then the file
    /// name.
    pub fn detect_disc(&self, info: Option<&IsoInfo>, file_name: &str) -> Option<&OsInfo> {
        let by_name = self.guess_from_file_name(file_name);
        let Some(info) = info else { return by_name };
        if let Some(os) = self.detect_tag_files(&info.root) {
            return Some(os);
        }
        // A default label says nothing; go by the rest.
        let volume = if is_nameless_volume(&info.volume_id) {
            ""
        } else {
            info.volume_id.as_str()
        };
        if let Some(os) = Some(volume)
            .filter(|v| !v.is_empty())
            .and_then(|v| self.detect(v))
        {
            // Windows 10 and 11 discs share a volume ID: the name decides
            // between OSes the ID fits.
            return Some(
                by_name
                    .filter(|n| self.media_matches(n, volume))
                    .unwrap_or(os),
            );
        }
        by_name
            // What the disc calls itself: "OpenIndiana_Live_X86", or an
            // openSUSE disc's publisher.
            .or_else(|| self.guess_from_file_name(&format!("{volume} {}", info.publisher)))
            .or_else(|| self.detect_family(info))
    }

    /// Whether one of `os`'s installer volume ID patterns fits `volume`.
    fn media_matches(&self, os: &OsInfo, volume: &str) -> bool {
        os.volume_ids.iter().any(|(re, _)| re.is_match(volume))
    }

    /// For discs osinfo-db doesn't know (Linux Mint, Kali, pfSense…): the
    /// newest of their family, so they still get its defaults. FreeBSD
    /// derivatives say so in their system ID; Linux discs by the layout
    /// their installers use.
    fn detect_family(&self, info: &IsoInfo) -> Option<&OsInfo> {
        let newest = |f: &dyn Fn(&OsInfo) -> bool| {
            self.oses
                .iter()
                .filter(|os| f(os))
                .max_by_key(|os| self.recency(os))
        };
        if info.system_id.eq_ignore_ascii_case("FreeBSD") {
            return newest(&|os| os.distro == "freebsd");
        }
        const LINUX_MARKERS: &[&str] = &[
            "CASPER",
            "LIVE",
            "LIVEOS",
            "DEBIAN",
            "DISTS",
            ".TREEINFO",
            ".DISCINFO",
            "ARCH",
            "APKS",
        ];
        if info
            .root
            .iter()
            .any(|n| LINUX_MARKERS.contains(&n.to_ascii_uppercase().as_str()))
        {
            // osinfo-db's "Generic Linux <year>" entries.
            return newest(&|os| {
                os.short_id
                    .strip_prefix("linux")
                    .is_some_and(|y| y.len() == 4 && y.chars().all(|c| c.is_ascii_digit()))
            });
        }
        None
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

    /// Every OS of `kind` whose name or short id has every word of
    /// `query`: grouped by distribution in name order, newest first
    /// within each.
    pub fn versions<'a>(&'a self, kind: OsKind, query: &str) -> Vec<&'a OsInfo> {
        let mut hits: Vec<&OsInfo> = self
            .search(query)
            .filter(|os| OsKind::of(&os.family) == kind)
            .collect();
        // `search` already put them newest first; a stable sort keeps that.
        hits.sort_by_cached_key(|os| os.distro.to_lowercase());
        hits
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
        // DOS, 9x and NT up to Server 2003 have no AHCI driver; Vista has.
        let legacy_pc = matches!(family.as_str(), "dos" | "win9x" | "win16")
            || (windows && release.as_deref().is_some_and(|d| d < "2006"));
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

        let retro = RetroPc::of(&family, &os.short_id);
        if let Some(r) = retro {
            return Some(OsProfile {
                id: os.id.clone(),
                short_id: os.short_id.clone(),
                name: os.name.clone(),
                family,
                firmware: Firmware::Bios,
                tpm: false,
                disk_bus: DiskBus::Ide,
                legacy_pc: true,
                nic_model: r.nic_model().into(),
                memory_mib: r.memory_mib(),
                vcpus: 1,
                disk_gib: r.disk_gib(),
                retro,
            });
        }
        Some(OsProfile {
            id: os.id.clone(),
            short_id: os.short_id.clone(),
            name: os.name.clone(),
            family,
            firmware,
            tpm: needs_tpm,
            disk_bus: if legacy_pc {
                DiskBus::Ide
            } else if virtio_disk {
                DiskBus::Virtio
            } else {
                DiskBus::Sata
            },
            nic_model: nic_model.into(),
            legacy_pc,
            memory_mib: ram / MIB,
            vcpus,
            disk_gib: storage.div_ceil(GIB),
            retro: None,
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
            "media"
                if child
                    .attributes
                    .get("arch")
                    .is_some_and(|a| matches!(a.as_str(), "x86_64" | "i686" | "i586" | "i386")) =>
            {
                let x64 = child.attributes.get("arch").is_some_and(|a| a == "x86_64");
                let patterns = elements(child)
                    .filter(|c| c.name == "iso")
                    .flat_map(elements)
                    .filter(|c| c.name == "volume-id")
                    .filter_map(text);
                // A pattern Rust's regex can't compile just never matches;
                // one that fits a nameless disc's label proves nothing.
                os.volume_ids.extend(
                    patterns
                        .filter_map(|p| volume_regex(&p))
                        .filter(|re| !NAMELESS_VOLUME_IDS.iter().any(|n| re.is_match(n)))
                        .map(|re| (re, x64)),
                );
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
    let id = pvd_text(&pvd[40..72]);
    Ok((!id.is_empty()).then_some(id))
}

/// Volume IDs disc tools write when nobody names the disc (xorriso's
/// `ISOIMAGE`, mkisofs's `CDROM`, Windows' `New Volume`). Any OS's disc
/// can carry one, so they're never evidence: one ALT 8.2 disc kept
/// `ISOIMAGE`, and every xorriso-built disc became ALT 8.2.
pub const NAMELESS_VOLUME_IDS: &[&str] = &[
    "ISOIMAGE",
    "CDROM",
    "CD_ROM",
    "CDROM_IMAGE",
    "CD-ROM",
    "DVD",
    "DVDROM",
    "DVD_ROM",
    "DVD-ROM",
    "NEW_VOLUME",
    "New Volume",
    "UNTITLED",
    "Untitled",
    "VOLUME",
    "ISO",
    "BOOT",
    "LABEL",
];

/// Whether `volume` is a label nobody chose (see [`NAMELESS_VOLUME_IDS`]).
pub fn is_nameless_volume(volume: &str) -> bool {
    let v = volume.trim();
    v.is_empty()
        || NAMELESS_VOLUME_IDS
            .iter()
            .any(|n| n.eq_ignore_ascii_case(v))
}

/// A `<volume-id>` pattern, matched from the start of the volume ID:
/// unanchored, Mageia 1's `1-x86_64` matched every `….1-x86_64` disc.
/// Patterns that mean "anywhere" say so with a leading `.*`.
fn volume_regex(pattern: &str) -> Option<Regex> {
    Regex::new(&format!("^(?:{pattern})")).ok()
}

/// What an ISO 9660 image says about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IsoInfo {
    pub volume_id: String,
    pub system_id: String,
    pub publisher: String,
    /// Root directory names, upper-case, without `;1`.
    pub root: Vec<String>,
}

/// Reads an ISO's primary volume descriptor and root directory; `None`
/// when the data isn't ISO 9660 (HFS, UFS, a floppy image).
pub fn read_iso_info(mut reader: impl Read + Seek) -> io::Result<Option<IsoInfo>> {
    let mut pvd = vec![0u8; 2048];
    reader.seek(SeekFrom::Start(0x8000))?;
    match reader.read_exact(&mut pvd) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    if pvd[0] != 1 || &pvd[1..6] != b"CD001" {
        return Ok(None);
    }
    let field = |r: std::ops::Range<usize>| pvd_text(&pvd[r]);
    let info = IsoInfo {
        volume_id: field(40..72),
        system_id: field(8..40),
        publisher: field(318..446),
        root: Vec::new(),
    };
    let root = iso_root_names(&mut reader)?;
    Ok(Some(IsoInfo { root, ..info }))
}

/// A PVD text field: space-padded, or NUL-padded by some tools.
fn pvd_text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .trim_matches(|c: char| c == '\0' || c.is_whitespace())
        .to_owned()
}

/// The names in an ISO 9660 image's root directory, upper-case and without
/// `;1` version suffixes. Empty when the data isn't an ISO.
pub fn iso_root_names(mut reader: impl Read + Seek) -> io::Result<Vec<String>> {
    let mut pvd = [0u8; 190];
    reader.seek(SeekFrom::Start(0x8000))?;
    match reader.read_exact(&mut pvd) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(Vec::new()),
        Err(e) => return Err(e),
    }
    if pvd[0] != 1 || &pvd[1..6] != b"CD001" {
        return Ok(Vec::new());
    }
    let root = &pvd[156..190];
    let lba = u32::from_le_bytes(root[2..6].try_into().expect("4 bytes"));
    // A root directory with thousands of entries is still well under this.
    let len = u32::from_le_bytes(root[10..14].try_into().expect("4 bytes")).min(256 * 1024);
    let mut dir = vec![0u8; len as usize];
    reader.seek(SeekFrom::Start(u64::from(lba) * 2048))?;
    let read = reader.read(&mut dir)?;
    dir.truncate(read);
    let mut names = Vec::new();
    let mut at = 0;
    while at < dir.len() {
        let rec_len = dir[at] as usize;
        if rec_len == 0 {
            // Records don't cross sectors: the rest of this one is padding.
            at = (at / 2048 + 1) * 2048;
            continue;
        }
        let Some(rec) = dir.get(at..at + rec_len) else {
            break;
        };
        let name_len = rec.get(32).copied().unwrap_or(0) as usize;
        if let Some(name) = rec.get(33..33 + name_len)
            && !matches!(name, [0] | [1])
        {
            let name = String::from_utf8_lossy(name).to_ascii_uppercase();
            let name = name.split(';').next().unwrap_or_default();
            names.push(name.trim_end_matches('.').to_owned());
        }
        at += rec_len;
    }
    Ok(names)
}

/// `win2000pro` → `win`, `2000`, `pro`. Dots stay with the digits.
fn split_letters_and_digits(token: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let digitish = |c: char| c.is_ascii_digit() || c == '.';
    let mut prev: Option<bool> = None;
    for (i, c) in token.char_indices() {
        let d = digitish(c);
        if prev.is_some_and(|p| p != d) {
            out.push(&token[start..i]);
            start = i;
        }
        prev = Some(d);
    }
    if start > 0 {
        out.push(&token[start..]);
    }
    out
}
