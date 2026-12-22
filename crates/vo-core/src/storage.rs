//! The Virtual Storage Manager's logic: which VMs use each disk image, and
//! what's safe to do to one.

use std::collections::BTreeMap;

use vo_libvirt::{PoolInfo, VolumeInfo};
use vo_model::Domain;

/// A change the Virtual Storage Manager asks the host for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StorageOp {
    Create {
        pool: String,
        name: String,
        capacity: u64,
        format: String,
    },
    Delete {
        pool: String,
        name: String,
    },
    /// Grow to `capacity` bytes.
    Expand {
        pool: String,
        name: String,
        capacity: u64,
    },
    /// Copy as `new_name` in `format` (Convert).
    Copy {
        pool: String,
        name: String,
        new_name: String,
        format: String,
    },
    /// Rewrite in place without its unused space.
    Compact {
        pool: String,
        name: String,
    },
}

impl StorageOp {
    /// The volume it acts on.
    pub fn name(&self) -> &str {
        match self {
            Self::Create { name, .. }
            | Self::Delete { name, .. }
            | Self::Expand { name, .. }
            | Self::Copy { name, .. }
            | Self::Compact { name, .. } => name,
        }
    }

    pub fn verb(&self) -> &'static str {
        match self {
            Self::Create { .. } => "create the disk",
            Self::Delete { .. } => "delete the disk",
            Self::Expand { .. } => "expand the disk",
            Self::Copy { .. } => "convert the disk",
            Self::Compact { .. } => "compact the disk",
        }
    }
}

/// A VM that reads an image file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskUser {
    pub vm: String,
    pub running: bool,
    /// A snapshot of the VM needs the file: it sits under an overlay, or
    /// a snapshot keeps it to go back to.
    pub backing: bool,
}

/// Image path → the VMs using it, in the order given.
pub fn disk_users<'a>(
    vms: impl IntoIterator<Item = (&'a str, bool, &'a Domain)>,
) -> BTreeMap<String, Vec<DiskUser>> {
    let mut out: BTreeMap<String, Vec<DiskUser>> = BTreeMap::new();
    for (vm, running, d) in vms {
        for f in d.disk_files() {
            let users = out.entry(f.path).or_default();
            if !users.iter().any(|u| u.vm == vm) {
                users.push(DiskUser {
                    vm: vm.to_owned(),
                    running,
                    backing: f.backing,
                });
            }
        }
    }
    out
}

/// Adds the files a VM's snapshots keep (memory, overlays, the disks they
/// were taken of) as used by it, under a snapshot.
pub fn add_snapshot_files(
    users: &mut BTreeMap<String, Vec<DiskUser>>,
    vm: &str,
    running: bool,
    files: &[String],
) {
    for f in files {
        let list = users.entry(f.clone()).or_default();
        if !list.iter().any(|u| u.vm == vm) {
            list.push(DiskUser {
                vm: vm.to_owned(),
                running,
                backing: true,
            });
        }
    }
}

fn check_name(name: &str, existing: &[VolumeInfo], pool: &PoolInfo) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Give the disk a name.".into());
    }
    if name.contains('/') {
        return Err("A disk name can't contain “/”.".into());
    }
    if existing.iter().any(|v| v.name == name) {
        return Err(format!(
            "There is already a disk named {name} in {}.",
            pool.name
        ));
    }
    Ok(())
}

/// A block device pool (ZFS, LVM) takes raw volumes only: QEMU would read a
/// zvol named `x.qcow2` as raw anyway, or not boot from it at all.
fn check_format(format: &str, pool: &PoolInfo) -> Result<(), String> {
    if !formats_for(&pool.kind).contains(&format) {
        return Err(format!(
            "{} holds block devices ({}), which hold a disk as raw only.",
            pool.name,
            pool_kind_label(&pool.kind)
        ));
    }
    Ok(())
}

/// "ZFS", "LVM": the storage behind a pool of libvirt type `kind`.
pub fn pool_kind_label(kind: &str) -> &str {
    match kind {
        "zfs" => "ZFS",
        "logical" => "LVM",
        "disk" => "disk partitions",
        "iscsi" | "iscsi-direct" => "iSCSI",
        "dir" => "a folder",
        other => other,
    }
}

/// Checks a new, empty disk.
pub fn check_new(
    name: &str,
    capacity: u64,
    format: &str,
    existing: &[VolumeInfo],
    pool: &PoolInfo,
) -> Result<(), String> {
    check_name(name, existing, pool)?;
    check_format(format, pool)?;
    if capacity == 0 {
        return Err("Give the disk a size.".into());
    }
    if format == "raw" && capacity > pool.available {
        return Err(format!(
            "A raw disk takes all {} at once, and {} has {} free.",
            human_bytes(capacity),
            pool.name,
            human_bytes(pool.available)
        ));
    }
    Ok(())
}

fn running_user(users: &[DiskUser]) -> Option<&DiskUser> {
    users.iter().find(|u| u.running)
}

/// Checks growing `vol` to `capacity` bytes.
pub fn check_expand(vol: &VolumeInfo, capacity: u64, users: &[DiskUser]) -> Result<(), String> {
    if capacity <= vol.capacity {
        return Err(format!(
            "Pick a size bigger than {}. Disks can grow, not shrink.",
            human_bytes(vol.capacity)
        ));
    }
    if let Some(u) = users.iter().find(|u| u.backing) {
        return Err(format!(
            "This disk is under a snapshot of {vm}, so it can't change. Delete {vm}'s snapshots first.",
            vm = u.vm
        ));
    }
    if let Some(u) = running_user(users) {
        return Err(format!("Shut down {} first: it is using this disk.", u.vm));
    }
    Ok(())
}

