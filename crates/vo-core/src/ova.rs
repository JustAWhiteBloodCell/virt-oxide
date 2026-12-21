//! OVF packages: an `.ova` (a tar holding an `.ovf` descriptor, a manifest
//! and the disk images) or an `.ovf` with its files beside it. The
//! descriptor is read straight away; the disks are unpacked only when the
//! VM is created, since they're big. Both are checked against the
//! package's manifest (`.mf`) when it has one, and disks the exporter
//! gzipped are uncompressed on the way.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

/// What's in an `.ova` or beside an `.ovf`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OvaPackage {
    /// The `.ovf` descriptor's text.
    pub ovf: String,
    /// Disk image members (`.vmdk`, `.vhd`, `.img`, `.qcow2`), in order.
    pub disks: Vec<String>,
    /// The disks the descriptor names, as [`Unpack::files`] wants them.
    pub files: Vec<String>,
    /// Of `files`, the ones stored gzipped.
    pub gzipped: Vec<String>,
}

const DISK_EXTENSIONS: &[&str] = &["vmdk", "vhd", "vhdx", "img", "qcow2", "raw"];

fn bad(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

/// A manifest: file name → (algorithm, lowercase hex digest).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Manifest(pub BTreeMap<String, (Algorithm, String)>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Algorithm {
    Sha1,
    Sha256,
    Sha512,
}

impl Algorithm {
    fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_uppercase().as_str() {
            "SHA1" => Some(Self::Sha1),
            "SHA256" => Some(Self::Sha256),
            "SHA512" => Some(Self::Sha512),
            _ => None,
        }
    }

    fn hex_len(self) -> usize {
        match self {
            Self::Sha1 => 40,
            Self::Sha256 => 64,
            Self::Sha512 => 128,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Sha1 => "SHA1",
            Self::Sha256 => "SHA256",
            Self::Sha512 => "SHA512",
        }
    }
}

impl Manifest {
    /// Reads `SHA256(file)= hex` lines (VMware writes no spaces around
    /// the name, VirtualBox does). Lines it can't read are skipped.
    pub fn parse(text: &str) -> Self {
        let mut out = BTreeMap::new();
        for line in text.lines() {
            let Some((algo, rest)) = line.split_once('(') else {
                continue;
            };
            let Some((name, digest)) = rest.rsplit_once(')') else {
                continue;
            };
            let Some(digest) = digest.trim().strip_prefix('=') else {
                continue;
            };
            let digest = digest.trim();
            // A line whose digest isn't one (wrong length, not hex) is
            // skipped like any other line that can't be read.
            if let Some(a) = Algorithm::parse(algo)
                && digest.len() == a.hex_len()
                && digest.bytes().all(|b| b.is_ascii_hexdigit())
            {
                out.insert(
                    name.trim().to_owned(),
                    (a, digest.trim().to_ascii_lowercase()),
                );
            }
        }
        Self(out)
    }

    /// The manifest's text, one `SHA256(name)= hex` line per file.
    pub fn to_text(&self) -> String {
        self.0
            .iter()
            .map(|(name, (a, hex))| format!("{}({name})= {hex}\n", a.name()))
            .collect()
    }

    fn check(&self, name: &str, h: &Hashes) -> io::Result<()> {
        let Some((algo, want)) = self.0.get(name) else {
            return Ok(());
        };
        match h.hex(*algo) {
            Some(got) if &got == want => Ok(()),
            Some(_) => Err(bad(format!(
                "{name} doesn't match the package's manifest: the file is damaged or was changed"
            ))),
            None => Ok(()),
        }
    }
}

/// Digests of one file, for the algorithms asked for.
#[derive(Default)]
pub struct Hashes {
    sha1: Option<sha1::Sha1>,
    sha256: Option<sha2::Sha256>,
    sha512: Option<sha2::Sha512>,
}

impl Hashes {
    /// `None` hashes with every algorithm, for a manifest not read yet.
    fn new(algo: Option<Algorithm>) -> Self {
        use sha1::Digest as _;
        use sha2::Digest as _;
        let want = |a| algo.is_none_or(|x| x == a);
        Self {
            sha1: want(Algorithm::Sha1).then(sha1::Sha1::new),
            sha256: want(Algorithm::Sha256).then(sha2::Sha256::new),
            sha512: want(Algorithm::Sha512).then(sha2::Sha512::new),
        }
    }

    fn update(&mut self, data: &[u8]) {
        use sha1::Digest as _;
        use sha2::Digest as _;
        if let Some(h) = &mut self.sha1 {
            h.update(data);
        }
        if let Some(h) = &mut self.sha256 {
            h.update(data);
        }
        if let Some(h) = &mut self.sha512 {
            h.update(data);
        }
    }

    fn hex(&self, algo: Algorithm) -> Option<String> {
        use sha1::Digest as _;
        use sha2::Digest as _;
        let bytes: Vec<u8> = match algo {
            Algorithm::Sha1 => self.sha1.clone()?.finalize().to_vec(),
            Algorithm::Sha256 => self.sha256.clone()?.finalize().to_vec(),
            Algorithm::Sha512 => self.sha512.clone()?.finalize().to_vec(),
        };
        Some(bytes.iter().map(|b| format!("{b:02x}")).collect())
    }
}

