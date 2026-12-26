//! Setting a host up for 3D (virgl and Venus). Out of the box most
//! distributions can't run Venus under libvirt at all:
//!
//! - QEMU's OpenGL display devices (`virtio-vga-gl`, `virtio-gpu-gl-pci`)
//!   are a separate package. Without them libvirt quietly gives a 3D VM a
//!   2D `virtio-vga`, which then refuses `venus`.
//! - Venus runs in virglrenderer's render server, a process QEMU starts.
//!   libvirt's seccomp sandbox forbids that (`spawn=deny`, and
//!   `elevateprivileges=deny` for the `setpgid` it makes). The host's
//!   sandbox stays on: Venus VMs run QEMU through a wrapper setup installs
//!   ([`qemu_wrapper`]), which turns those two rules to `allow` for
//!   VMs whose XML asks for it (`vo_model::SANDBOX_SPAWN_ENV`). SELinux
//!   (`setpgid` for `svirt_t`) and AppArmor (the render server, Vulkan
//!   drivers and `/dev/dri`) block it too, and need telling the wrapper is
//!   QEMU.
//! - The emulator's user needs the GPU's render node, which some
//!   distributions give only to the `render` group.
//!
//! [`PROBE_SCRIPT`] reads what a host has (here, or over the connection's
//! ssh), [`steps`] says what is missing and [`fix_script`] puts it right as
//! root. The fix script ends by probing again, so what it did is read back.

use std::fmt::Write as _;

/// Where the fix script's own probe starts in its output.
pub const PROBE_MARK: &str = "--- virt-oxide probe";

/// A shell function: prints `venus=1` if `$QEMU`'s OpenGL display has the
/// `venus` property. Some builds can't list a GL device's properties
/// (`-device virtio-vga-gl,help` fails to load the module without a
/// display: "undefined symbol: qemu_egl_display"), so then the module
/// itself is searched for the property's name.
macro_rules! venus_check {
    () => {
        r#"venus_check() {
  for d in virtio-vga-gl virtio-gpu-gl-pci; do
    h=$("$QEMU" -device "$d,help" 2>&1)
    case "$h" in *venus=*) echo "venus=1"; return;; esac
    m=$(echo "$h" | sed -n 's/.*failed to open module: \([^:]*\.so\):.*/\1/p')
    if [ -n "$m" ] && grep -aq venus "$m"; then echo "venus=1"; return; fi
  done
}
"#
    };
}

/// A shell function: prints `wrapper=1` if virt-oxide's wrapper for
/// `$QEMU` is installed (under `$R`), and is this version of it.
macro_rules! wrapper_check {
    () => {
        r#"wrapper_check() {
  w="${R:-}/usr/local/libexec/virt-oxide$QEMU"
  if [ -x "$w" ] && grep -qs '^# virt-oxide qemu wrapper 2$' "$w"; then echo "wrapper=1"; fi
}
"#
    };
}

