# Reference log

Every behaviour virt-oxide copies from VMware Workstation, virt-manager or
virt-viewer, with the documentation it comes from. A change that claims to
match one of them adds its entry here in the same push
([R2](steering/reference-products.md)).

| Date | Product | Behaviour | Source |
| --- | --- | --- | --- |
| 2026-12-23 | VMware Workstation | No choice of display protocol: the console uses VMware's own. The nearest setting, Options > VNC Connections, adds a VNC server for other viewers, so it isn't copied | [Configure a virtual machine as a VNC server](https://docs.vmware.com/en/VMware-Workstation-Pro/17/com.vmware.ws.using.doc/GUID-C387CBCE-71B4-48AA-82C2-D14E29F54048.html) |
| 2026-12-23 | virt-manager | VM details: the Display page's Type switches SPICE and VNC (effective after a full power off), and the Video page picks the model (QXL, VGA, Virtio, …) | [Debugging VM graphical display issues](https://github.com/virt-manager/virt-manager/wiki/Debugging-VM-graphical-display-issues) |
| 2026-12-26 | VMware Workstation | New VM: the guest OS is picked as a type and then a version, and Other is for an OS that isn't listed. The docs give no layout, so virt-oxide keeps its common-OS chips and puts the type and version lists behind Other | [Create a New Virtual Machine on the Local Host](https://techdocs.broadcom.com/us/en/vmware-cis/desktop-hypervisors/workstation-pro/17-0/using-vmware-workstation-pro/creating-virtual-machines-in-workstation-user-guide/create-a-new-virtual-machine-on-the-local-host.html) |
| 2026-12-26 | VMware Workstation | Ctrl+Tab and Ctrl+Shift+Tab switch among tabs (VMware lists them for Windows hosts only; virt-oxide has them on Linux too). In full screen, Ctrl+Alt+Right and Ctrl+Alt+Left switch to the next and previous powered-on VM | [Workstation Pro 17.0 guide (PDF), Default Hot-Key Combinations, Table 4](https://techdocs.broadcom.com/content/dam/broadcom/techdocs/us/en/pdf/vmware/desktop-hypervisors/workstation/vmware-workstation-pro-17-0.pdf) |
