# Set Up 3D Acceleration

Most Linux distributions can't run Venus under libvirt out of the box, and
some can't run virgl either. **Set Up 3D Acceleration** checks a host for
what 3D needs and installs or configures what's missing. This page covers
how it gets root on the host, and how to run it by hand when it can't. For
what 3D needs in the guest, see [GPU passthrough and 3D](GPU-passthrough-and-3D).

## Opening it

- **Edit > Set Up 3D Acceleration…**
- **Set Up 3D on Host…** under the host checks in
  **VM Settings > Display and GPU**.
- It opens by itself when a VM won't power on because the host isn't ready
  for its 3D, and says why at the top.

The **Help** button in the wizard opens this page.

## The three steps

1. **Check** reads the host without changing anything and lists each item:
   ✓ ready, ● setup fixes this, ? setup makes sure (it can't be read without
   root), ✕ has to be fixed on the host by hand.
2. **Review** shows the shell script that fixes what's marked. Nothing runs
   until you click **Set Up**. **Copy Commands** puts the script on the
   clipboard.
3. **Done** reads the host again and shows what changed, or why setup
   stopped.

What the script installs and changes (QEMU's OpenGL display package,
virglrenderer's render server, Vulkan drivers, access to the GPU's render
node, the QEMU wrapper for Venus, and SELinux or AppArmor rules) is listed
in the guide's
[Set Up 3D Acceleration](https://github.com/justawhitebloodcell/virt-oxide/blob/main/docs/guide.md#set-up-3d-acceleration)
section. It never turns off libvirt's seccomp sandbox for the host; why that
matters for Venus is on [Venus and the QEMU sandbox](Venus-and-the-QEMU-sandbox).
Running the script again is safe: anything already in place is left as it
is.

## How it gets root

- **On this computer** (a `qemu:///system` connection) the script runs
  through `pkexec`, which shows your desktop's password prompt.
- **On a remote host** (a `qemu+ssh://` connection) virt-oxide runs
  `sudo -n sh` on the host over the same ssh login as the connection. The
  `-n` means sudo must not prompt: there is no terminal on the other end
  for you to type a password into.

So over ssh, setup only runs straight from the app when sudo on the host
doesn't ask your user for a password at all (a `NOPASSWD` rule in sudoers).
Otherwise it stops and says how to run it by hand.

## When sudo wants a password

If sudo on the host would ask for a password, setup stops on **Done** with:

> sudo on this host wants a password, which virt-oxide can't type over ssh.

On hosts with sudo-rs (the default sudo on Ubuntu 25.10 and later), older
versions of virt-oxide showed sudo-rs's own message instead,
`sudo: interactive authentication is required`. It means the same thing.

Run the setup in a terminal on this computer instead. The **Done** page
gives the exact command for your connection; it looks like this:

1. Click **Copy Commands**.
2. In a terminal, run:

   ```sh
   ssh -t USER@HOST 'sudo -v && sudo sh -c "$(cat)"'
   ```

   (with `-p PORT` and `-i KEYFILE` added when the connection uses them).
3. Type your password when sudo asks for it. Then paste the commands and
   press **Ctrl+D**. The script runs as root, prints a line starting with
   `==` for each thing it does, and ends with the host's new state.
4. Back in the wizard, click **Check Again**.

`sudo -v` asks for the password first, so the paste doesn't land in the
password prompt. `sudo sh -c "$(cat)"` then reads everything you paste until
Ctrl+D and runs it as one script, the same way the app would have.

If you'd rather work on the host directly (at its console, or in an ssh
session you already have open), the same works there without the `ssh`
part:

```sh
sudo -v && sudo sh -c "$(cat)"
```

On this computer, if you dismissed the password prompt or your desktop has
no polkit agent to show one, the same command works in a local terminal.

## Common problems

| What you see | What to do |
| --- | --- |
| Couldn't check this host. | The probe runs over ssh without root. Check that `ssh USER@HOST` works without a password prompt (a key or ssh-agent), as the connection itself needs. |
| sudo on this host wants a password | Run it by hand, as above. |
| An item stays ✕ after setup | That item can't be fixed by a script (for example a GPU without a render node, or a QEMU too old for Venus). Its line says what's missing. |
| Setup stopped with an error, naming the package manager | The host's package manager failed: often no network, a held lock, or a package your release doesn't have. Fix that on the host, then **Check Again**. |