/// Prints what Venus needs on this host, a `key=value` a line. Reads files
/// under `$ROOT` (empty: `/`) so tests can give it a made-up host, and
/// asks `$QEMU` (the emulator libvirt uses) which devices it has.
pub const PROBE_SCRIPT: &str = concat!(
    r#"# virt-oxide: what 3D (virgl, Venus) needs on this host.
R="${ROOT:-}"
"#,
    venus_check!(),
    wrapper_check!(),
    r#"
osf() { sed -n "s/^$1=//p" "$R/etc/os-release" 2>/dev/null | head -n 1 | tr -d "\"'"; }
echo "os=$(osf ID)"
echo "os_like=$(osf ID_LIKE)"
echo "uid=$(id -u)"
if [ -n "${QEMU:-}" ] && command -v "$QEMU" >/dev/null 2>&1; then
  echo "qemu=$QEMU"
  "$QEMU" -device help 2>/dev/null | sed -n 's/^name "\(virtio-[a-z-]*-gl\(-[a-z]*\)\{0,1\}\)", bus PCI.*/device=\1/p'
  venus_check
  wrapper_check
fi
conf="$R/etc/libvirt/qemu.conf"
conf_user=
if [ -r "$conf" ]; then
  echo "seccomp=$(sed -n 's/^[[:space:]]*seccomp_sandbox[[:space:]]*=[[:space:]]*\(-\{0,1\}[0-9]*\).*/\1/p' "$conf" | tail -n 1)"
  conf_user=$(sed -n 's/^[[:space:]]*user[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' "$conf" | tail -n 1)
fi
for u in "$conf_user" qemu libvirt-qemu; do
  [ -n "$u" ] || continue
  line=$(grep "^$u:" "$R/etc/passwd" 2>/dev/null | head -n 1)
  [ -n "$line" ] || continue
  echo "user=$u"
  gid=$(echo "$line" | cut -d: -f4)
  awk -F: -v u="$u" -v g="$gid" '{ if ($3 == g) print "group=" $1; n = split($4, m, ","); for (i = 1; i <= n; i++) if (m[i] == u) print "group=" $1 }' "$R/etc/group" 2>/dev/null
  break
done
for n in "$R"/dev/dri/renderD*; do
  [ -e "$n" ] || continue
  b=${n##*/}
  echo "render=${n#"$R"} $(stat -L -c '%a %G' "$n" 2>/dev/null || stat -L -f '%Lp %Sg' "$n") $(cat "$R/sys/class/drm/$b/device/vendor" 2>/dev/null)"
done
for p in "$R"/usr/libexec/virgl_render_server "$R"/usr/local/libexec/virgl_render_server \
  "$R"/usr/lib/virgl_render_server "$R"/usr/lib64/virgl_render_server \
  "$R"/usr/lib/*/virgl_render_server "$R"/usr/lib/*/*/virgl_render_server "$R"/usr/libexec/*/virgl_render_server; do
  [ -x "$p" ] && echo "render_server=${p#"$R"}"
done
for d in "$R"/usr/share/vulkan/icd.d "$R"/etc/vulkan/icd.d "$R"/usr/local/share/vulkan/icd.d; do
  for f in "$d"/*.json; do [ -e "$f" ] && echo "vulkan=${f##*/}"; done
done
if [ -r "$R/sys/fs/selinux/enforce" ]; then
  echo "selinux=$(cat "$R/sys/fs/selinux/enforce")"
  if [ -z "$R" ] && [ "$(id -u)" = 0 ] && command -v semodule >/dev/null 2>&1; then
    if semodule -l 2>/dev/null | grep -q '^virt_oxide_qemu'; then echo "se_module=1"; else echo "se_module=0"; fi
  fi
fi
a="$R/etc/apparmor.d/abstractions/libvirt-qemu"
if [ "$(cat "$R/sys/module/apparmor/parameters/enabled" 2>/dev/null)" = Y ] && [ -r "$a" ]; then
  echo "apparmor=1"
  if grep -q 'abstractions/libvirt-qemu\.d' "$a"; then
    echo "aa_file=/etc/apparmor.d/abstractions/libvirt-qemu.d/virt-oxide-venus"
  elif grep -q 'local/abstractions/libvirt-qemu' "$a"; then
    echo "aa_file=/etc/apparmor.d/local/abstractions/libvirt-qemu"
  fi
  ours=0
  for f in "$R"/etc/apparmor.d/abstractions/libvirt-qemu.d/virt-oxide-venus "$R"/etc/apparmor.d/local/abstractions/libvirt-qemu; do
    if grep -qs '^# virt-oxide venus 2$' "$f"; then ours=1; fi
  done
  # libvirt's own profile has to run the wrapper too.
  for d in usr.sbin.libvirtd usr.sbin.virtqemud; do
    if grep -qs "local/$d" "$R/etc/apparmor.d/$d" && ! grep -qs '^# virt-oxide qemu wrapper 1$' "$R/etc/apparmor.d/local/$d"; then ours=0; fi
  done
  if [ "$ours" = 1 ]; then echo "aa_ours=1"; fi
fi
exit 0
"#
);

/// Prints `venus=1` if `$QEMU`'s 3D display takes `venus`, and
/// `wrapper=1` if virt-oxide's wrapper for it is installed.
pub const VENUS_CHECK: &str = concat!(
    venus_check!(),
    wrapper_check!(),
    "venus_check\nwrapper_check\n"
);

/// The wrapper's version. Raise it with any change to the wrapper (and in
/// `wrapper_check!`'s pattern): hosts with an older one are then told to
/// run setup again, which overwrites it. A test holds the two together.
pub const WRAPPER_VERSION: u32 = 2;

/// The wrapper's second line, which says it is ours and which version.
const WRAPPER_MARK: &str = "# virt-oxide qemu wrapper 2";

/// The wrapper after its first lines (which set `real`, the QEMU it runs).
const WRAPPER_BODY: &str = r#"# Runs QEMU for libvirt, with the arguments libvirt gave, except for VMs
# whose XML asks (virt-oxide sets it for Venus VMs):
#   <qemu:env name='VIRT_OXIDE_SANDBOX_SPAWN' value='allow'/>
# For those, libvirt's own -sandbox lets QEMU start virglrenderer's render
# server, which it forks, puts in a process group of its own (setpgid,
# which QEMU's sandbox counts among elevateprivileges) and execs:
# spawn=deny and elevateprivileges=deny become =allow. Every other rule of
# libvirt's sandbox stays, and the host's setting is not changed.
if [ "${VIRT_OXIDE_SANDBOX_SPAWN:-}" = allow ]; then
  n=$#
  next=0
  for a in "$@"; do
    if [ "$next" = 1 ]; then
      for r in spawn elevateprivileges; do
        case $a in
          *"$r=deny"*) a="${a%%"$r=deny"*}$r=allow${a#*"$r=deny"}" ;;
        esac
      done
    fi
    next=0
    if [ "$a" = -sandbox ]; then next=1; fi
    set -- "$@" "$a"
  done
  shift "$n"
fi
unset VIRT_OXIDE_SANDBOX_SPAWN
exec "$real" "$@"
"#;

/// virt-oxide's wrapper for the QEMU at `real`, as setup installs it at
/// `vo_model::QEMU_WRAPPER_DIR` followed by `real`.
pub fn qemu_wrapper(real: &str) -> String {
    format!(
        "#!/bin/sh\n{WRAPPER_MARK}\nreal={}\n{WRAPPER_BODY}",
        quote(real)
    )
}

