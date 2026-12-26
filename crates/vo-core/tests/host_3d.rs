//! Set Up 3D Acceleration: reading what a host lacks for virgl and Venus
//! (on made-up hosts: a Fedora with SELinux and an Ubuntu with AppArmor,
//! as they come out of the box) and the root script that fixes it, run
//! against those hosts with the package manager and friends stubbed out.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use vo_core::host_3d::{
    Fix, PROBE_MARK, PROBE_SCRIPT, Probe, RenderNode, State, Step, StepId, apparmor_rules,
    by_hand_command, by_hand_steps, fix_script, is_3d_start_error, qemu_wrapper, steps,
    sudo_wants_password,
};

/// A scratch directory for one test, empty.
fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("vo-host3d-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn write(root: &Path, path: &str, text: &str) {
    let p = root.join(path.trim_start_matches('/'));
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, text).unwrap();
}

fn executable(root: &Path, path: &str, text: &str) -> PathBuf {
    write(root, path, text);
    let p = root.join(path.trim_start_matches('/'));
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

/// QEMU 8.2 as Ubuntu ships it: only the 2D virtio-vga until
/// qemu-system-modules-opengl is installed.
const HELP_2D_ONLY: &str = r#"Display devices:
name "virtio-gpu-device", bus virtio-bus
name "virtio-gpu-pci", bus PCI, alias "virtio-gpu"
name "virtio-vga", bus PCI
"#;

/// QEMU with its GL display devices (and the virtio-mmio one, which isn't
/// for a PC).
const HELP_GL: &str = r#"Display devices:
name "virtio-gpu-device", bus virtio-bus
name "virtio-gpu-gl-device", bus virtio-bus
name "virtio-gpu-gl-pci", bus PCI, alias "virtio-gpu-gl"
name "virtio-gpu-pci", bus PCI, alias "virtio-gpu"
name "virtio-vga", bus PCI
name "virtio-vga-gl", bus PCI
"#;

/// A fake `qemu-system-x86_64` printing `help`; `gl_help` is what it says
/// for `-device virtio-vga-gl,help`.
fn fake_qemu(root: &Path, help: &str, gl_help: &str) -> String {
    let p = executable(
        root,
        "/bin/qemu-system-x86_64",
        &format!(
            "#!/bin/sh\ncase \"$*\" in\n  '-device help') cat <<'EOF'\n{help}EOF\n;;\n  '-device virtio-vga-gl,help'|'-device virtio-gpu-gl-pci,help') echo \"{gl_help}\" >&2; exit 1;;\nesac\n"
        ),
    );
    p.display().to_string()
}

fn run_probe(root: &Path, qemu: &str) -> Probe {
    let out = Command::new("sh")
        .arg("-c")
        .arg(PROBE_SCRIPT)
        .env("ROOT", root)
        .env("QEMU", qemu)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    Probe::parse(&String::from_utf8_lossy(&out.stdout))
}

/// Fedora as installed: SELinux enforcing, QEMU without its GL devices,
/// no render server, only lavapipe, a render node for the render group
/// alone and libvirt's seccomp sandbox on (the default: no line for it).
fn fedora(name: &str) -> (PathBuf, String) {
    let root = scratch(name);
    write(
        &root,
        "/etc/os-release",
        "NAME=\"Fedora Linux\"\nID=fedora\nVERSION_ID=43\n",
    );
    write(
        &root,
        "/etc/passwd",
        "root:x:0:0::/root:/bin/bash\nqemu:x:107:107:qemu user:/:/sbin/nologin\n",
    );
    write(
        &root,
        "/etc/group",
        "root:x:0:\nkvm:x:36:qemu\nqemu:x:107:\n",
    );
    write(
        &root,
        "/etc/libvirt/qemu.conf",
        "# The user for QEMU processes\n#user = \"qemu\"\n#seccomp_sandbox = 1\n",
    );
    write(&root, "/dev/dri/renderD128", "");
    std::fs::set_permissions(
        root.join("dev/dri/renderD128"),
        std::fs::Permissions::from_mode(0o660),
    )
    .unwrap();
    write(&root, "/sys/class/drm/renderD128/device/vendor", "0x1002\n");
    write(&root, "/usr/share/vulkan/icd.d/lvp_icd.x86_64.json", "{}");
    write(&root, "/sys/fs/selinux/enforce", "1");
    let qemu = fake_qemu(&root, HELP_2D_ONLY, "Device 'virtio-vga-gl' not found");
    (root, qemu)
}

/// Ubuntu with everything but AppArmor's rules: GL devices whose
/// properties can't be listed without a display (as on Ubuntu), a module
/// that has Venus, the render server, RADV, an open render node and the
/// sandbox off.
fn ubuntu(name: &str) -> (PathBuf, String) {
    let root = scratch(name);
    write(
        &root,
        "/etc/os-release",
        "NAME=\"Ubuntu\"\nID=ubuntu\nID_LIKE=debian\n",
    );
    write(
        &root,
        "/etc/passwd",
        "root:x:0:0::/root:/bin/bash\nlibvirt-qemu:x:64055:994:Libvirt Qemu,,,:/var/lib/libvirt:/usr/sbin/nologin\n",
    );
    write(
        &root,
        "/etc/group",
        "root:x:0:\nkvm:x:993:libvirt-qemu\nrender:x:992:\nlibvirt-qemu:x:994:\n",
    );
    write(&root, "/etc/libvirt/qemu.conf", "seccomp_sandbox = 0\n");
    write(&root, "/dev/dri/renderD128", "");
    std::fs::set_permissions(
        root.join("dev/dri/renderD128"),
        std::fs::Permissions::from_mode(0o666),
    )
    .unwrap();
    write(&root, "/sys/class/drm/renderD128/device/vendor", "0x1002\n");
    write(
        &root,
        "/usr/share/vulkan/icd.d/radeon_icd.x86_64.json",
        "{}",
    );
    write(&root, "/usr/share/vulkan/icd.d/lvp_icd.x86_64.json", "{}");
    executable(&root, "/usr/libexec/virgl_render_server", "#!/bin/sh\n");
    write(&root, "/sys/module/apparmor/parameters/enabled", "Y\n");
    write(
        &root,
        "/etc/apparmor.d/abstractions/libvirt-qemu",
        "  #include <abstractions/base>\n  include if exists <abstractions/libvirt-qemu.d>\n  include if exists <local/abstractions/libvirt-qemu>\n",
    );
    // libvirt's own profile, which starts QEMU (and the wrapper).
    write(
        &root,
        "/etc/apparmor.d/usr.sbin.libvirtd",
        "profile libvirtd /usr/sbin/libvirtd {\n  /usr/bin/* PUx,\n  include if exists <local/usr.sbin.libvirtd>\n}\n",
    );
    let so = "/usr/lib/x86_64-linux-gnu/qemu/hw-display-virtio-gpu-gl.so";
    write(&root, so, "\x7fELF...venus...blob");
    let module = root.join(so.trim_start_matches('/'));
    let qemu = fake_qemu(
        &root,
        HELP_GL,
        &format!(
            "qemu-system-x86_64: -device virtio-vga-gl,help: failed to open module: {}: undefined symbol: qemu_egl_display",
            module.display()
        ),
    );
    (root, qemu)
}

fn step(steps: &[Step], id: StepId) -> &Step {
    steps
        .iter()
        .find(|s| s.id == id)
        .unwrap_or_else(|| panic!("{id:?} in {steps:#?}"))
}

#[test]
fn a_fresh_fedora_lacks_the_gl_package_the_sandbox_and_selinux_room() {
    let (root, qemu) = fedora("fedora");
    let p = run_probe(&root, &qemu);
    assert_eq!(p.os, "fedora");
    assert_eq!(p.qemu.as_deref(), Some(qemu.as_str()));
    assert!(p.gl_devices.is_empty(), "{p:?}");
    assert!(!p.venus);
    assert_eq!(p.seccomp, Some(true), "no line: libvirt's default, on");
    assert_eq!(p.user.as_deref(), Some("qemu"));
    assert_eq!(p.groups, ["kvm", "qemu"]);
    assert_eq!(p.render_nodes.len(), 1);
    assert_eq!(
        (
            p.render_nodes[0].path.as_str(),
            p.render_nodes[0].mode,
            p.render_nodes[0].vendor.as_str()
        ),
        ("/dev/dri/renderD128", 0o660, "0x1002")
    );
    assert_eq!(p.vulkan, ["lvp"]);
    assert_eq!(p.selinux, Some(true));
    assert!(!p.apparmor);

    let s = steps(&p);
    let gl = step(&s, StepId::GlDevices);
    assert_eq!(gl.state, State::Needed);
    assert_eq!(
        gl.fix,
        Some(Fix::Packages(vec![
            "qemu-device-display-virtio-gpu-gl".into(),
            "qemu-device-display-virtio-gpu-pci-gl".into(),
            "qemu-device-display-virtio-vga-gl".into(),
        ]))
    );
    assert_eq!(
        step(&s, StepId::Venus).state,
        State::Unknown,
        "asked again once installed"
    );
    assert_eq!(
        step(&s, StepId::RenderServer).fix,
        Some(Fix::Packages(vec!["virglrenderer".into()]))
    );
    assert_eq!(
        step(&s, StepId::Vulkan).fix,
        Some(Fix::Packages(vec!["mesa-vulkan-drivers".into()]))
    );
    assert_eq!(step(&s, StepId::RenderAccess).state, State::Needed);
    // The host's sandbox stays on: Venus VMs run QEMU through a wrapper
    // that lets only them spawn the render server.
    let sandbox = step(&s, StepId::Seccomp);
    assert_eq!(sandbox.state, State::Needed);
    assert!(
        matches!(&sandbox.fix, Some(Fix::Shell(sh)) if sh.contains("/usr/local/libexec/virt-oxide") && !sh.contains("qemu.conf")),
        "{sandbox:#?}"
    );
    assert_eq!(
        step(&s, StepId::SeLinux).state,
        State::Unknown,
        "only root can list modules"
    );
    assert!(s.iter().all(|s| s.id != StepId::AppArmor), "{s:#?}");
}

#[test]
fn an_ubuntu_with_venus_needs_apparmor_rules_and_the_qemu_wrapper() {
    let (root, qemu) = ubuntu("ubuntu");
    let p = run_probe(&root, &qemu);
    assert_eq!(p.gl_devices, ["virtio-gpu-gl-pci", "virtio-vga-gl"]);
    assert!(p.venus, "found in the module QEMU couldn't load for help");
    assert_eq!(
        p.render_server.as_deref(),
        Some("/usr/libexec/virgl_render_server")
    );
    assert_eq!(p.vulkan, ["lvp", "radeon"]);
    assert_eq!(p.seccomp, Some(false));
    assert_eq!(p.user.as_deref(), Some("libvirt-qemu"));
    assert!(p.apparmor);
    assert_eq!(
        p.apparmor_file.as_deref(),
        Some("/etc/apparmor.d/abstractions/libvirt-qemu.d/virt-oxide-venus")
    );
    let s = steps(&p);
    let not_ready: Vec<StepId> = s
        .iter()
        .filter(|s| s.state != State::Ready)
        .map(|s| s.id)
        .collect();
    assert_eq!(not_ready, [StepId::Seccomp, StepId::AppArmor], "{s:#?}");
    assert!(s.iter().all(|s| s.id != StepId::SeLinux));
}

/// Runs the fix script as the wizard would, but against `root`, with the
/// commands that change the system (dnf, apt-get, usermod, semodule,
/// systemctl) logging what they were asked instead.
fn run_fix(root: &Path, script: &str) -> (String, String) {
    run_fix_with(root, script, &["-s"])
}

/// [`run_fix`], with `sh` given `args` (the script still on its stdin) and
/// `sudo` stubbed to log and run its command.
fn run_fix_with(root: &Path, script: &str, args: &[&str]) -> (String, String) {
    let bin = root.join("stub-bin");
    executable(
        root,
        "/stub-bin/sudo",
        "#!/bin/sh\necho \"sudo $*\" >> \"$ROOT/log\"\nif [ \"$1\" = -v ]; then exit 0; fi\nexec \"$@\"\n",
    );
    for cmd in ["dnf", "apt-get", "usermod", "semodule", "systemctl"] {
        executable(
            root,
            &format!("/stub-bin/{cmd}"),
            &format!("#!/bin/sh\necho \"{cmd} $*\" >> \"$ROOT/log\"\n"),
        );
    }
    let mut child = Command::new("sh")
        .args(args)
        .env("ROOT", root)
        .env(
            "PATH",
            format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        std::fs::read_to_string(root.join("log")).unwrap_or_default(),
    )
}

#[test]
fn setup_fixes_fedora_and_reads_the_host_back() {
    let (root, qemu) = fedora("fedora-fix");
    let p = run_probe(&root, &qemu);
    let script = fix_script(&p);
    let (out, log) = run_fix(&root, &script);
    assert!(
        log.contains("dnf install -y qemu-device-display-virtio-gpu-gl qemu-device-display-virtio-gpu-pci-gl qemu-device-display-virtio-vga-gl virglrenderer mesa-vulkan-drivers"),
        "{log}"
    );
    // The node's group (here the test's own; "render" in place of root).
    let group = match p.render_nodes[0].group.as_str() {
        "root" | "" => "render",
        g => g,
    };
    assert!(
        log.contains(&format!("usermod -a -G {group} qemu")),
        "{log}"
    );
    assert!(log.contains("semodule -i "), "{log}");
    assert!(
        log.contains("systemctl try-restart virtqemud.service"),
        "{log}"
    );
    let conf = std::fs::read_to_string(root.join("etc/libvirt/qemu.conf")).unwrap();
    assert!(!conf.contains("seccomp_sandbox = 0"), "{conf}");
    assert!(!root.join("etc/libvirt/qemu.conf.virt-oxide.bak").exists());
    assert!(!script.contains("seccomp_sandbox = 0"), "{script}");
    // The script's own probe is what the wizard shows after.
    let after = Probe::parse(&out);
    assert_eq!(after.vulkan, ["lvp"], "{out}");
    assert_eq!(after.seccomp, Some(true), "still on");
    assert!(after.wrapper, "{out}");
    let wrapper = std::fs::read_to_string(
        root.join(format!("usr/local/libexec/virt-oxide{qemu}").trim_start_matches('/')),
    )
    .unwrap();
    assert_eq!(wrapper, qemu_wrapper(&qemu));
    assert_eq!(
        step(&steps(&after), StepId::Seccomp).state,
        State::Ready,
        "{:#?}",
        steps(&after)
    );
    // The SELinux module labels the wrapper as QEMU and replaces the one
    // from before the wrapper.
    assert!(log.contains("semodule -r virt_oxide_venus"), "{log}");
    assert!(vo_core::host_3d::SELINUX_MODULE.contains(
        "(filecon \"/usr/local/libexec/virt-oxide/.*\" file (system_u object_r qemu_exec_t"
    ));
}

/// The wrapper Venus VMs run QEMU through. virglrenderer starts its render
/// server by forking, calling `setpgid(0, 0)` and exec'ing it
/// (`src/proxy/proxy_server.c`). libvirt's sandbox kills QEMU's child for
/// the first (`spawn=deny`) and, with that allowed, for the second: QEMU
/// counts setpgid among `elevateprivileges` (Will's Fedora: SECCOMP kill,
/// syscall 109). So with the VM's flag the wrapper allows both, and
/// nothing else; without it, QEMU gets exactly what libvirt gave.
/// `resourcecontrol=deny` stays: the render server's only call in it,
/// `setpriority` for its ring thread, just fails (EPERM) and is ignored.
#[test]
fn the_qemu_wrapper_lets_only_flagged_vms_start_the_render_server() {
    let root = scratch("wrapper");
    let real = executable(
        &root,
        "/bin/real-qemu",
        "#!/bin/sh
for a in \"$@\"; do printf '%s\\n' \"$a\"; done\necho \"flag=${VIRT_OXIDE_SANDBOX_SPAWN:-}\"\n",
    );
    let wrapper = executable(
        &root,
        "/wrapper",
        &qemu_wrapper(&real.display().to_string()),
    );
    let sandbox = "on,obsolete=deny,elevateprivileges=deny,spawn=deny,resourcecontrol=deny";
    let args = [
        "-name",
        "guest=a b,debug-threads=on",
        "-sandbox",
        sandbox,
        "-append",
        "spawn=deny elevateprivileges=deny",
        "",
    ];
    let run = |flag: Option<&str>| {
        let mut c = Command::new(&wrapper);
        c.args(args).env_remove("VIRT_OXIDE_SANDBOX_SPAWN");
        if let Some(f) = flag {
            c.env("VIRT_OXIDE_SANDBOX_SPAWN", f);
        }
        let out = c.output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let plain: String = args.iter().map(|a| format!("{a}\n")).collect();
    assert_eq!(run(None), format!("{plain}flag=\n"), "untouched");
    assert_eq!(
        run(Some("yes")),
        format!("{plain}flag=\n"),
        "only allow counts"
    );
    assert_eq!(
        run(Some("allow")),
        format!(
            "{}flag=\n",
            plain.replacen(
                sandbox,
                "on,obsolete=deny,elevateprivileges=allow,spawn=allow,resourcecontrol=deny",
                1
            )
        ),
        "only the sandbox's spawn and elevateprivileges change, and QEMU doesn't see the flag"
    );
}

#[test]
fn setup_adds_apparmor_rules_once() {
    let (root, qemu) = ubuntu("ubuntu-fix");
    let p = run_probe(&root, &qemu);
    let script = fix_script(&p);
    assert!(
        !script.contains("apt-get install"),
        "nothing to install: {script}"
    );
    assert!(
        !script.contains("restart=1"),
        "libvirt needn't restart: {script}"
    );
    run_fix(&root, &script);
    let file = root.join("etc/apparmor.d/abstractions/libvirt-qemu.d/virt-oxide-venus");
    let rules = std::fs::read_to_string(&file).unwrap();
    assert!(
        rules.contains("/usr/libexec/virgl_render_server rix,"),
        "{rules}"
    );
    assert!(rules.contains("/dev/dri/renderD* rw,"), "{rules}");
    // The wrapper, and the shell it is a script for, run in QEMU's profile.
    assert!(
        rules.contains("/usr/local/libexec/virt-oxide/** rmix,"),
        "{rules}"
    );
    assert!(
        rules.contains("/{usr/,}bin/{sh,dash,bash} rmix,"),
        "{rules}"
    );
    // libvirt itself starts the wrapper too (it asks QEMU what it can do),
    // under its own profile.
    let daemon = || {
        std::fs::read_to_string(root.join("etc/apparmor.d/local/usr.sbin.libvirtd"))
            .unwrap_or_default()
    };
    assert!(
        daemon().contains("/usr/local/libexec/virt-oxide/** PUx,"),
        "{}",
        daemon()
    );
    run_fix(&root, &script);
    assert_eq!(daemon().matches("PUx").count(), 1, "{}", daemon());
    let after = run_probe(&root, &qemu);
    assert!(after.apparmor_ours);
    assert!(
        steps(&after).iter().all(|s| s.state == State::Ready),
        "{:#?}",
        steps(&after)
    );
}

#[test]
fn apparmor_rules_go_after_the_admins_own_local_ones() {
    let (root, qemu) = ubuntu("ubuntu-local");
    write(
        &root,
        "/etc/apparmor.d/abstractions/libvirt-qemu",
        "  include if exists <local/abstractions/libvirt-qemu>\n",
    );
    write(
        &root,
        "/etc/apparmor.d/local/abstractions/libvirt-qemu",
        "/srv/isos/** r,\n",
    );
    let p = run_probe(&root, &qemu);
    assert_eq!(
        p.apparmor_file.as_deref(),
        Some("/etc/apparmor.d/local/abstractions/libvirt-qemu")
    );
    let script = fix_script(&p);
    run_fix(&root, &script);
    run_fix(&root, &script);
    let local =
        std::fs::read_to_string(root.join("etc/apparmor.d/local/abstractions/libvirt-qemu"))
            .unwrap();
    assert!(local.starts_with("/srv/isos/** r,\n"), "{local}");
    assert_eq!(local.matches("# virt-oxide venus").count(), 1, "{local}");
    assert!(local.contains("# virt-oxide venus 2\n"), "{local}");
}

#[test]
fn libvirts_seccomp_setting_is_read_as_libvirt_reads_it() {
    let read = |conf: &str, root: bool| {
        Probe::parse(&format!("uid={}\n{conf}", if root { 0 } else { 1000 })).seccomp
    };
    assert_eq!(
        read("seccomp=", false),
        Some(true),
        "commented out: the default"
    );
    assert_eq!(read("seccomp=1", false), Some(true));
    assert_eq!(read("seccomp=0", false), Some(false));
    assert_eq!(
        read("seccomp=-1", false),
        Some(false),
        "-1: QEMU's default, none"
    );
    assert_eq!(read("", false), None, "unreadable");
    assert_eq!(
        read("", true),
        Some(true),
        "root reads it: no line is the default"
    );
}

#[test]
fn qemu_joins_the_group_that_owns_the_render_node() {
    let node = |mode, group: &str| RenderNode {
        path: "/dev/dri/renderD128".into(),
        mode,
        group: group.into(),
        vendor: "0x8086".into(),
    };
    let probe = |mode, groups: &[&str]| Probe {
        user: Some("libvirt-qemu".into()),
        groups: groups.iter().map(|g| (*g).to_owned()).collect(),
        render_nodes: vec![node(mode, "render")],
        ..Default::default()
    };
    let access = |p: &Probe| step(&steps(p), StepId::RenderAccess).clone();
    let s = access(&probe(0o660, &["kvm"]));
    assert_eq!(s.state, State::Needed);
    assert_eq!(
        s.fix,
        Some(Fix::Shell("usermod -a -G render libvirt-qemu".into()))
    );
    assert_eq!(
        access(&probe(0o660, &["kvm", "render"])).state,
        State::Ready
    );
    assert_eq!(access(&probe(0o666, &["kvm"])).state, State::Ready);
    let none = Probe::default();
    assert_eq!(access(&none).state, State::Blocked, "no GPU driver loaded");
}

#[test]
fn a_qemu_without_venus_is_said_plainly_and_not_fixed() {
    let p = Probe {
        qemu: Some("/usr/bin/qemu-system-x86_64".into()),
        gl_devices: vec!["virtio-vga-gl".into()],
        venus: false,
        ..Default::default()
    };
    let v = step(&steps(&p), StepId::Venus).clone();
    assert_eq!(v.state, State::Blocked);
    assert!(v.detail.contains("9.2"), "{}", v.detail);
    assert!(v.fix.is_none());
}

#[test]
fn each_distro_gets_its_own_package_names() {
    let gl = |os: &str, like: &str| {
        let p = Probe {
            os: os.into(),
            os_like: like.split_whitespace().map(str::to_owned).collect(),
            qemu: Some("/usr/bin/qemu-system-x86_64".into()),
            ..Default::default()
        };
        fix_script(&p)
    };
    assert!(
        gl("ubuntu", "debian")
            .contains("apt-get install -y qemu-system-modules-opengl libvirglrenderer1")
    );
    assert!(gl("ubuntu", "debian").contains("apt-get update"));
    assert!(
        gl("arch", "").contains("pacman -S --needed --noconfirm qemu-hw-display-virtio-gpu-gl")
    );
    assert!(
        gl("opensuse-tumbleweed", "opensuse suse")
            .contains("zypper --non-interactive install qemu-hw-display-virtio-gpu ")
    );
    assert!(
        gl("rocky", "rhel centos fedora")
            .contains("dnf install -y qemu-device-display-virtio-gpu-gl ")
    );
    // Somewhere unknown: nothing is guessed.
    let unknown = Probe {
        os: "gentoo".into(),
        qemu: Some("/usr/bin/qemu-system-x86_64".into()),
        ..Default::default()
    };
    assert_eq!(
        step(&steps(&unknown), StepId::GlDevices).state,
        State::Blocked
    );
}

/// Every script setup can make is valid shell.
#[test]
fn fix_scripts_are_valid_shell() {
    for (name, (root, qemu)) in [("f", fedora("syntax-f")), ("u", ubuntu("syntax-u"))] {
        let script = fix_script(&run_probe(&root, &qemu));
        let out = Command::new("sh")
            .arg("-n")
            .arg("-c")
            .arg(&script)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

/// The exact error Will got: QEMU 2D virtio-vga given `venus`.
#[test]
fn power_on_errors_about_3d_are_recognised() {
    let error = "libvirt: internal error: QEMU unexpectedly closed the monitor (vm='default-ubuntu-gpu-test'): 2026-12-21T17:25:27.327969Z qemu-system-x86_64: -device {\"driver\":\"virtio-vga\",\"id\":\"ua-video0\",\"max_outputs\":1,\"blob\":true,\"bus\":\"pcie.0\",\"addr\":\"0x1\",\"venus\":true,\"hostmem\":4294967296}: Property 'virtio-vga.venus' not found";
    assert!(is_3d_start_error(error));
    assert!(is_3d_start_error(
        "unsupported configuration: this QEMU doesn't support the 'virtio-vga-gl' virtio video device frontend"
    ));
    // A Venus VM on a host without the wrapper yet.
    assert!(is_3d_start_error(
        "Cannot check QEMU binary /usr/local/libexec/virt-oxide/usr/bin/qemu-system-x86_64: No such file or directory"
    ));
    assert!(!is_3d_start_error(
        "Cannot access storage file '/home/will/a.iso': Permission denied"
    ));
}

#[test]
fn qemus_gl_display_devices_are_read_from_its_device_list() {
    assert!(vo_core::nic::gl_devices(HELP_2D_ONLY).is_empty());
    assert_eq!(
        vo_core::nic::gl_devices(HELP_GL),
        ["virtio-gpu-gl-pci", "virtio-vga-gl"]
    );
}

/// The rules compile inside libvirt's QEMU profile, as virt-aa-helper
/// loads it for each VM. Needs `apparmor_parser` and libvirt's AppArmor
/// files (CI's real-stack job has both).
#[test]
fn apparmor_takes_the_rules_in_libvirts_qemu_profile() {
    let etc = Path::new("/etc/apparmor.d");
    let parser = ["/usr/sbin/apparmor_parser", "/sbin/apparmor_parser"]
        .into_iter()
        .find(|p| Path::new(p).exists());
    let (Some(parser), true) = (parser, etc.join("abstractions/libvirt-qemu").exists()) else {
        assert!(
            std::env::var("VO_REAL_LIBVIRT").is_err(),
            "the real stack has AppArmor and libvirt's profiles"
        );
        eprintln!("no apparmor_parser or libvirt AppArmor files: skipped");
        return;
    };
    let base = scratch("apparmor");
    for dir in ["abi", "abstractions", "tunables"] {
        let ok = Command::new("cp")
            .arg("-r")
            .arg(etc.join(dir))
            .arg(&base)
            .status()
            .unwrap();
        assert!(ok.success());
    }
    let check = |rules: &str| {
        write(
            &base,
            "/abstractions/libvirt-qemu.d/virt-oxide-venus",
            rules,
        );
        write(
            &base,
            "/profile",
            "#include <tunables/global>\nprofile LIBVIRT_TEMPLATE flags=(attach_disconnected) {\n  #include <abstractions/libvirt-qemu>\n}\n",
        );
        Command::new(parser)
            .args(["-Q", "-K", "-T", "-o", "/dev/null", "-b"])
            .arg(&base)
            .arg(base.join("profile"))
            .output()
            .unwrap()
    };
    for server in [Some("/usr/libexec/virgl_render_server"), None] {
        let out = check(&apparmor_rules(server));
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    // And the check can fail.
    assert!(!check("/foo bogus,\n").status.success());
}

/// A changed wrapper must reach hosts that have the old one: its version
/// goes up with every change, and the probe only takes the current one, so
/// setup offers to install it again. If this fails, the wrapper changed:
/// raise `WRAPPER_VERSION` (and the probe's pattern), then this hash.
#[test]
fn a_changed_qemu_wrapper_is_installed_again() {
    use vo_core::host_3d::{VENUS_CHECK, WRAPPER_VERSION};
    let wrapper = qemu_wrapper("/usr/bin/qemu-system-x86_64");
    // FNV-1a: stable across Rust versions, unlike the std hasher.
    let hash = wrapper.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    let mark = format!("# virt-oxide qemu wrapper {WRAPPER_VERSION}");
    assert!(wrapper.contains(&format!("\n{mark}\n")), "{wrapper}");
    for script in [PROBE_SCRIPT, VENUS_CHECK] {
        assert!(script.contains(&format!("'^{mark}$'")), "{script}");
    }
    assert_eq!(
        (WRAPPER_VERSION, hash),
        (2, 0x8e9b_32aa_01b4_f390),
        "the wrapper changed: raise WRAPPER_VERSION, then this hash"
    );
}

/// sudo -n's complaint when it wants a password: classic sudo's, and
/// sudo-rs's (Ubuntu's default), which Will's host printed raw.
#[test]
fn sudo_wanting_a_password_is_recognised_in_both_wordings() {
    assert!(sudo_wants_password("sudo: a password is required\n"));
    assert!(sudo_wants_password(
        "sudo: interactive authentication is required\n"
    ));
    assert!(sudo_wants_password(
        "sudo: a terminal is required to read the password; either use the -S option to read from standard input or configure an askpass helper\n"
    ));
    assert!(!sudo_wants_password(
        "E: Unable to locate package qemu-system-modules-opengl\n"
    ));
}

#[test]
fn the_by_hand_command_logs_in_as_the_connection_does() {
    assert_eq!(
        by_hand_command("qemu+ssh://will@vm-host:2222/system?keyfile=/home/will/.ssh/id_ed25519"),
        r#"ssh -t -p 2222 -i '/home/will/.ssh/id_ed25519' will@vm-host 'sudo -v && sudo sh -c "$(cat)"'"#
    );
    assert_eq!(
        by_hand_command("qemu+ssh://vm-host/system"),
        r#"ssh -t vm-host 'sudo -v && sudo sh -c "$(cat)"'"#
    );
    assert_eq!(
        by_hand_command("qemu:///system"),
        r#"sudo -v && sudo sh -c "$(cat)""#
    );
    let steps = by_hand_steps("qemu+ssh://vm-host/system", "sudo wants a password.");
    assert!(steps.starts_with("sudo wants a password. "), "{steps}");
    assert!(steps.contains("Copy Commands"), "{steps}");
    assert!(steps.contains(&by_hand_command("qemu+ssh://vm-host/system")));
    assert!(steps.contains("Ctrl+D"), "{steps}");
    assert!(steps.contains("Check Again"), "{steps}");
}

/// The by-hand command, given Copy Commands' script as it would be pasted,
/// runs it as root the way Set Up does, probe and all.
#[test]
fn the_by_hand_command_runs_the_pasted_script() {
    let (root, qemu) = fedora("fedora-by-hand");
    let p = run_probe(&root, &qemu);
    let script = fix_script(&p);
    let cmd = by_hand_command("qemu:///system");
    let (out, log) = run_fix_with(&root, &script, &["-c", &cmd]);
    assert!(log.starts_with("sudo -v\nsudo sh -c "), "{log}");
    assert!(log.contains("dnf install -y"), "{log}");
    assert!(out.contains(PROBE_MARK), "{out}");
}