/// The SHA-256 of a file, as lowercase hex.
pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut h = Hashes::new(Some(Algorithm::Sha256));
    io::copy(
        &mut HashingReader {
            inner: File::open(path)?,
            hashes: &mut h,
        },
        &mut io::sink(),
    )?;
    Ok(h.hex(Algorithm::Sha256).expect("asked for"))
}

struct HashingReader<'a, R> {
    inner: R,
    hashes: &'a mut Hashes,
}

impl<R: Read> Read for HashingReader<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.hashes.update(&buf[..n]);
        Ok(n)
    }
}

/// The descriptor's disk files: (href, gzipped), in the order its disks
/// are listed.
fn disk_refs(ovf: &str) -> io::Result<Vec<(String, bool)>> {
    use xmltree::{Element, XMLNode};
    let root = Element::parse(ovf.as_bytes()).map_err(|_| bad("the .ovf descriptor isn't XML"))?;
    fn kids<'a>(e: &'a Element, name: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
        e.children
            .iter()
            .filter_map(XMLNode::as_element)
            .filter(move |c| c.name == name)
    }
    let mut files = BTreeMap::new();
    for r in kids(&root, "References") {
        for f in kids(r, "File") {
            let (Some(id), Some(href)) = (f.attributes.get("id"), f.attributes.get("href")) else {
                continue;
            };
            if f.attributes.contains_key("chunkSize") {
                return Err(bad(format!(
                    "{href} is split into chunks, which virt-oxide can't import yet"
                )));
            }
            let gz = f.attributes.get("compression").is_some_and(|c| c == "gzip");
            files.insert(id.clone(), (href.clone(), gz));
        }
    }
    let mut out = Vec::new();
    for s in kids(&root, "DiskSection") {
        for d in kids(s, "Disk") {
            if let Some(f) = d.attributes.get("fileRef").and_then(|r| files.get(r))
                && !out.contains(f)
            {
                out.push(f.clone());
            }
        }
    }
    Ok(out)
}

fn package(
    ovf: String,
    disks: Vec<String>,
    manifest: Option<&Manifest>,
    name: &str,
) -> io::Result<OvaPackage> {
    if let Some(m) = manifest {
        let mut h = Hashes::new(None);
        h.update(ovf.as_bytes());
        m.check(name, &h)?;
    }
    let refs = disk_refs(&ovf)?;
    Ok(OvaPackage {
        disks,
        files: refs.iter().map(|(f, _)| f.clone()).collect(),
        gzipped: refs
            .iter()
            .filter(|(_, gz)| *gz)
            .map(|(f, _)| f.clone())
            .collect(),
        ovf,
    })
}

/// Reads the descriptor and lists the disks, without unpacking anything.
/// An `.ovf` is read with the files beside it.
pub fn read(path: &Path) -> io::Result<OvaPackage> {
    if is_ovf(path) {
        return read_folder(path);
    }
    let mut archive = tar::Archive::new(File::open(path)?);
    let mut ovf = None;
    let mut manifest = None;
    let mut disks = Vec::new();
    for entry in archive.entries_with_seek()? {
        let mut entry = entry?;
        let name = entry.path()?.to_string_lossy().into_owned();
        let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        if ext == "ovf" && ovf.is_none() {
            let mut text = String::new();
            entry.read_to_string(&mut text)?;
            ovf = Some((name, text));
        } else if ext == "mf" && manifest.is_none() {
            let mut text = String::new();
            entry.read_to_string(&mut text)?;
            manifest = Some(Manifest::parse(&text));
        } else if DISK_EXTENSIONS.contains(&ext.as_str()) {
            disks.push(name);
        }
    }
    let (name, ovf) = ovf.ok_or_else(|| bad("no .ovf descriptor in this package"))?;
    package(ovf, disks, manifest.as_ref(), &name)
}

fn is_ovf(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ovf"))
}

fn read_folder(path: &Path) -> io::Result<OvaPackage> {
    let ovf = std::fs::read_to_string(path)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let manifest = std::fs::read_to_string(path.with_extension("mf"))
        .ok()
        .map(|t| Manifest::parse(&t));
    let dir = path.parent().unwrap_or(Path::new("."));
    let disks = disk_refs(&ovf)?
        .into_iter()
        .map(|(f, _)| f)
        .filter(|f| dir.join(f).is_file())
        .collect();
    package(ovf, disks, manifest.as_ref(), &name)
}

fn check_names(files: &[String]) -> io::Result<()> {
    for f in files {
        let p = Path::new(f);
        if f.is_empty() || p.components().any(|c| !matches!(c, Component::Normal(_))) {
            return Err(bad(format!(
                "refusing to unpack {f}: it points outside the folder"
            )));
        }
    }
    Ok(())
}