/// Installs the wrapper for `qemu` (libvirt's emulator) and for the other
/// QEMUs in the usual places, so a VM set to another one finds its wrapper
/// too.
fn wrapper_fix(qemu: Option<&str>) -> String {
    let dir = vo_model::QEMU_WRAPPER_DIR;
    let mut out = format!(
        r#"vo_wrap() {{
  case $1 in *"'"*) return 0 ;; esac
  w="${{ROOT:-}}{dir}$1"
  mkdir -p "${{w%/*}}"
  {{ printf '#!/bin/sh\n%s\nreal=%s\n' '{WRAPPER_MARK}' "'$1'"; cat <<'VO_WRAPPER'
{WRAPPER_BODY}VO_WRAPPER
  }} > "$w.new"
  chmod 755 "$w.new"
  mv -f "$w.new" "$w"
}}
"#
    );
    if let Some(q) = qemu {
        let _ = writeln!(out, "vo_wrap {}", quote(q));
    }
    out.push_str(
        r#"for q in "${ROOT:-}"/usr/bin/qemu-system-* "${ROOT:-}"/usr/bin/qemu-kvm "${ROOT:-}"/usr/libexec/qemu-kvm; do
  if [ -x "$q" ]; then vo_wrap "${q#"${ROOT:-}"}"; fi
done
"#,
    );
    let _ = write!(
        out,
        r#"if [ -z "${{ROOT:-}}" ] && command -v restorecon >/dev/null 2>&1; then restorecon -R {dir} || true; fi"#
    );
    out
}

/// The SELinux module the fix installs, in CIL (so `semodule` takes it
/// as it is, with no compiler to install).
pub const SELINUX_MODULE: &str =
    "; virt-oxide: lets QEMU (svirt_t) start virglrenderer's Venus render
; server, which runs in a process group of its own.
(allow svirt_t self (process (setpgid)))
; virt-oxide's QEMU wrapper is QEMU to SELinux (libvirt starts VMs in it),
; and a shell script that then runs the real QEMU.
(filecon \"/usr/local/libexec/virt-oxide/.*\" file (system_u object_r qemu_exec_t ((s0) (s0))))
(allow svirt_t shell_exec_t (file (getattr open read execute map)))
(allow svirt_t qemu_exec_t (file (getattr open read execute execute_no_trans map)))
";

/// A render node: `/dev/dri/renderD128`, its permission bits, group and
/// PCI vendor (`0x1002`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RenderNode {
    pub path: String,
    pub mode: u32,
    pub group: String,
    pub vendor: String,
}

/// What the probe found. `None` where it couldn't tell (a file only root
/// can read).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Probe {
    /// `/etc/os-release`'s `ID` and `ID_LIKE`.
    pub os: String,
    pub os_like: Vec<String>,
    /// Ran as root (the fix script's probe), so `None`s mean "not set".
    pub root: bool,
    /// The emulator, if it ran and listed its devices.
    pub qemu: Option<String>,
    /// Its OpenGL display devices (`virtio-vga-gl`, `virtio-gpu-gl-pci`).
    pub gl_devices: Vec<String>,
    /// One of them has the `venus` property (QEMU 9.2+, built for it).
    pub venus: bool,
    /// libvirt's seccomp sandbox is on (the default) or off; `None` if
    /// qemu.conf can't be read.
    pub seccomp: Option<bool>,
    /// virt-oxide's QEMU wrapper is installed for `qemu`.
    pub wrapper: bool,
    /// The user QEMU runs as and its groups.
    pub user: Option<String>,
    pub groups: Vec<String>,
    pub render_nodes: Vec<RenderNode>,
    /// virglrenderer's render server, which Venus runs in.
    pub render_server: Option<String>,
    /// Vulkan drivers, by ICD name (`radeon`, `intel`, `lvp`).
    pub vulkan: Vec<String>,
    /// SELinux: `Some(true)` enforcing, `Some(false)` permissive.
    pub selinux: Option<bool>,
    /// virt-oxide's SELinux module is installed; `None` unless root asked.
    pub selinux_module: Option<bool>,
    /// AppArmor confines VMs.
    pub apparmor: bool,
    /// Where VM profiles take extra rules from, if anywhere.
    pub apparmor_file: Option<String>,
    /// virt-oxide's rules are there.
    pub apparmor_ours: bool,
}

/// `radeon` of `radeon_icd.x86_64.json`.
pub fn icd_name(file: &str) -> String {
    let stem = file.split('.').next().unwrap_or(file);
    stem.strip_suffix("_icd").unwrap_or(stem).to_owned()
}

impl Probe {
    /// Reads [`PROBE_SCRIPT`]'s output (or the part of the fix script's
    /// after [`PROBE_MARK`]).
    pub fn parse(text: &str) -> Self {
        let text = text
            .split_once(PROBE_MARK)
            .map(|(_, after)| after)
            .unwrap_or(text);
        let mut p = Self::default();
        for line in text.lines() {
            let Some((k, v)) = line.trim().split_once('=') else {
                continue;
            };
            let v = v.trim();
            match k {
                "os" => p.os = v.to_owned(),
                "os_like" => p.os_like = v.split_whitespace().map(str::to_owned).collect(),
                "uid" => p.root = v == "0",
                "qemu" => p.qemu = Some(v.to_owned()),
                "device" if !p.gl_devices.iter().any(|d| d == v) => p.gl_devices.push(v.into()),
                "venus" => p.venus = v == "1",
                // Unset is libvirt's default: on. 0 turns it off, -1
                // leaves it to QEMU, which has none.
                "seccomp" => p.seccomp = Some(!matches!(v, "0" | "-1")),
                "user" => p.user = Some(v.to_owned()),
                "group" if !p.groups.iter().any(|g| g == v) => p.groups.push(v.into()),
                "render" => {
                    let mut f = v.split_whitespace();
                    if let (Some(path), Some(mode)) = (f.next(), f.next()) {
                        p.render_nodes.push(RenderNode {
                            path: path.into(),
                            mode: u32::from_str_radix(mode, 8).unwrap_or(0),
                            group: f.next().unwrap_or_default().into(),
                            vendor: f.next().unwrap_or_default().into(),
                        });
                    }
                }
                "render_server" if p.render_server.is_none() => {
                    p.render_server = Some(v.to_owned())
                }
                "vulkan" => {
                    let n = icd_name(v);
                    if !p.vulkan.contains(&n) {
                        p.vulkan.push(n);
                    }
                }
                "selinux" => p.selinux = Some(v == "1"),
                "se_module" => p.selinux_module = Some(v == "1"),
                "apparmor" => p.apparmor = v == "1",
                "aa_file" => p.apparmor_file = Some(v.to_owned()),
                "aa_ours" => p.apparmor_ours = v == "1",
                "wrapper" => p.wrapper = v == "1",
                _ => {}
            }
        }
        p.vulkan.sort();
        if p.root {
            // Root reads qemu.conf; no line means the default.
            p.seccomp.get_or_insert(true);
        }
        p
    }

