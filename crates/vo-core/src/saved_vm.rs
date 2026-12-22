//! VM > Save to Folder: a powered-off VM's definition, hard disks and UEFI
//! variables, copied to a folder of its own that can be kept or moved
//! anywhere. File > Open on its `.xml` copies it all back into a host's
//! storage, exactly as it was. (An OVF package is for other programs, and
//! keeps only what they understand.)

use std::io::Read;
use std::path::{Path, PathBuf};

use vo_libvirt::{Hypervisor, HypervisorError, Result};
use vo_model::{Domain, PowerState};

/// Copies a disk image virt-oxide can read itself.
pub trait DiskCopier {
    /// Writes `src` (in QEMU format `format`) to `out` in the same format,
    /// its snapshot layers merged into the one file.
    fn copy(&self, src: &Path, format: &str, out: &Path) -> std::io::Result<()>;
}

impl DiskCopier for crate::ovf::QemuImg {
    fn copy(&self, src: &Path, format: &str, out: &Path) -> std::io::Result<()> {
        Self::run(&[
            "convert".as_ref(),
            "-q".as_ref(),
            "-f".as_ref(),
            format.as_ref(),
            "-O".as_ref(),
            format.as_ref(),
            src.as_os_str(),
            out.as_os_str(),
        ])
        .map(|_| ())
    }
}

/// A VM saved to a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub folder: PathBuf,
    /// Its UEFI variables couldn't be read, so they aren't in it.
    pub fresh_uefi: bool,
}

/// A saved VM opened again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    /// Its name here, which changes if the name was taken.
    pub name: String,
    /// The definition as the host stored it.
    pub xml: String,
}

fn fail(msg: impl Into<String>) -> HypervisorError {
    HypervisorError::Libvirt(msg.into())
}

fn io_err(path: &Path) -> impl Fn(std::io::Error) -> HypervisorError + '_ {
    move |e| fail(format!("{}: {e}", path.display()))
}

/// `name` as a file name on any system.
fn file_safe(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let s = s.trim().trim_matches('.');
    if s.is_empty() {
        "vm".into()
    } else {
        s.to_owned()
    }
}

fn extension(format: &str) -> &str {
    match format {
        "raw" => "img",
        "vpc" => "vhd",
        f => f,
    }
}

/// Whether the image at `path` is a qcow2 that needs another file under it.
fn needs_backing_file(path: &Path) -> std::io::Result<bool> {
    let mut head = Vec::new();
    std::fs::File::open(path)?.take(16).read_to_end(&mut head)?;
    Ok(head.len() == 16 && head.starts_with(b"QFI\xfb") && head[8..16].iter().any(|&b| b != 0))
}

/// Saves the powered-off VM `name` into a new folder, named after it, in
/// `parent`. Disks virt-oxide can read itself (`local` hosts) are copied
/// where they are; others come through libvirt. If anything fails, nothing
/// is left behind.
pub fn save(
    hv: &mut dyn Hypervisor,
    local: bool,
    name: &str,
    parent: &Path,
    copier: &dyn DiskCopier,
    progress: &dyn Fn(String),
) -> Result<Saved> {
    if hv.state(name)? != PowerState::ShutOff {
        return Err(fail(format!(
            "{name} is running. Shut it down first: a running VM's disks change while they're copied."
        )));
    }
    let mut d = Domain::parse(&hv.domain_xml(name)?)
        .map_err(|e| HypervisorError::InvalidXml(e.to_string()))?;
    let disks = d.hard_disks().map_err(fail)?;
    let base = file_safe(name);
    // Never into a folder that's there already: that may be an earlier save.
    let folder = (1..)
        .map(|n| match n {
            1 => parent.join(&base),
            n => parent.join(format!("{base} ({n})")),
        })
        .find(|p| !p.exists())
        .expect("an unused name exists");
    std::fs::create_dir(&folder).map_err(io_err(&folder))?;
    let result = (|| {
        for (i, disk) in disks.iter().enumerate() {
            progress(format!("Saving {name}: disk {} of {}…", i + 1, disks.len()));
            let ext = extension(&disk.format);
            let file = match i {
                0 => format!("{base}.{ext}"),
                i => format!("{base}-disk{}.{ext}", i + 1),
            };
            let out = folder.join(&file);
            if local && std::fs::File::open(&disk.path).is_ok() {
                copier
                    .copy(Path::new(&disk.path), &disk.format, &out)
                    .map_err(io_err(&out))?;
            } else {
                let layered = || {
                    fail(format!(
                        "{} has snapshots layered on it, and virt-oxide can't read it itself to \
                         merge them. Delete {name}'s snapshots first.",
                        disk.path
                    ))
                };
                if disk.layered {
                    return Err(layered());
                }
                hv.download_volume_at(&disk.path, &out)?;
                if needs_backing_file(&out).map_err(io_err(&out))? {
                    return Err(layered());
                }
            }
            d.set_hard_disk_file(&disk.target, &file, &disk.format);
        }
        let mut fresh_uefi = false;
        if let Some((path, _)) = d.nvram_file() {
            let file = format!("{base}_VARS.fd");
            let out = folder.join(&file);
            let copied = (local && std::fs::copy(&path, &out).is_ok())
                || hv.download_volume_at(&path, &out).is_ok();
            if !copied {
                let _ = std::fs::remove_file(&out);
            }
            fresh_uefi = !copied;
            d.set_nvram_file(copied.then_some(file.as_str()));
        }
        d.make_media_optional();
        d.set_saved(true);
        let xml = folder.join(format!("{base}.xml"));
        std::fs::write(&xml, d.to_xml()).map_err(io_err(&xml))?;
        Ok(fresh_uefi)
    })();
    match result {
        Ok(fresh_uefi) => Ok(Saved { folder, fresh_uefi }),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&folder);
            Err(e)
        }
    }
}