/// Checks compacting `vol` in place (it is copied out and back).
pub fn check_compact(vol: &VolumeInfo, pool: &PoolInfo, users: &[DiskUser]) -> Result<(), String> {
    if let Some(u) = users.iter().find(|u| u.backing) {
        return Err(format!(
            "This disk is under a snapshot of {vm}, so it can't change. Delete {vm}'s snapshots first.",
            vm = u.vm
        ));
    }
    if let Some(u) = running_user(users) {
        return Err(format!("Shut down {} first: it is using this disk.", u.vm));
    }
    if vol.allocation > pool.available {
        return Err(format!(
            "Compacting needs room for a copy ({}), and {} has {} free.",
            human_bytes(vol.allocation),
            pool.name,
            human_bytes(pool.available)
        ));
    }
    Ok(())
}

/// Checks copying `vol` to `new_name` in `format` (convert or compact).
pub fn check_copy(
    vol: &VolumeInfo,
    new_name: &str,
    format: &str,
    existing: &[VolumeInfo],
    pool: &PoolInfo,
    users: &[DiskUser],
) -> Result<(), String> {
    check_name(new_name, existing, pool)?;
    check_format(format, pool)?;
    if let Some(u) = running_user(users) {
        return Err(format!(
            "Shut down {} first: a copy of a disk in use comes out broken.",
            u.vm
        ));
    }
    let needs = if format == "raw" {
        vol.capacity
    } else {
        vol.allocation
    };
    if needs > pool.available {
        return Err(format!(
            "The copy needs {}, and {} has {} free.",
            human_bytes(needs),
            pool.name,
            human_bytes(pool.available)
        ));
    }
    Ok(())
}

/// Checks deleting `vol`.
pub fn check_delete(_vol: &VolumeInfo, users: &[DiskUser]) -> Result<(), String> {
    match users.first() {
        None => Ok(()),
        Some(u) if u.backing => Err(format!(
            "This disk is under a snapshot of {vm}. Delete {vm}'s snapshots first.",
            vm = u.vm
        )),
        Some(u) => Err(format!(
            "{vm} uses this disk. Remove it from {vm}'s settings first.",
            vm = u.vm
        )),
    }
}

/// Whether a pool of libvirt type `kind` holds block devices (ZFS zvols,
/// LVM logical volumes, partitions, LUNs) rather than image files. Their
/// volumes are raw, and attached as `<disk type='block'>`.
pub fn holds_block_devices(kind: &str) -> bool {
    matches!(
        kind,
        "logical" | "zfs" | "disk" | "iscsi" | "iscsi-direct" | "scsi" | "mpath"
    )
}

/// Whether libvirt can make new volumes in a pool of type `kind`. iSCSI,
/// SCSI and multipath pools only list the LUNs the storage already has.
pub fn makes_volumes(kind: &str) -> bool {
    !matches!(kind, "iscsi" | "iscsi-direct" | "scsi" | "mpath")
}

/// The formats a new disk in a pool of type `kind` can have, the usual
/// first: qcow2 or raw in a directory, raw only on a block device.
pub fn formats_for(kind: &str) -> &'static [&'static str] {
    if holds_block_devices(kind) {
        &["raw"]
    } else {
        &["qcow2", "raw"]
    }
}

/// A new disk's volume name in a pool of type `kind`: `vm.qcow2` or
/// `vm.img` for a file, plain `vm` for a block device (a zvol named
/// `vm.qcow2` would still be raw).
pub fn volume_name(base: &str, format: &str, kind: &str) -> String {
    if holds_block_devices(kind) {
        base.to_owned()
    } else if format == "raw" {
        format!("{base}.img")
    } else {
        format!("{base}.{format}")
    }
}

/// `win11.qcow2` as `raw` is `win11.raw`.
pub fn converted_name(name: &str, format: &str) -> String {
    let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
    format!("{stem}.{format}")
}

/// "64 GiB", "1.5 GiB", "196 KiB".
pub fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if value.fract() < 0.05 || value >= 100.0 {
        format!("{:.0} {}", value, UNITS[unit])
    } else {
        format!("{:.1} {}", value, UNITS[unit])
    }
}

/// Reads "80", "80G", "1.5 GiB", "512M", "2T"; a bare number is GiB.
pub fn parse_size(text: &str) -> Option<u64> {
    let t = text.trim().to_ascii_uppercase();
    let split = t
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(t.len());
    let (num, unit) = t.split_at(split);
    let n: f64 = num.parse().ok()?;
    let unit = unit.trim();
    let shift = match unit.trim_end_matches("IB").trim_end_matches('B') {
        "" if unit == "B" => 0,
        "" | "G" => 30,
        "K" => 10,
        "M" => 20,
        "T" => 40,
        _ => return None,
    };
    let bytes = n * (1u64 << shift) as f64;
    (bytes >= 1.0).then_some(bytes as u64)
}

/// What a Browse… button is looking for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowseKind {
    /// An installer or CD image, or a floppy image.
    Iso,
    /// A disk image (qcow2, raw…).
    Disk,
}

fn is_iso(v: &VolumeInfo) -> bool {
    v.format == "iso"
        || v.name.to_ascii_lowercase().ends_with(".iso")
        || crate::new_vm::is_floppy_image(&v.name, false)
}

/// The volumes a Browse… button offers, by name.
pub fn browsable(volumes: &[VolumeInfo], kind: BrowseKind) -> Vec<VolumeInfo> {
    let mut out: Vec<VolumeInfo> = volumes
        .iter()
        .filter(|v| match kind {
            BrowseKind::Iso => is_iso(v),
            BrowseKind::Disk => !is_iso(v),
        })
        .cloned()
        .collect();
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}