    fn family(&self) -> Family {
        let is = |id: &str| self.os == id || self.os_like.iter().any(|l| l == id);
        if is("fedora") || is("rhel") || is("centos") {
            Family::Fedora
        } else if is("debian") || is("ubuntu") {
            Family::Debian
        } else if is("arch") {
            Family::Arch
        } else if is("suse") || is("opensuse") || self.os.starts_with("opensuse") {
            Family::Suse
        } else {
            Family::Unknown
        }
    }

    /// Whether QEMU's user can open `n`.
    fn can_open(&self, n: &RenderNode) -> bool {
        self.user.as_deref() == Some("root")
            || n.mode & 0o006 == 0o006
            || (n.mode & 0o060 == 0o060 && self.groups.contains(&n.group))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Fedora,
    Debian,
    Arch,
    Suse,
    Unknown,
}

impl Family {
    fn install(self, packages: &[String]) -> String {
        let p = packages.join(" ");
        match self {
            Family::Fedora => format!("dnf install -y {p}"),
            Family::Debian => format!("DEBIAN_FRONTEND=noninteractive apt-get install -y {p}"),
            Family::Arch => format!("pacman -S --needed --noconfirm {p}"),
            Family::Suse => format!("zypper --non-interactive install {p}"),
            Family::Unknown => String::new(),
        }
    }

    fn gl_packages(self) -> &'static [&'static str] {
        match self {
            Family::Fedora => &[
                "qemu-device-display-virtio-gpu-gl",
                "qemu-device-display-virtio-gpu-pci-gl",
                "qemu-device-display-virtio-vga-gl",
            ],
            Family::Debian => &["qemu-system-modules-opengl"],
            Family::Arch => &[
                "qemu-hw-display-virtio-gpu-gl",
                "qemu-hw-display-virtio-gpu-pci-gl",
                "qemu-hw-display-virtio-vga-gl",
            ],
            Family::Suse => &[
                "qemu-hw-display-virtio-gpu",
                "qemu-hw-display-virtio-gpu-pci",
                "qemu-hw-display-virtio-vga",
            ],
            Family::Unknown => &[],
        }
    }

    fn virglrenderer(self) -> &'static [&'static str] {
        match self {
            Family::Fedora | Family::Arch => &["virglrenderer"],
            Family::Debian | Family::Suse => &["libvirglrenderer1"],
            Family::Unknown => &[],
        }
    }

    /// Vulkan drivers for GPUs from these PCI vendors.
    fn vulkan(self, vendors: &[&str]) -> Vec<&'static str> {
        match self {
            Family::Fedora | Family::Debian => vec!["mesa-vulkan-drivers"],
            Family::Arch | Family::Suse => {
                let (amd, intel) = match self {
                    Family::Arch => ("vulkan-radeon", "vulkan-intel"),
                    _ => ("libvulkan_radeon", "libvulkan_intel"),
                };
                let mut out = Vec::new();
                if vendors.contains(&"0x1002") {
                    out.push(amd);
                }
                if vendors.contains(&"0x8086") {
                    out.push(intel);
                }
                out
            }
            Family::Unknown => Vec::new(),
        }
    }
}

/// How far along a step is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Nothing to do.
    Ready,
    /// Missing; the fix sees to it.
    Needed,
    /// Can't be read without root; the fix makes sure (doing nothing if
    /// it's already so).
    Unknown,
    /// Missing, and virt-oxide can't fix it.
    Blocked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StepId {
    GlDevices,
    Venus,
    RenderServer,
    Vulkan,
    RenderAccess,
    Seccomp,
    SeLinux,
    AppArmor,
}

impl StepId {
    /// For `debug_selector`s: `host3d-step-seccomp`.
    pub fn slug(self) -> &'static str {
        match self {
            StepId::GlDevices => "gl-devices",
            StepId::Venus => "venus",
            StepId::RenderServer => "render-server",
            StepId::Vulkan => "vulkan",
            StepId::RenderAccess => "render-access",
            StepId::Seccomp => "seccomp",
            StepId::SeLinux => "selinux",
            StepId::AppArmor => "apparmor",
        }
    }
}