/// `name`, or `name-2`, `name-3`… before its extension: the first that
/// isn't `taken`.
fn free_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) => (s, format!(".{e}")),
        None => (name, String::new()),
    };
    std::iter::once(name.to_owned())
        .chain((2..).map(|n| format!("{stem}-{n}{ext}")))
        .find(|n| !taken(n))
        .expect("an unused name exists")
}

/// The pool a saved VM's disks go to: `default` (started, or made, if it
/// must be), else the first that holds files.
fn pool_for_disks(hv: &mut dyn Hypervisor) -> Result<String> {
    let pools = hv.storage_pools()?;
    if !pools.iter().any(|p| p.name == "default" && p.active) {
        let files = |k: &str| matches!(k, "dir" | "fs" | "netfs");
        if let Some(p) = pools.iter().find(|p| p.active && files(&p.kind)) {
            return Ok(p.name.clone());
        }
        let home = std::env::var("HOME").unwrap_or_default();
        let dir = if hv.uri().ends_with("/session") {
            format!("{home}/.local/share/libvirt/images")
        } else {
            "/var/lib/libvirt/images".into()
        };
        hv.ensure_dir_pool("default", &dir)?;
    }
    Ok("default".into())
}

/// Opens the VM saved at `path` (its `.xml`): copies its disks into the
/// host's storage, leaving the folder as it is, and defines it. It keeps
/// its UUID and MAC addresses, unless the VM it was saved from is still
/// there: then it's a copy and gets its own. The host is this computer.
pub fn open(hv: &mut dyn Hypervisor, path: &Path, progress: &dyn Fn(String)) -> Result<Opened> {
    let text = std::fs::read_to_string(path).map_err(io_err(path))?;
    let mut d = Domain::parse(&text).map_err(|e| HypervisorError::InvalidXml(e.to_string()))?;
    let folder = path.parent().unwrap_or(Path::new("."));
    let beside = |file: &str| -> Result<String> {
        if file.is_empty() || file.contains(['/', '\\']) || file == ".." {
            return Err(fail(format!(
                "{file} isn't in the saved VM's folder, so it wasn't opened."
            )));
        }
        let p = folder.join(file);
        if !p.is_file() {
            return Err(fail(format!(
                "{file} is missing. It belongs beside {}.",
                path.display()
            )));
        }
        if needs_backing_file(&p).map_err(io_err(&p))? {
            return Err(fail(format!(
                "{file} isn't a whole disk: it needs another file under it."
            )));
        }
        Ok(p.to_string_lossy().into_owned())
    };
    let disks = d.hard_disks().map_err(fail)?;
    let sources = disks
        .iter()
        .map(|disk| beside(&disk.path))
        .collect::<Result<Vec<_>>>()?;

    let here = hv.list_domains()?;
    if d.uuid()
        .is_some_and(|u| here.iter().any(|v| v.uuid.as_deref() == Some(u)))
    {
        d.drop_identity();
    }
    // A name's dot isn't an extension.
    let old = d.name().to_owned();
    let name = std::iter::once(old.clone())
        .chain((2..).map(|n| format!("{old}-{n}")))
        .find(|n| !here.iter().any(|v| &v.name == n))
        .expect("an unused name exists");
    d.set_name(&name);
    d.set_saved(false);
    d.fit_host_files(|p| Path::new(p).exists());
    let nvram = match d.nvram_file() {
        Some((file, format)) => Some((beside(&file)?, file, format)),
        None => None,
    };

    let mut made: Vec<String> = Vec::new();
    let result = (|| {
        if !disks.is_empty() || nvram.is_some() {
            let pool = pool_for_disks(hv)?;
            let mut taken: Vec<String> = hv.volumes(&pool)?.into_iter().map(|v| v.name).collect();
            let mut put = |hv: &mut dyn Hypervisor, file: &str, src: &str, format: &str| {
                let vol = free_name(file, |n| taken.iter().any(|t| t == n));
                let path = hv.import_volume(&pool, &vol, src, format)?;
                taken.push(vol);
                made.push(path.clone());
                Ok::<_, HypervisorError>(path)
            };
            for (i, (disk, src)) in disks.iter().zip(&sources).enumerate() {
                progress(format!(
                    "Opening {name}: disk {} of {}…",
                    i + 1,
                    disks.len()
                ));
                let path = put(hv, &disk.path, src, &disk.format)?;
                d.set_hard_disk_file(&disk.target, &path, &disk.format);
            }
            if let Some((src, file, format)) = &nvram {
                let path = put(hv, file, src, format)?;
                d.set_nvram_file(Some(&path));
            }
        }
        hv.define_xml(&d.to_xml())?;
        hv.domain_xml(&name)
    })();
    match result {
        Ok(xml) => Ok(Opened { name, xml }),
        Err(e) => {
            for p in &made {
                let _ = hv.delete_volume_at(p);
            }
            Err(e)
        }
    }
}
