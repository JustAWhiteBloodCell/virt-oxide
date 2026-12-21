//! Whether QEMU can reach an image on this computer. Under qemu:///system
//! QEMU runs as its own user (`qemu` on Fedora, `libvirt-qemu` on Debian),
//! which can't pass through a private home folder. virt-manager checks
//! this when an image is picked and offers to let that user through
//! (search permission only, with an ACL); virt-oxide does the same, and
//! can copy the image into a storage pool instead.

#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A user account, with the groups it's in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub name: String,
    pub uid: u32,
    pub gids: Vec<u32>,
}

/// The account QEMU runs as under qemu:///system, from this computer's
/// user database.
pub fn emulator_account() -> Option<Account> {
    let passwd = std::fs::read_to_string("/etc/passwd").ok()?;
    let group = std::fs::read_to_string("/etc/group").unwrap_or_default();
    ["qemu", "libvirt-qemu"]
        .into_iter()
        .find_map(|name| account(&passwd, &group, name))
}

fn account(passwd: &str, group: &str, name: &str) -> Option<Account> {
    let fields: Vec<&str> = passwd
        .lines()
        .find(|l| l.split(':').next() == Some(name))?
        .split(':')
        .collect();
    let uid = fields.get(2)?.parse().ok()?;
    let primary: u32 = fields.get(3)?.parse().ok()?;
    let mut gids = vec![primary];
    for l in group.lines() {
        let f: Vec<&str> = l.split(':').collect();
        if f.len() >= 4
            && f[3].split(',').any(|m| m == name)
            && let Ok(g) = f[2].parse::<u32>()
            && !gids.contains(&g)
        {
            gids.push(g);
        }
    }
    Some(Account {
        name: name.to_owned(),
        uid,
        gids,
    })
}

/// Whether `who` may pass through a directory with permission bits `mode`
/// owned by `uid`:`gid`, given its ACL as `getfacl` prints it.
pub fn searchable(mode: u32, uid: u32, gid: u32, acl: Option<&str>, who: &Account) -> bool {
    if who.uid == 0 {
        return true;
    }
    if uid == who.uid {
        return mode & 0o100 != 0;
    }
    if let Some(acl) = acl {
        let mut entry = None;
        let mut mask = None;
        for line in acl.lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            let f: Vec<&str> = line.split(':').collect();
            if f.len() != 3 {
                continue;
            }
            let x = f[2].contains('x');
            match (f[0], f[1]) {
                ("user", q) if q == who.name || q == who.uid.to_string() => entry = Some(x),
                ("mask", "") => mask = Some(x),
                _ => {}
            }
        }
        if let Some(x) = entry {
            return x && mask.unwrap_or(true);
        }
    }
    if who.gids.contains(&gid) {
        return mode & 0o010 != 0;
    }
    mode & 0o001 != 0
}

/// The directories above `path` that `who` can't pass through, outermost
/// first. (Only UNIX permissions can block QEMU; elsewhere, none.)
#[cfg(not(unix))]
pub fn blocked_dirs(_path: &Path, _who: &Account) -> Vec<PathBuf> {
    Vec::new()
}

/// The directories above `path` that `who` can't pass through, outermost
/// first.
#[cfg(unix)]
pub fn blocked_dirs(path: &Path, who: &Account) -> Vec<PathBuf> {
    let mut dirs: Vec<&Path> = path.ancestors().skip(1).collect();
    dirs.reverse();
    dirs.into_iter()
        .filter(|d| !d.as_os_str().is_empty())
        .filter(|d| {
            let Ok(m) = std::fs::metadata(d) else {
                return false;
            };
            let acl = if m.mode() & 0o001 == 0 || m.uid() != who.uid {
                getfacl(d)
            } else {
                None
            };
            !searchable(m.mode(), m.uid(), m.gid(), acl.as_deref(), who)
        })
        .map(Path::to_path_buf)
        .collect()
}

#[cfg(unix)]
fn getfacl(dir: &Path) -> Option<String> {
    let out = Command::new("getfacl")
        .args(["--omit-header", "--absolute-names", "-n"])
        .arg(dir)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Lets `who` pass through `dirs` (and only that: no listing, no reading),
/// as virt-manager's fix does.
pub fn grant_search(dirs: &[PathBuf], who: &Account) -> Result<(), String> {
    for d in dirs {
        let out = Command::new("setfacl")
            .arg("-m")
            .arg(format!("u:{}:x", who.uid))
            .arg(d)
            .output()
            .map_err(|e| format!("Could not run setfacl: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "Could not change {}: {}",
                d.display(),
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
    }
    Ok(())
}

/// The file in a "Permission denied" error from QEMU or libvirt.
pub fn denied_path(error: &str) -> Option<PathBuf> {
    if !error.contains("Permission denied") {
        return None;
    }
    let re = regex::Regex::new(
        r"(?:Could not open|Cannot access storage file|cannot open file) '([^']+)'[^']*?Permission denied",
    )
    .expect("valid regex");
    re.captures(error).map(|c| PathBuf::from(&c[1]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts_come_from_passwd_and_group() {
        let passwd = "root:x:0:0::/root:/bin/bash\nqemu:x:107:107:qemu user:/:/sbin/nologin\n";
        let group = "kvm:x:36:qemu\nqemu:x:107:\nvideo:x:39:will,qemu\n";
        assert_eq!(
            account(passwd, group, "qemu"),
            Some(Account {
                name: "qemu".into(),
                uid: 107,
                gids: vec![107, 36, 39]
            })
        );
        assert_eq!(account(passwd, group, "libvirt-qemu"), None);
    }
}