/// What a step changes when it's fixed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fix {
    /// Install these packages.
    Packages(Vec<String>),
    /// Run these shell lines as root.
    Shell(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub id: StepId,
    pub title: &'static str,
    pub state: State,
    /// What was found, or what's wrong, in a sentence or two.
    pub detail: String,
    pub fix: Option<Fix>,
}

impl Step {
    fn new(id: StepId, title: &'static str, state: State, detail: impl Into<String>) -> Self {
        Self {
            id,
            title,
            state,
            detail: detail.into(),
            fix: None,
        }
    }

    fn fix(mut self, fix: Option<Fix>) -> Self {
        // A step with nothing to run can't be fixed here.
        if fix.is_none() && self.state == State::Needed {
            self.state = State::Blocked;
        }
        self.fix = fix;
        self
    }
}

fn packages(family: Family, names: &[&str]) -> Option<Fix> {
    (family != Family::Unknown && !names.is_empty())
        .then(|| Fix::Packages(names.iter().map(|s| (*s).to_owned()).collect()))
}

/// Everything 3D needs on the host, in the order it's set up. Only the
/// security system the host has is listed.
pub fn steps(p: &Probe) -> Vec<Step> {
    let family = p.family();
    let mut out = Vec::new();

    out.push(if p.qemu.is_none() {
        Step::new(
            StepId::GlDevices,
            "QEMU's 3D display devices",
            State::Blocked,
            "Couldn't run this host's QEMU to see which display devices it has.",
        )
    } else if p.gl_devices.is_empty() {
        Step::new(
            StepId::GlDevices,
            "QEMU's 3D display devices",
            State::Needed,
            "QEMU has no virtio-vga-gl or virtio-gpu-gl-pci here: they come in a separate package. Without them libvirt gives a 3D VM a 2D virtio-vga, and Venus can't start.",
        )
        .fix(packages(family, family.gl_packages()))
    } else {
        Step::new(
            StepId::GlDevices,
            "QEMU's 3D display devices",
            State::Ready,
            format!("QEMU has {}.", p.gl_devices.join(" and ")),
        )
    });

    out.push(if p.venus {
        Step::new(
            StepId::Venus,
            "Venus in QEMU",
            State::Ready,
            "QEMU's 3D display can run Venus.",
        )
    } else if p.qemu.is_some() && p.gl_devices.is_empty() {
        Step::new(
            StepId::Venus,
            "Venus in QEMU",
            State::Unknown,
            "Checked once QEMU's 3D display devices are installed.",
        )
    } else {
        Step::new(
            StepId::Venus,
            "Venus in QEMU",
            State::Blocked,
            "This host's QEMU has no Venus: it needs QEMU 9.2 or newer built with virglrenderer 1.0 or newer. virgl (OpenGL) still works.",
        )
    });

    out.push(match &p.render_server {
        Some(path) => Step::new(
            StepId::RenderServer,
            "Venus render server",
            State::Ready,
            format!("virglrenderer's render server is at {path}."),
        ),
        None => Step::new(
            StepId::RenderServer,
            "Venus render server",
            State::Needed,
            "virglrenderer's render server (virgl_render_server) isn't installed. Venus runs in it.",
        )
        .fix(packages(family, family.virglrenderer())),
    });

    let vendors: Vec<&str> = p.render_nodes.iter().map(|n| n.vendor.as_str()).collect();
    let hw: Vec<&str> = p
        .vulkan
        .iter()
        .map(String::as_str)
        .filter(|d| *d != "lvp")
        .collect();
    out.push(if hw.is_empty() {
        Step::new(
            StepId::Vulkan,
            "Vulkan driver for the GPU",
            State::Needed,
            if p.vulkan.is_empty() {
                "The host has no Vulkan driver. Venus hands the guest's Vulkan calls to it."
            } else {
                "The host has only the software Vulkan driver (lavapipe), so Venus would draw on the CPU."
            },
        )
        .fix(packages(family, &family.vulkan(&vendors)))
    } else {
        Step::new(
            StepId::Vulkan,
            "Vulkan driver for the GPU",
            State::Ready,
            format!("Vulkan: {}.", hw.join(", ")),
        )
    });

    let user = p.user.clone().unwrap_or_else(|| "qemu".into());
    out.push(if p.render_nodes.is_empty() {
        Step::new(
            StepId::RenderAccess,
            "GPU access for QEMU",
            State::Blocked,
            "The host has no render node (/dev/dri/renderD*): no GPU driver is loaded.",
        )
    } else if p.render_nodes.iter().any(|n| p.can_open(n)) {
        Step::new(
            StepId::RenderAccess,
            "GPU access for QEMU",
            State::Ready,
            format!("The “{user}” user can open the render node."),
        )
    } else {
        let n = &p.render_nodes[0];
        let group = if n.group.is_empty() || n.group == "root" {
            "render".to_owned()
        } else {
            n.group.clone()
        };
        Step::new(
            StepId::RenderAccess,
            "GPU access for QEMU",
            State::Needed,
            format!(
                "Only the “{group}” group can open {}, and VMs run as “{user}”, which isn't in it.",
                n.path
            ),
        )
        .fix(Some(Fix::Shell(format!("usermod -a -G {group} {user}"))))
    });

    // libvirt's seccomp sandbox (`spawn=deny`, `elevateprivileges=deny`
    // for setpgid) would stop QEMU starting the
    // render server. The host's setting is left alone: Venus VMs run QEMU
    // through the wrapper, which lets only them spawn.
    let dir = vo_model::QEMU_WRAPPER_DIR;
    out.push(if p.wrapper {
        Step::new(
            StepId::Seccomp,
            "QEMU sandbox lets Venus start",
            State::Ready,
            format!("Venus VMs run QEMU through virt-oxide's wrapper in {dir}, which lets those VMs alone start the render server: in libvirt's seccomp sandbox, spawn and elevateprivileges (which covers the setpgid it makes) go from deny to allow. Every other rule stays, and other VMs keep libvirt's sandbox as it is."),
        )
    } else {
        Step::new(
            StepId::Seccomp,
            "QEMU sandbox lets Venus start",
            if p.qemu.is_some() { State::Needed } else { State::Unknown },
            format!("libvirt's seccomp sandbox stops QEMU starting the render server Venus runs in (spawn=deny, and elevateprivileges=deny for the setpgid it makes). Setup installs a small wrapper in {dir} that Venus VMs run QEMU through: for them alone it allows those two. The host's sandbox setting isn't changed."),
        )
        .fix(Some(Fix::Shell(wrapper_fix(p.qemu.as_deref()))))
    });

    if let Some(enforcing) = p.selinux {
        let fix = Some(Fix::Shell(selinux_fix()));
        out.push(match (enforcing, p.selinux_module) {
            (_, Some(true)) => Step::new(
                StepId::SeLinux,
                "SELinux lets Venus start",
                State::Ready,
                "virt-oxide's SELinux module is installed.",
            ),
            (false, _) => Step::new(
                StepId::SeLinux,
                "SELinux lets Venus start",
                State::Ready,
                "SELinux is permissive, so it blocks nothing.",
            ),
            (true, Some(false)) => Step::new(
                StepId::SeLinux,
                "SELinux lets Venus start",
                State::Needed,
                "SELinux stops QEMU (svirt_t) putting the render server in its own process group (setpgid). Setup adds a module allowing just that.",
            )
            .fix(fix),
            (true, None) => Step::new(
                StepId::SeLinux,
                "SELinux lets Venus start",
                State::Unknown,
                "SELinux stops QEMU (svirt_t) putting the render server in its own process group (setpgid). Setup adds a module allowing just that, if it isn't there yet.",
            )
            .fix(fix),
        });
    }

    if p.apparmor {
        out.push(match (&p.apparmor_file, p.apparmor_ours) {
            (_, true) => Step::new(
                StepId::AppArmor,
                "AppArmor lets Venus start",
                State::Ready,
                "virt-oxide's rules are in libvirt's QEMU profile.",
            ),
            (Some(file), false) => Step::new(
                StepId::AppArmor,
                "AppArmor lets Venus start",
                State::Needed,
                format!(
                    "libvirt's AppArmor profiles don't let it start QEMU through virt-oxide's wrapper, or let QEMU run the render server or load Vulkan drivers. Setup adds rules for that to {file} and to libvirt's own profile."
                ),
            )
            .fix(Some(Fix::Shell(apparmor_fix(file, p.render_server.as_deref())))),
            (None, false) => Step::new(
                StepId::AppArmor,
                "AppArmor lets Venus start",
                State::Blocked,
                "libvirt's AppArmor profile for VMs (abstractions/libvirt-qemu) takes no local rules, so virt-oxide can't add the ones Venus needs.",
            ),
        });
    }
    out
}

