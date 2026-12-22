# Venus and the QEMU sandbox

Turning on **Venus** (Vulkan in a VM) makes that VM less safe for the host,
for now. This page explains what QEMU's sandbox is, why it matters, what
Venus gives up and who shouldn't use it.

## Why a VM needs a sandbox at all

Every VM runs as a QEMU process on the host. QEMU pretends to be the VM's
hardware: its disks, network cards, USB, display and so on. All of that code
reads whatever the guest sends it, so a guest that can't be trusted (malware,
an exploit under test, someone else's image) is always prodding at it.

QEMU has had bugs there that let a guest break out and run its own code in
the QEMU process on the host. The best known is
[VENOM](https://en.wikipedia.org/wiki/VENOM_(security_vulnerability)) in the
floppy controller, in 2015. Each new bug like that is a way out of the VM, so
libvirt puts several walls around QEMU, and an escape has to get past all of
them:

- QEMU runs as its own unprivileged user (`qemu` or `libvirt-qemu`).
- SELinux or AppArmor (libvirt's sVirt) confines each VM to its own files.
- **seccomp** limits which system calls QEMU may make at all.

## What seccomp does

seccomp is a Linux kernel filter on system calls. A process installs one, and
from then on the kernel refuses, or kills the process for, the calls the
filter forbids. The filter can't be removed, and every process it starts
inherits it.

libvirt starts each VM's QEMU with `-sandbox on,obsolete=deny,elevateprivileges=deny,spawn=deny,resourcecontrol=deny`
(`seccomp_sandbox = 1` in `/etc/libvirt/qemu.conf`, the default). Each part
takes away something an attacker inside QEMU would want:

| Rule | Forbids | Why it matters after an escape |
| --- | --- | --- |
| `spawn=deny` | starting processes and programs (`fork`, `clone`, `execve`, `setns`, `unshare`) | No shell, no tools, nothing new to run. |
| `elevateprivileges=deny` | changing user, group or process group (`setuid`, `setgid`, `setpgid`, `setsid` and the like) | No switching identity, no slipping out of QEMU's process group. |
| `obsolete=deny` | old system calls nothing needs | Fewer rarely-tested kernel paths to attack. |
| `resourcecontrol=deny` | changing scheduling, priority and CPU affinity | Can't starve the host or pin itself where it likes. |

QEMU also always blocks calls such as `mount`, `reboot` and `kexec_load`.

## What Venus gives up

Venus runs the guest's Vulkan in virglrenderer's **render server**, a
separate program QEMU starts. To start it, QEMU forks, puts the child in a
process group of its own (`setpgid`) and runs the server. libvirt's sandbox
forbids both steps, so a Venus VM can't work under it as it is.

virt-oxide doesn't turn the sandbox off. **Set Up 3D Acceleration** installs
a small wrapper, `/usr/local/libexec/virt-oxide/usr/bin/qemu-system-x86_64`,
that runs QEMU with exactly the arguments libvirt gives it. A Venus VM runs
QEMU through the wrapper and carries a flag in its own XML
(`<qemu:env name='VIRT_OXIDE_SANDBOX_SPAWN' value='allow'/>`). For that VM
alone, the wrapper changes two rules:

- `spawn=deny` becomes `spawn=allow`
- `elevateprivileges=deny` becomes `elevateprivileges=allow`

`obsolete`, `resourcecontrol` and QEMU's own blocks stay. Other VMs, and the
host's `qemu.conf`, are untouched, and SELinux or AppArmor still confine the
VM. QEMU still runs as an unprivileged user, so `setuid` and friends can't
actually raise its privileges.

What is lost for a Venus VM:

- Code that escapes into QEMU can start programs, as far as SELinux or
  AppArmor let it. That is the step that turns most escapes into something
  useful to an attacker.
- The render server runs the host's GPU driver (Mesa, and the kernel's DRM
  driver behind it) on commands the guest writes. A bug in either is reachable
  from inside the VM.

## Who shouldn't use Venus

Don't use Venus for:

- **security research**: malware analysis, exploit work, fuzzing, CTFs
- guests you don't trust, or images from people you don't know
- anything where a VM escape would hurt

Use **Basic 2D** there, or pass a whole GPU through (see
[GPU passthrough and 3D](GPU-passthrough-and-3D)). **virgl** keeps the sandbox
whole but still runs the host's OpenGL driver on what the guest sends, so it
isn't a good fit for untrusted guests either.

Venus is fine for your own Linux desktops and games, where the guest is as
trusted as the host.

## Checking a VM

While a VM runs, see the sandbox its QEMU got:

```sh
ps -o args= -C qemu-system-x86_64 | grep -o -- '-sandbox [^ ]*'
```

A Venus VM shows `elevateprivileges=allow` and `spawn=allow`. Every other VM
shows libvirt's line unchanged.

## Undoing it

Switch the VM to **virgl** or **Basic 2D** under
**VM Settings > Display and GPU**. virt-oxide takes the wrapper and the flag
out of its XML, and it runs under libvirt's full sandbox again. To remove the
wrapper from the host once no VM uses Venus:

```sh
sudo rm -r /usr/local/libexec/virt-oxide
```

## Further reading

- [Seccomp BPF](https://docs.kernel.org/userspace-api/seccomp_filter.html),
  the Linux kernel documentation
- QEMU's `-sandbox` option, in
  [QEMU's invocation docs](https://www.qemu.org/docs/master/system/invocation.html)
- libvirt's [QEMU driver notes](https://libvirt.org/drvqemu.html), on sVirt and
  the other ways libvirt confines QEMU
- The guide's [Set Up 3D Acceleration](https://github.com/justawhitebloodcell/virt-oxide/blob/main/docs/guide.md#set-up-3d-acceleration)
  section
