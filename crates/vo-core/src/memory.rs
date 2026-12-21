//! How much memory a VM gets, as typed: "4096", "4 GiB", "1.5G", "8GB",
//! "2 TiB". Sizes are binary whatever the unit's spelling, as VMware and
//! every RAM stick label mean them ("8 GB" of RAM is 8 GiB). A bare number
//! is MiB, as in VMware's memory field.

use std::fmt;

const MIB: u64 = 1024;
const GIB: u64 = 1024 * MIB;
const TIB: u64 = 1024 * GIB;

/// The least a VM can be given: below this no installer of anything
/// current boots.
pub const MIN_MEMORY_KIB: u64 = 256 * MIB;
/// The most: past what QEMU can give an x86 guest (and any host has).
pub const MAX_MEMORY_KIB: u64 = 16 * TIB;

/// Why typed text isn't an amount of memory a VM can have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemoryError {
    Empty,
    /// No number where one should be ("lots", "-2 GiB", "GiB").
    NotANumber,
    /// A unit this doesn't know ("4 GHz").
    UnknownUnit(String),
    /// Below [`MIN_MEMORY_KIB`]. `bare` is set when the text had no unit,
    /// so "8" can be offered back as "8 GiB".
    TooSmall {
        kib: u64,
        bare: Option<String>,
    },
    /// Above [`MAX_MEMORY_KIB`].
    TooBig,
}

impl fmt::Display for MemoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "Type an amount, like 4 GiB or 4096 MiB."),
            Self::NotANumber => write!(f, "That isn't an amount. Type one like 4 GiB or 4096 MiB."),
            Self::UnknownUnit(u) => {
                write!(
                    f,
                    "\"{u}\" isn't a unit of memory. Use MiB, GiB or TiB (MB, GB and TB work too)."
                )
            }
            Self::TooSmall { kib, bare } => {
                write!(
                    f,
                    "{} is less than the {} a VM needs at least.",
                    memory_text(*kib),
                    memory_text(MIN_MEMORY_KIB)
                )?;
                if let Some(n) = bare {
                    write!(f, " Did you mean {n} GiB? A number on its own is MiB.")?;
                }
                Ok(())
            }
            Self::TooBig => write!(
                f,
                "More than the {} a VM can have.",
                memory_text(MAX_MEMORY_KIB)
            ),
        }
    }
}

impl std::error::Error for MemoryError {}

/// Reads typed memory as KiB, rounded to a whole MiB.
pub fn parse_memory(text: &str) -> Result<u64, MemoryError> {
    let t = text.trim();
    if t.is_empty() {
        return Err(MemoryError::Empty);
    }
    let split = t
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ','))
        .unwrap_or(t.len());
    let (num, unit) = t.split_at(split);
    // "1,5" is how half of Europe writes 1.5; thousands separators are
    // rare in a memory field, and "4,096" read as 4.096 would be wrong, so
    // a comma followed by exactly three digits is taken as one.
    let num = match num.split_once(',') {
        Some((a, b)) if b.len() == 3 && !b.contains([',', '.']) => format!("{a}{b}"),
        Some((a, b)) if !b.contains(',') => format!("{a}.{b}"),
        Some(_) => return Err(MemoryError::NotANumber),
        None => num.to_owned(),
    };
    if num.is_empty() || num == "." {
        return Err(MemoryError::NotANumber);
    }
    let n: f64 = num.parse().map_err(|_| MemoryError::NotANumber)?;
    let unit = unit.trim();
    let bytes_per = match unit.to_ascii_lowercase().as_str() {
        "" | "m" | "mb" | "mib" | "meg" | "megs" => 1u64 << 20,
        "g" | "gb" | "gib" | "gig" | "gigs" => 1 << 30,
        "t" | "tb" | "tib" => 1 << 40,
        "k" | "kb" | "kib" => 1 << 10,
        "b" | "bytes" => 1,
        _ => return Err(MemoryError::UnknownUnit(unit.to_owned())),
    };
    let bytes = n * bytes_per as f64;
    if bytes > (MAX_MEMORY_KIB * 1024) as f64 {
        return Err(MemoryError::TooBig);
    }
    let kib = ((bytes / (1u64 << 20) as f64).round() as u64) * MIB;
    if kib < MIN_MEMORY_KIB {
        let bare = (unit.is_empty() && n >= 1.0 && n * 1024.0 <= (MAX_MEMORY_KIB / MIB) as f64)
            .then(|| num.clone());
        return Err(MemoryError::TooSmall { kib, bare });
    }
    Ok(kib)
}

/// What the memory field shows: "4 GiB" when it is whole GiB, else
/// "1536 MiB", so reading it back gives the same amount.
pub fn memory_text(kib: u64) -> String {
    if kib >= TIB && kib.is_multiple_of(TIB) {
        format!("{} TiB", kib / TIB)
    } else if kib >= GIB && kib.is_multiple_of(GIB) {
        format!("{} GiB", kib / GIB)
    } else {
        format!("{} MiB", kib / MIB)
    }
}

/// A caution about an amount the VM can have but perhaps shouldn't, given
/// the host's memory (KiB) when it is known.
pub fn memory_warning(kib: u64, host_kib: Option<u64>) -> Option<String> {
    let host = host_kib.filter(|&h| h > 0)?;
    let host_text = crate::summary::format_kib(host);
    if kib > host {
        Some(format!(
            "More than this host's {host_text} of memory. The VM may fail to start, or the host will swap once the guest uses it."
        ))
    } else if kib > host / 4 * 3 {
        Some(format!(
            "Leaves under a quarter of this host's {host_text} for the host and its other VMs."
        ))
    } else {
        None
    }
}