/// Whether anything is left that setup can do.
pub fn anything_to_fix(steps: &[Step]) -> bool {
    steps
        .iter()
        .any(|s| s.fix.is_some() && matches!(s.state, State::Needed | State::Unknown))
}

fn selinux_fix() -> String {
    let dir = vo_model::QEMU_WRAPPER_DIR;
    // `virt_oxide_venus` was the module before the wrapper.
    format!(
        "t=$(mktemp -d)\ncat > \"$t/virt_oxide_qemu.cil\" <<'EOF'\n{SELINUX_MODULE}EOF\nsemodule -i \"$t/virt_oxide_qemu.cil\"\nrm -rf \"$t\"\nsemodule -r virt_oxide_venus 2>/dev/null || true\nif [ -z \"${{ROOT:-}}\" ] && [ -d {dir} ] && command -v restorecon >/dev/null 2>&1; then restorecon -R {dir} || true; fi"
    )
}

/// AppArmor rules for VMs: virglrenderer's render server (run in QEMU's
/// profile), the Vulkan drivers it loads and the GPU it opens.
pub fn apparmor_rules(render_server: Option<&str>) -> String {
    let mut r = String::from(
        "# virt-oxide venus 2
# Venus (Vulkan in VMs with 3D): QEMU starts virglrenderer's render
# server, which loads the host's Vulkan driver and opens the GPU.
# Venus VMs run QEMU through virt-oxide's wrapper, a shell script.
/usr/local/libexec/virt-oxide/** rmix,
/{usr/,}bin/{sh,dash,bash} rmix,
/dev/dri/ r,
/dev/dri/renderD* rw,
/dev/udmabuf rw,
/sys/bus/pci/devices/ r,
/sys/class/drm/ r,
/sys/devices/** r,
/etc/drirc r,
/usr/share/drirc.d/{,*} r,
/usr/share/vulkan/{,**} r,
/etc/vulkan/{,**} r,
/usr/local/share/vulkan/{,**} r,
/usr/lib{,32,64}/**.so* mr,
",
    );
    // Run in QEMU's own profile. Not installed yet: wherever the package
    // puts it.
    let server = render_server.unwrap_or("/usr/{lib,lib64,libexec}/{,**/}virgl_render_server");
    let _ = writeln!(r, "{server} rix,");
    r.push_str("# end virt-oxide venus\n");
    r
}

