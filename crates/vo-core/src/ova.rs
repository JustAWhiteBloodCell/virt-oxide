//! OVF packages (`.ova`): a tar holding an `.ovf` descriptor, a manifest
//! and the disk images. The descriptor is read straight from the tar; the
//! disks are unpacked only when the VM is created, since they're big.

use std::fs::File;
use std::io::{self, Read};
use std::path::{Component, Path};

/// What's in an `.ova`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OvaPackage {
    /// The `.ovf` descriptor's text.
    pub ovf: String,
    /// Disk image members (`.vmdk`, `.vhd`, `.img`, `.qcow2`), in order.
    pub disks: Vec<String>,
}

const DISK_EXTENSIONS: &[&str] = &["vmdk", "vhd", "vhdx", "img", "qcow2", "raw"];

/// Reads the descriptor and lists the disks, without unpacking anything.
pub fn read(path: &Path) -> io::Result<OvaPackage> {
    let mut archive = tar::Archive::new(File::open(path)?);
    let mut ovf = None;
    let mut disks = Vec::new();
    for entry in archive.entries()? {
        let mut entry = entry?;
        let name = entry.path()?.to_string_lossy().into_owned();
        let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        if ext == "ovf" && ovf.is_none() {
            let mut text = String::new();
            entry.read_to_string(&mut text)?;
            ovf = Some(text);
        } else if DISK_EXTENSIONS.contains(&ext.as_str()) {
            disks.push(name);
        }
    }
    let ovf = ovf.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "no .ovf descriptor in this package",
        )
    })?;
    Ok(OvaPackage { ovf, disks })
}

/// Unpacks the members named in `files` into `dest` (made if needed).
/// Names that would land outside `dest` are refused.
pub fn unpack(path: &Path, files: &[String], dest: &Path) -> io::Result<()> {
    for f in files {
        let p = Path::new(f);
        if p.components().any(|c| !matches!(c, Component::Normal(_))) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("refusing to unpack {f}: it points outside the folder"),
            ));
        }
    }
    std::fs::create_dir_all(dest)?;
    let mut archive = tar::Archive::new(File::open(path)?);
    let mut left: Vec<&String> = files.iter().collect();
    for entry in archive.entries()? {
        let mut entry = entry?;
        let name = entry.path()?.to_string_lossy().into_owned();
        if let Some(i) = left.iter().position(|f| **f == name) {
            left.remove(i);
            let target = dest.join(&name);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut out = File::create(target)?;
            io::copy(&mut entry, &mut out)?;
        }
        if left.is_empty() {
            break;
        }
    }
    match left.first() {
        Some(missing) => Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("{missing} is not in the package"),
        )),
        None => Ok(()),
    }
}

/// Disks to unpack from an `.ova` before its VM is created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unpack {
    pub ova: String,
    pub files: Vec<String>,
    /// Where they go; removed once the VM's disks are in the pool.
    pub dest: String,
}

impl Unpack {
    pub fn run(&self) -> io::Result<()> {
        unpack(Path::new(&self.ova), &self.files, Path::new(&self.dest))
    }
}

/// Where an `.ova`'s disks are unpacked: the user's cache folder.
pub fn unpack_dir(ova: &Path) -> String {
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    let stem = ova
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "package".into());
    cache
        .join("virt-oxide")
        .join("ova")
        .join(stem)
        .to_string_lossy()
        .into_owned()
}