/// Copies one member to `target`, uncompressing it if `gz`, and returns its
/// digests as stored in the package.
fn copy_member(
    from: impl Read,
    target: &Path,
    gz: bool,
    algo: Option<Algorithm>,
) -> io::Result<Hashes> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut hashes = Hashes::new(algo);
    let mut out = File::create(target)?;
    {
        let mut reader = HashingReader {
            inner: from,
            hashes: &mut hashes,
        };
        if gz {
            io::copy(&mut flate2::read::GzDecoder::new(&mut reader), &mut out)?;
            // The digest covers the whole member, trailing bytes included.
            io::copy(&mut reader, &mut io::sink())?;
        } else {
            io::copy(&mut reader, &mut out)?;
        }
    }
    out.flush()?;
    Ok(hashes)
}

/// Unpacks the members named in `files` into `dest` (made if needed),
/// uncompressing those in `gzipped`, and checks each against the
/// package's manifest. Names that would land outside `dest` are refused.
pub fn unpack_files(
    path: &Path,
    files: &[String],
    gzipped: &[String],
    dest: &Path,
) -> io::Result<()> {
    check_names(files)?;
    std::fs::create_dir_all(dest)?;
    if is_ovf(path) {
        let dir = path.parent().unwrap_or(Path::new("."));
        let manifest = std::fs::read_to_string(path.with_extension("mf"))
            .ok()
            .map(|t| Manifest::parse(&t))
            .unwrap_or_default();
        for f in files {
            let algo = manifest.0.get(f).map(|(a, _)| *a);
            let src = File::open(dir.join(f))
                .map_err(|e| io::Error::new(e.kind(), format!("{f}: {e}")))?;
            let h = copy_member(src, &dest.join(f), gzipped.contains(f), algo)?;
            manifest.check(f, &h)?;
        }
        return Ok(());
    }
    let mut archive = tar::Archive::new(File::open(path)?);
    let mut manifest: Option<Manifest> = None;
    let mut done: Vec<(String, Hashes)> = Vec::new();
    for entry in archive.entries_with_seek()? {
        let mut entry = entry?;
        let name = entry.path()?.to_string_lossy().into_owned();
        if manifest.is_none() && name.to_ascii_lowercase().ends_with(".mf") {
            let mut text = String::new();
            entry.read_to_string(&mut text)?;
            manifest = Some(Manifest::parse(&text));
            continue;
        }
        if files.contains(&name) && !done.iter().any(|(n, _)| *n == name) {
            let algo = match &manifest {
                Some(m) => m.0.get(&name).map(|(a, _)| *a),
                None => None,
            };
            let h = copy_member(&mut entry, &dest.join(&name), gzipped.contains(&name), algo)?;
            done.push((name, h));
        }
    }
    if let Some(missing) = files.iter().find(|f| !done.iter().any(|(n, _)| n == *f)) {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("{missing} is not in the package"),
        ));
    }
    if let Some(m) = &manifest {
        for (name, h) in &done {
            m.check(name, h)?;
        }
    }
    Ok(())
}

/// Unpacks the members named in `files` into `dest` (see
/// [`unpack_files`]); none of them compressed.
pub fn unpack(path: &Path, files: &[String], dest: &Path) -> io::Result<()> {
    unpack_files(path, files, &[], dest)
}

/// Disks to unpack from an `.ova` (or copy from beside an `.ovf`) before
/// its VM is created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unpack {
    /// The `.ova` or `.ovf`.
    pub ova: String,
    pub files: Vec<String>,
    /// Of `files`, those stored gzipped.
    pub gzipped: Vec<String>,
    /// Where they go; removed once the VM's disks are in the pool.
    pub dest: String,
}

impl Unpack {
    pub fn run(&self) -> io::Result<()> {
        let r = unpack_files(
            Path::new(&self.ova),
            &self.files,
            &self.gzipped,
            Path::new(&self.dest),
        );
        if r.is_err() {
            let _ = std::fs::remove_dir_all(&self.dest);
        }
        r
    }
}

/// Where an `.ova`'s disks are unpacked: the user's cache folder.
pub fn unpack_dir(ova: &Path) -> String {
    let stem = ova
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "package".into());
    cache_dir()
        .join("virt-oxide")
        .join("ova")
        .join(stem)
        .to_string_lossy()
        .into_owned()
}

fn cache_dir() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir)
}

/// Writes an `.ova`: the descriptor first, then the manifest, then the
/// disks, as the OVF spec and VMware's ovftool order them. `members` are
/// (name in the package, file on disk). Written beside `dest` and moved
/// into place once whole.
pub fn write_ova(dest: &Path, members: &[(String, PathBuf)]) -> io::Result<()> {
    let partial = dest.with_extension("ova.partial");
    let result = (|| {
        let mut b = tar::Builder::new(io::BufWriter::new(File::create(&partial)?));
        b.mode(tar::HeaderMode::Deterministic);
        for (name, file) in members {
            let mut f = File::open(file)?;
            let mut h = tar::Header::new_ustar();
            h.set_size(f.metadata()?.len());
            h.set_mode(0o644);
            h.set_cksum();
            b.append_data(&mut h, name, &mut f)?;
        }
        b.into_inner()?.flush()?;
        std::fs::rename(&partial, dest)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    result
}