fn apparmor_fix(file: &str, render_server: Option<&str>) -> String {
    let rules = apparmor_rules(render_server);
    let vm = if file.ends_with("/virt-oxide-venus") {
        format!(
            "f=\"${{ROOT:-}}{file}\"\nmkdir -p \"$(dirname \"$f\")\"\ncat > \"$f\" <<'EOF'\n{rules}EOF"
        )
    } else {
        // A file of the admin's own: replace only our block.
        format!(
            "f=\"${{ROOT:-}}{file}\"\nmkdir -p \"$(dirname \"$f\")\"\ntouch \"$f\"\nsed '/^# virt-oxide venus [0-9]*$/,/^# end virt-oxide venus$/d' \"$f\" > \"$f.new\"\ncat \"$f.new\" > \"$f\"\nrm -f \"$f.new\"\ncat >> \"$f\" <<'EOF'\n{rules}EOF"
        )
    };
    format!("{vm}\n{APPARMOR_DAEMON_FIX}")
}

/// libvirt starts QEMU itself too (to ask what it can do), under its own
/// AppArmor profile, which runs only the usual QEMU paths: the wrapper is
/// added to it. If AppArmor won't take the rule, it is taken out again so
/// libvirt's profile is left loadable.
const APPARMOR_DAEMON_FIX: &str = r#"for d in usr.sbin.libvirtd usr.sbin.virtqemud; do
  p="${ROOT:-}/etc/apparmor.d/$d"
  if [ ! -r "$p" ] || ! grep -q "local/$d" "$p"; then continue; fi
  f="${ROOT:-}/etc/apparmor.d/local/$d"
  mkdir -p "${f%/*}"
  touch "$f"
  sed '/^# virt-oxide qemu wrapper [0-9]*$/,/^# end virt-oxide qemu wrapper$/d' "$f" > "$f.new"
  cat "$f.new" > "$f"
  rm -f "$f.new"
  cat >> "$f" <<'EOF'
# virt-oxide qemu wrapper 1
# Venus VMs run QEMU through virt-oxide's wrapper; libvirt starts it.
/usr/local/libexec/virt-oxide/** PUx,
# end virt-oxide qemu wrapper
EOF
  if [ -z "${ROOT:-}" ] && command -v apparmor_parser >/dev/null 2>&1; then
    if ! apparmor_parser -r "$p"; then
      sed '/^# virt-oxide qemu wrapper [0-9]*$/,/^# end virt-oxide qemu wrapper$/d' "$f" > "$f.new"
      cat "$f.new" > "$f"
      rm -f "$f.new"
      apparmor_parser -r "$p" || true
      echo "AppArmor refused the wrapper in libvirt's profile ($d); it was taken out again." >&2
      exit 1
    fi
  fi
done"#;

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// The root shell script that fixes every step of `p`'s that needs it,
/// restarts libvirt if its settings changed, and probes again (after
/// [`PROBE_MARK`]).
pub fn fix_script(p: &Probe) -> String {
    let steps = steps(p);
    let todo: Vec<&Step> = steps
        .iter()
        .filter(|s| matches!(s.state, State::Needed | State::Unknown))
        .filter(|s| s.fix.is_some())
        .collect();
    let mut packages: Vec<String> = Vec::new();
    for s in &todo {
        if let Some(Fix::Packages(names)) = &s.fix {
            for n in names {
                if !packages.contains(n) {
                    packages.push(n.clone());
                }
            }
        }
    }
    let mut out = String::from(
        "#!/bin/sh\n# virt-oxide: set this host up for 3D (virgl and Venus).\nset -e\nrestart=0\n",
    );
    if !packages.is_empty() {
        let _ = writeln!(out, "\necho '== Installing {}'", packages.join(", "));
        if p.family() == Family::Debian {
            out.push_str("apt-get update -q\n");
        }
        let _ = writeln!(out, "{}", p.family().install(&packages));
        // libvirt reads QEMU's devices again when it restarts.
        out.push_str("restart=1\n");
    }
    for s in &todo {
        if let Some(Fix::Shell(sh)) = &s.fix {
            let _ = writeln!(out, "\necho '== {}'\n{sh}", s.title);
        }
    }
    out.push_str(
        "\nif [ \"$restart\" = 1 ]; then\n  echo '== Restarting libvirt (running VMs keep running)'\n  for s in virtqemud.service libvirtd.service; do systemctl try-restart \"$s\" 2>/dev/null || true; done\nfi\n",
    );
    let _ = writeln!(out, "\necho '{PROBE_MARK}'");
    if let Some(q) = &p.qemu {
        let _ = writeln!(out, "QEMU={}", quote(q));
    }
    out.push_str("set +e\n");
    out.push_str(PROBE_SCRIPT);
    out
}

/// The wiki's page on Set Up 3D Acceleration (`docs/wiki/Set-Up-3D-Acceleration.md`):
/// what it changes, how it gets root, and running it by hand.
pub const SETUP_DOCS_URL: &str =
    "https://github.com/justawhitebloodcell/virt-oxide/wiki/Set-Up-3D-Acceleration";

/// Whether `sudo -n` stopped because it wanted a password it couldn't ask
/// for: classic sudo says "a password is required", sudo-rs (Ubuntu's
/// default since 25.10) "interactive authentication is required".
pub fn sudo_wants_password(stderr: &str) -> bool {
    let e = stderr.to_lowercase();
    [
        "password is required",
        "interactive authentication is required",
        "interaction is required",
        "a terminal is required",
    ]
    .iter()
    .any(|m| e.contains(m))
}

/// The command that runs the setup by hand in a terminal on this computer:
/// sudo on the host asks for the password, then reads the commands pasted
/// after it until Ctrl+D and runs them as one script.
pub fn by_hand_command(uri: &str) -> String {
    const ROOT_SH: &str = r#"sudo -v && sudo sh -c "$(cat)""#;
    match vo_libvirt::tunnel::SshTarget::from_uri(uri).filter(|_| !crate::host::is_local(uri)) {
        Some(t) => {
            let mut cmd = String::from("ssh -t");
            if let Some(p) = t.port {
                let _ = write!(cmd, " -p {p}");
            }
            if let Some(k) = &t.keyfile {
                let _ = write!(cmd, " -i {}", quote(k));
            }
            let _ = write!(cmd, " {} {}", t.destination(), quote(ROOT_SH));
            cmd
        }
        None => ROOT_SH.to_owned(),
    }
}

/// How to run the setup by hand, after `why` (a sentence) stopped it.
pub fn by_hand_steps(uri: &str, why: &str) -> String {
    format!(
        "{why} Run the setup in a terminal on this computer instead:\n\n1. Click Copy Commands.\n2. Run: {}\n3. Type your password when sudo asks for it, paste the commands, and press Ctrl+D.\n4. Click Check Again.",
        by_hand_command(uri)
    )
}

/// Runs `script` with `sh` on the host behind `uri`: here, or over the
/// connection's ssh. `root`: as root, through pkexec here (which asks for
/// the password) or `sudo -n` over ssh (which can't ask). Returns what it
/// printed, or why it failed.
pub fn run(uri: &str, script: &str, env: &[(&str, &str)], root: bool) -> Result<String, String> {
    use std::io::Write as _;
    use std::process::{Command, Stdio};
    let assign: Vec<String> = env
        .iter()
        .map(|(k, v)| format!("{k}={}", quote(v)))
        .collect();
    let mut cmd = if crate::host::is_local(uri) {
        let mut c = if root {
            let mut c = Command::new("pkexec");
            c.arg("env").args(&assign).arg("sh");
            c
        } else {
            let mut c = Command::new("sh");
            c.envs(env.iter().copied());
            c
        };
        c.arg("-s");
        c
    } else {
        let t = vo_libvirt::tunnel::SshTarget::from_uri(uri)
            .ok_or_else(|| "virt-oxide can only reach this host's files over ssh.".to_owned())?;
        let remote = format!(
            "{}{} sh -s",
            if root { "sudo -n " } else { "" },
            if assign.is_empty() {
                String::new()
            } else {
                format!("env {}", assign.join(" "))
            }
        );
        let mut args = vec!["-o".to_owned(), "ConnectTimeout=10".to_owned()];
        args.extend(vo_libvirt::tunnel::exec_args(&t, &remote));
        let mut c = Command::new("ssh");
        c.args(args);
        c
    };
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Couldn't run {:?}: {e}", cmd.get_program()))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(script.as_bytes());
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    match out.status.code() {
        Some(0) => Ok(stdout),
        // pkexec: the password dialog was dismissed, or not allowed.
        Some(126 | 127) if root && crate::host::is_local(uri) && !stdout.contains("== ") => {
            Err(by_hand_steps(
                uri,
                "Setup needs an administrator's password, and none was given.",
            ))
        }
        _ if root && sudo_wants_password(&stderr) => Err(by_hand_steps(
            uri,
            "sudo on this host wants a password, which virt-oxide can't type over ssh.",
        )),
        _ => {
            let mut msg = String::from("Setup stopped with an error.");
            for part in [stdout.trim(), stderr.trim()] {
                if !part.is_empty() {
                    msg.push_str("\n\n");
                    msg.push_str(part);
                }
            }
            Err(msg)
        }
    }
}

/// Probes the host behind `uri`, asking `qemu` about its devices.
pub fn probe(uri: &str, qemu: Option<&str>) -> Result<Probe, String> {
    let env: Vec<(&str, &str)> = qemu.map(|q| ("QEMU", q)).into_iter().collect();
    run(uri, PROBE_SCRIPT, &env, false).map(|o| Probe::parse(&o))
}

/// Runs [`fix_script`] as root on the host behind `uri`, and reads back
/// what it left.
pub fn apply(uri: &str, script: &str) -> Result<Probe, String> {
    run(uri, script, &[], true).map(|o| Probe::parse(&o))
}

/// Whether a power-on error is the host not being set up for the VM's 3D:
/// QEMU without its GL display ("Property 'virtio-vga.venus' not found"),
/// libvirt refusing 3D, or no render node.
pub fn is_3d_start_error(error: &str) -> bool {
    let e = error.to_lowercase();
    [
        ".venus' not found",
        "virtio-vga-gl",
        "virtio-gpu-gl",
        "3d acceleration is not supported",
        "suitable 'virtio' video device",
        "virgl",
        "rendernode",
        "render node",
        "egl-headless",
        // A Venus VM on a host without virt-oxide's QEMU wrapper yet.
        "libexec/virt-oxide/",
    ]
    .iter()
    .any(|k| e.contains(k))
}
