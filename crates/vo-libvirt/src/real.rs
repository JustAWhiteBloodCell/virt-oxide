//! [`Hypervisor`] backed by libvirt through the `virt` crate.

#[cfg(unix)]
use std::os::fd::FromRawFd;
use vo_vnc::socket::Socket;

use virt::connect::Connect;
use virt::domain::{Domain as VirtDomain, DomainState};
use virt::enumutil::Enum;
use virt::error::ErrorNumber;
use virt::stream::Stream;
use vo_model::PowerState;

use crate::tunnel::{self, SshTarget, TunnelError};
use crate::{
    DomainInfo, Graphics, Hypervisor, HypervisorError, Result, Screenshot, SnapshotInfo,
    SpiceSockets,
};
use crate::{HostNic, NetworkDef, NetworkInfo, Notify, PciDevice, PoolInfo, VolumeInfo};

pub struct LibvirtHypervisor {
    uri: String,
    conn: Connect,
    /// Domain event callbacks to deregister before the connection closes.
    callbacks: Vec<i32>,
    /// Node device event callbacks, likewise.
    device_callbacks: Vec<i32>,
}

impl Drop for LibvirtHypervisor {
    fn drop(&mut self) {
        // SAFETY: the connection is still open; the ids came from it.
        unsafe {
            for id in self.callbacks.drain(..) {
                virt::sys::virConnectDomainEventDeregisterAny(self.conn.as_ptr(), id);
            }
            for id in self.device_callbacks.drain(..) {
                virt::sys::virConnectNodeDeviceEventDeregisterAny(self.conn.as_ptr(), id);
            }
            virt::sys::virConnectUnregisterCloseCallback(self.conn.as_ptr(), Some(on_close));
        }
    }
}

/// Runs libvirt's default event loop on its own thread, once per process.
pub fn start_event_loop() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // SAFETY: called once, before any connection is opened by us.
        if unsafe { virt::sys::virEventRegisterDefaultImpl() } != 0 {
            return;
        }
        std::thread::Builder::new()
            .name("vo-libvirt-events".into())
            .spawn(|| {
                // SAFETY: the default implementation is registered above.
                while unsafe { virt::sys::virEventRunDefaultImpl() } == 0 {}
            })
            .expect("spawn libvirt event thread");
    });
}

unsafe extern "C" fn on_lifecycle(
    _conn: virt::sys::virConnectPtr,
    _dom: virt::sys::virDomainPtr,
    _event: std::os::raw::c_int,
    _detail: std::os::raw::c_int,
    opaque: *mut std::os::raw::c_void,
) -> std::os::raw::c_int {
    // SAFETY: opaque is a Box<Notify> made by `watch`, alive until
    // free_notify runs.
    let notify = unsafe { &*(opaque as *const Notify) };
    // Never unwind into C.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(notify));
    0
}

unsafe extern "C" fn on_device(
    _conn: virt::sys::virConnectPtr,
    _dev: virt::sys::virNodeDevicePtr,
    _event: std::os::raw::c_int,
    _detail: std::os::raw::c_int,
    opaque: *mut std::os::raw::c_void,
) {
    // SAFETY: as in on_lifecycle.
    let notify = unsafe { &*(opaque as *const Notify) };
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(notify));
}

unsafe extern "C" fn on_close(
    _conn: virt::sys::virConnectPtr,
    _reason: std::os::raw::c_int,
    opaque: *mut std::os::raw::c_void,
) {
    // SAFETY: as in on_lifecycle.
    let notify = unsafe { &*(opaque as *const Notify) };
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(notify));
}

unsafe extern "C" fn free_notify(opaque: *mut std::os::raw::c_void) {
    // SAFETY: libvirt calls this once, when the callback is gone.
    drop(unsafe { Box::from_raw(opaque as *mut Notify) });
}

// `Connect` closes itself on drop. A virConnect may be used from any one thread at a time; we move it to the
// host's worker thread and never share it.
unsafe impl Send for LibvirtHypervisor {}

impl LibvirtHypervisor {
    /// The volume at `path`, and the short-lived pool made to reach it
    /// when it is in none (destroy it when done).
    fn volume_at(
        &self,
        path: &str,
    ) -> Result<(
        virt::storage_vol::StorageVol,
        Option<virt::storage_pool::StoragePool>,
    )> {
        if let Ok(v) = self.conn.lookup_storage_vol_by_path(path) {
            return Ok((v, None));
        }
        let p = std::path::Path::new(path);
        let (Some(dir), Some(file)) = (
            p.parent()
                .and_then(|d| d.to_str())
                .filter(|d| !d.is_empty()),
            p.file_name().and_then(|f| f.to_str()),
        ) else {
            return Err(HypervisorError::Libvirt(format!(
                "{path} is not a file path"
            )));
        };
        let pool_xml = format!(
            "<pool type='dir'><name>virt-oxide-export-{}</name>\
             <target><path>{}</path></target></pool>",
            std::process::id(),
            xml_escape(dir)
        );
        let pool = self
            .conn
            .create_storage_pool_xml(&pool_xml, 0)
            .map_err(lv)?;
        match pool.lookup_storage_vol_by_name(file) {
            Ok(v) => Ok((v, Some(pool))),
            Err(e) => {
                let _ = pool.destroy();
                Err(lv(e))
            }
        }
    }

    pub fn open(uri: &str) -> Result<Self> {
        // Events and keepalives need the loop running before the
        // connection opens.
        start_event_loop();
        // libvirt prints every failed call to stderr by default. Errors
        // reach the user through our own results, so silence that.
        virt::error::clear_error_callback();
        let conn = Connect::open(Some(uri)).map_err(lv)?;
        // Notice a dead ssh host within ~30 s instead of at the next call.
        // Local drivers don't support keepalive; that's fine.
        let _ = conn.set_keep_alive(10, 3);
        Ok(Self {
            uri: uri.to_owned(),
            conn,
            callbacks: Vec::new(),
            device_callbacks: Vec::new(),
        })
    }

    fn lookup(&self, name: &str) -> Result<VirtDomain> {
        self.conn.lookup_domain_by_name(name).map_err(|e| {
            if e.code() == Enum::Known(ErrorNumber::NoDomain) {
                HypervisorError::NoSuchDomain(name.to_owned())
            } else {
                lv(e)
            }
        })
    }
}

fn lv(e: virt::error::Error) -> HypervisorError {
    HypervisorError::Libvirt(e.message().to_owned())
}

fn power_state(dom: &VirtDomain) -> Result<PowerState> {
    let (state, _reason) = dom.state().map_err(lv)?;
    Ok(match state {
        Enum::Known(DomainState::Running | DomainState::Blocked) => PowerState::Running,
        Enum::Known(DomainState::Paused) => PowerState::Paused,
        Enum::Known(DomainState::PMSuspended) => PowerState::Suspended,
        Enum::Known(DomainState::Crashed) => PowerState::Crashed,
        _ => PowerState::ShutOff,
    })
}

impl Hypervisor for LibvirtHypervisor {
    fn uri(&self) -> &str {
        &self.uri
    }

    fn list_domains(&self) -> Result<Vec<DomainInfo>> {
        let domains = self.conn.list_all_domains(0).map_err(lv)?;
        let mut out = domains
            .iter()
            .map(|d| {
                Ok(DomainInfo {
                    name: d.name().map_err(lv)?,
                    uuid: d.uuid_string().ok(),
                    state: power_state(d)?,
                    autostart: d.autostart().unwrap_or(false),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    fn domain_xml(&self, name: &str) -> Result<String> {
        self.lookup(name)?
            .xml_desc(virt::sys::VIR_DOMAIN_XML_INACTIVE)
            .map_err(lv)
    }

    fn state(&self, name: &str) -> Result<PowerState> {
        power_state(&self.lookup(name)?)
    }

    fn define_xml(&mut self, xml: &str) -> Result<()> {
        self.conn.define_domain_xml(xml).map(|_| ()).map_err(lv)
    }

    fn undefine(&mut self, name: &str) -> Result<()> {
        // Drop snapshot and managed-save metadata (libvirt refuses otherwise)
        // but keep the NVRAM file, so nothing on disk is deleted.
        // Drivers without NVRAM support (bhyve, the test driver) reject
        // KEEP_NVRAM, so retry without it; that never deletes NVRAM either.
        let flags = virt::sys::VIR_DOMAIN_UNDEFINE_SNAPSHOTS_METADATA
            | virt::sys::VIR_DOMAIN_UNDEFINE_MANAGED_SAVE;
        let dom = self.lookup(name)?;
        dom.undefine_flags(flags | virt::sys::VIR_DOMAIN_UNDEFINE_KEEP_NVRAM)
            .or_else(|_| dom.undefine_flags(flags))
            .map_err(lv)
    }

    fn start(&mut self, name: &str) -> Result<()> {
        self.lookup(name)?.create().map(|_| ()).map_err(lv)
    }

    fn shutdown(&mut self, name: &str) -> Result<()> {
        self.lookup(name)?.shutdown().map(|_| ()).map_err(lv)
    }

    fn destroy(&mut self, name: &str) -> Result<()> {
        self.lookup(name)?.destroy().map(|_| ()).map_err(lv)
    }

    fn reboot(&mut self, name: &str) -> Result<()> {
        // Default method: ACPI or the guest agent, whichever the guest takes.
        self.lookup(name)?.reboot(0).map(|_| ()).map_err(lv)
    }

    fn reset(&mut self, name: &str) -> Result<()> {
        self.lookup(name)?.reset().map(|_| ()).map_err(lv)
    }

    fn open_serial(&self, name: &str) -> Result<vo_vnc::socket::Socket> {
        use std::io::{Read, Write};
        use std::sync::Arc;
        let dom = self.lookup(name)?;
        if !matches!(power_state(&dom)?, PowerState::Running | PowerState::Paused) {
            return Err(HypervisorError::NotRunning(name.to_owned()));
        }
        let stream = Arc::new(virt::stream::Stream::new(&self.conn, 0).map_err(lv)?);
        // FORCE takes the console from another client (virsh console).
        dom.open_console(None, &stream, virt::sys::VIR_DOMAIN_CONSOLE_FORCE)
            .map_err(lv)?;
        let (ours, theirs) =
            vo_vnc::socket::pair().map_err(|e| HypervisorError::Libvirt(e.to_string()))?;
        let mut to_ui = theirs
            .try_clone()
            .map_err(|e| HypervisorError::Libvirt(e.to_string()))?;
        let mut from_ui = theirs;
        let rx = Arc::clone(&stream);
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = rx.recv(&mut buf) {
                if n <= 0 || to_ui.write_all(&buf[..n as usize]).is_err() {
                    break;
                }
            }
            let _ = to_ui.shutdown(std::net::Shutdown::Both);
        });
        std::thread::spawn(move || {
            let mut buf = [0u8; 1024];
            while let Ok(n) = from_ui.read(&mut buf) {
                if n == 0 || stream.send(&buf[..n]).is_err() {
                    break;
                }
            }
            if let Ok(s) = Arc::try_unwrap(stream) {
                let _ = s.abort();
            }
        });
        Ok(ours)
    }

    fn stats(&self, name: &str) -> Result<crate::DomainStats> {
        let d = self.lookup(name)?;
        let at_ns = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |t| t.as_nanos() as u64);
        let info = d.info().map_err(lv)?;
        // With a balloon driver the guest says what it uses.
        let memory_used_kib = d.memory_stats(0).ok().and_then(|stats| {
            let tag = |t| stats.iter().find(|s| s.tag == t).map(|s| s.val);
            let available = tag(virt::sys::VIR_DOMAIN_MEMORY_STAT_AVAILABLE)?;
            let usable = tag(virt::sys::VIR_DOMAIN_MEMORY_STAT_USABLE)?;
            Some(available.saturating_sub(usable))
        });
        let mut s = crate::DomainStats {
            at_ns,
            cpu_ns: info.cpu_time,
            vcpus: info.nr_virt_cpu,
            memory_kib: info.memory,
            memory_used_kib,
            ..Default::default()
        };
        // The live definition names each disk's and adapter's device.
        let live = d.xml_desc(0).map_err(lv)?;
        let root = xmltree::Element::parse(live.as_bytes())
            .map_err(|e| HypervisorError::Libvirt(e.to_string()))?;
        let devices = root
            .get_child("devices")
            .into_iter()
            .flat_map(|d| d.children.iter().filter_map(|n| n.as_element()));
        for dev in devices {
            let target = dev
                .get_child("target")
                .and_then(|t| t.attributes.get("dev"))
                .cloned();
            let Some(target) = target else { continue };
            match dev.name.as_str() {
                "disk" => {
                    if let Ok(b) = d.block_stats(&target) {
                        s.disk_read += b.rd_bytes.max(0) as u64;
                        s.disk_write += b.wr_bytes.max(0) as u64;
                    }
                }
                "interface" => {
                    if let Ok(i) = d.interface_stats(&target) {
                        s.net_rx += i.rx_bytes.max(0) as u64;
                        s.net_tx += i.tx_bytes.max(0) as u64;
                    }
                }
                _ => {}
            }
        }
        Ok(s)
    }

    fn live_domain_xml(&self, name: &str) -> Result<String> {
        self.lookup(name)?.xml_desc(0).map_err(lv)
    }

    fn update_device_live(&mut self, name: &str, xml: &str) -> Result<()> {
        self.lookup(name)?
            .update_device_flags(xml, virt::sys::VIR_DOMAIN_AFFECT_LIVE)
            .map_err(lv)
    }

    fn attach_device_live(&mut self, name: &str, xml: &str) -> Result<()> {
        self.lookup(name)?
            .attach_device_flags(xml, virt::sys::VIR_DOMAIN_AFFECT_LIVE)
            .map_err(lv)
    }

    fn detach_device_live(&mut self, name: &str, xml: &str) -> Result<()> {
        self.lookup(name)?
            .detach_device_flags(xml, virt::sys::VIR_DOMAIN_AFFECT_LIVE)
            .map_err(lv)
    }

    fn set_memory_live(&mut self, name: &str, kib: u64) -> Result<()> {
        self.lookup(name)?
            .set_memory_flags(kib, virt::sys::VIR_DOMAIN_MEM_LIVE)
            .map(|_| ())
            .map_err(lv)
    }

    fn set_usb_hostdev(&mut self, name: &str, vendor: u16, product: u16, on: bool) -> Result<()> {
        let d = self.lookup(name)?;
        let xml = format!(
            "<hostdev mode='subsystem' type='usb' managed='yes'><source>\
             <vendor id='0x{vendor:04x}'/><product id='0x{product:04x}'/></source></hostdev>"
        );
        let mut flags = virt::sys::VIR_DOMAIN_AFFECT_CONFIG;
        if d.is_active().map_err(lv)? {
            flags |= virt::sys::VIR_DOMAIN_AFFECT_LIVE;
        }
        if on {
            d.attach_device_flags(&xml, flags).map_err(lv)
        } else {
            d.detach_device_flags(&xml, flags).map_err(lv)
        }
    }

    fn set_autostart(&mut self, name: &str, on: bool) -> Result<()> {
        self.lookup(name)?.set_autostart(on).map(|_| ()).map_err(lv)
    }

    fn rename(&mut self, name: &str, new_name: &str) -> Result<()> {
        self.lookup(name)?.rename(new_name, 0).map_err(lv)
    }

    fn copy_volume_at(&mut self, path: &str, new_name: &str) -> Result<String> {
        use virt::storage_vol::StorageVol;
        let src = self.conn.lookup_storage_vol_by_path(path).map_err(lv)?;
        let file = src.name().map_err(lv)?;
        // The pool holding it: libvirt's Rust binding has no lookup by
        // volume, so ask each pool for the file and compare paths.
        let pools = self.conn.list_all_storage_pools(0).map_err(lv)?;
        let pool = pools
            .into_iter()
            .find(|p| {
                p.lookup_storage_vol_by_name(&file)
                    .and_then(|v| v.path())
                    .is_ok_and(|p| p == path)
            })
            .ok_or_else(|| HypervisorError::Libvirt(format!("{path} is in no storage pool")))?;
        let capacity = src.info().map_err(lv)?.capacity;
        let format = src
            .xml_desc(0)
            .ok()
            .and_then(|x| {
                let el = xmltree::Element::parse(x.as_bytes()).ok()?;
                let f = el.get_child("target")?.get_child("format")?;
                f.attributes.get("type").cloned()
            })
            .unwrap_or_else(|| "qcow2".into());
        let xml = format!(
            "<volume><name>{}</name><capacity unit='bytes'>{capacity}</capacity>\
             <target><format type='{}'/></target></volume>",
            xml_escape(new_name),
            xml_escape(&format)
        );
        let vol = StorageVol::create_xml_from(&pool, &xml, &src, 0).map_err(lv)?;
        vol.path().map_err(lv)
    }

    fn download_volume_at(&mut self, path: &str, dest: &std::path::Path) -> Result<()> {
        use std::io::{Seek, SeekFrom, Write};
        let (vol, transient) = self.volume_at(path)?;
        let result = (|| {
            let io =
                |e: std::io::Error| HypervisorError::Libvirt(format!("{}: {e}", dest.display()));
            let mut out = std::fs::File::create(dest).map_err(io)?;
            let stream = Stream::new(&self.conn, 0).map_err(lv)?;
            vol.download(&stream, 0, 0, 0).map_err(lv)?;
            let mut buf = vec![0u8; 1 << 20];
            let mut len = 0u64;
            loop {
                let n = match stream.recv(&mut buf) {
                    Ok(n) => n,
                    Err(e) => {
                        let _ = stream.abort();
                        return Err(lv(e));
                    }
                };
                if n <= 0 {
                    break;
                }
                let chunk = &buf[..n as usize];
                // Zeros become a hole, as they are in a sparse image.
                if chunk.iter().all(|&b| b == 0) {
                    out.seek(SeekFrom::Current(n as i64)).map_err(io)?;
                } else {
                    out.write_all(chunk).map_err(io)?;
                }
                len += n as u64;
            }
            stream.finish().map_err(lv)?;
            out.set_len(len).map_err(io)?;
            out.flush().map_err(io)
        })();
        if let Some(p) = transient {
            let _ = p.destroy();
        }
        if result.is_err() {
            let _ = std::fs::remove_file(dest);
        }
        result
    }

    fn delete_volume_at(&mut self, path: &str) -> Result<()> {
        let v = self.conn.lookup_storage_vol_by_path(path).map_err(lv)?;
        v.delete(0).map_err(lv)
    }

    fn zfs_snapshots(&self, path: &str) -> Result<Vec<String>> {
        let Some(dataset) = crate::zvol_dataset(path) else {
            return Ok(Vec::new());
        };
        // Read-only: names only, this zvol's own snapshots, oldest first.
        let quoted = format!("'{}'", dataset.replace('\'', r"'\''"));
        let out = crate::freebsd::run_on_host(
            &self.uri,
            &format!("zfs list -H -o name -t snapshot -s creation -d 1 {quoted}"),
        )
        .map_err(|e| HypervisorError::Libvirt(e.to_string()))?;
        Ok(out
            .lines()
            .filter_map(|l| l.trim().split_once('@').map(|(_, s)| s.to_owned()))
            .collect())
    }

    fn pause(&mut self, name: &str) -> Result<()> {
        self.lookup(name)?.suspend().map(|_| ()).map_err(lv)
    }

    fn resume(&mut self, name: &str) -> Result<()> {
        self.lookup(name)?.resume().map(|_| ()).map_err(lv)
    }

    fn domain_capabilities(&self) -> Result<String> {
        // The host's own architecture: an aarch64 host has no q35, and
        // often no x86 QEMU to answer for x86_64.
        let (arch, machine) = self
            .conn
            .capabilities()
            .map(|c: String| crate::domcaps_target(&c))
            .unwrap_or_else(|_| ("x86_64".into(), Some("q35")));
        // KVM's capabilities when the host has it, else emulation's (TCG).
        self.conn
            .domain_capabilities(None, Some(&arch), machine, Some("kvm"), 0)
            .or_else(|_| {
                self.conn
                    .domain_capabilities(None, Some(&arch), machine, None, 0)
            })
            .map_err(lv)
    }

    fn create_snapshot(&mut self, name: &str, snapshot: &str, description: &str) -> Result<()> {
        let dom = self.lookup(name)?;
        // Internal snapshots live inside the qcow2 files, like VMware's.
        // QEMU can't take them of UEFI VMs (the NVRAM is a raw pflash) or
        // raw disks, so those get external overlays instead.
        let internal = format!(
            "<domainsnapshot><name>{}</name><description>{}</description></domainsnapshot>",
            xml_escape(snapshot),
            xml_escape(description)
        );
        let live = dom.xml_desc(0).map_err(lv)?;
        let pflash = live.contains("type='pflash'") || live.contains("type=\"pflash\"");
        let first = if pflash {
            HypervisorError::Libvirt("internal snapshots of UEFI VMs are not supported".into())
        } else {
            match dom.create_snapshot_xml(&internal, 0) {
                Ok(_) => return Ok(()),
                Err(e) => lv(e),
            }
        };
        let running = matches!(power_state(&dom)?, PowerState::Running | PowerState::Paused);
        let external = crate::external_snapshot_xml(&live, snapshot, description, running)
            .map_err(|_| first.clone())?;
        dom.create_snapshot_xml(&external, 0)
            .map(|_| ())
            .map_err(|e| match first {
                HypervisorError::Libvirt(f) => {
                    HypervisorError::Libvirt(format!("{f}; external snapshot: {}", e.message()))
                }
                other => other,
            })
    }

    fn snapshots(&self, name: &str) -> Result<Vec<SnapshotInfo>> {
        let dom = self.lookup(name)?;
        let mut out = dom
            .list_all_snapshots(0)
            .map_err(lv)?
            .iter()
            .map(|s| SnapshotInfo::from_xml(&s.xml_desc(0).map_err(lv)?))
            .collect::<Result<Vec<_>>>()?;
        out.sort_by(|a, b| (a.created, &a.name).cmp(&(b.created, &b.name)));
        Ok(out)
    }

    fn current_snapshot(&self, name: &str) -> Result<Option<String>> {
        let dom = self.lookup(name)?;
        // libvirt reports "no current snapshot" as an error.
        if dom.num_snapshots(0).map_err(lv)? == 0 {
            return Ok(None);
        }
        Ok(dom.current_snapshot(0).and_then(|s| s.name()).ok())
    }

    fn revert_snapshot(&mut self, name: &str, snapshot: &str) -> Result<()> {
        let dom = self.lookup(name)?;
        let snap = VirtDomain::lookup_snapshot_by_name(&dom, snapshot, 0).map_err(lv)?;
        snap.revert(0).map_err(lv)
    }

    fn delete_snapshot(&mut self, name: &str, snapshot: &str, children: bool) -> Result<()> {
        let dom = self.lookup(name)?;
        let snap = VirtDomain::lookup_snapshot_by_name(&dom, snapshot, 0).map_err(lv)?;
        if children {
            // libvirt can't delete external snapshots with DELETE_CHILDREN,
            // so go one at a time, deepest first.
            let all = self.snapshots(name)?;
            let mut order = Vec::new();
            descendants_deepest_first(&all, snapshot, &mut order);
            for child in order {
                VirtDomain::lookup_snapshot_by_name(&dom, &child, 0)
                    .and_then(|s| s.delete(0))
                    .map_err(lv)?;
            }
        }
        snap.delete(0).map_err(lv)
    }

    fn screenshot(&self, name: &str) -> Result<Screenshot> {
        let dom = self.lookup(name)?;
        // QEMU refuses for a stopped VM; some drivers don't, so check first.
        if !matches!(power_state(&dom)?, PowerState::Running | PowerState::Paused) {
            return Err(HypervisorError::NotRunning(name.to_owned()));
        }
        let stream = Stream::new(&self.conn, 0).map_err(lv)?;
        let mime = match dom.screenshot(&stream, 0, 0) {
            Ok(mime) => mime,
            // bhyve: read a frame from the VM's VNC display instead.
            Err(e) if e.code() == Enum::Known(ErrorNumber::NoSupport) => {
                let _ = stream.abort();
                return match self.open_graphics(name)? {
                    Graphics::Vnc(s) => crate::screenshot_over_vnc(s),
                    Graphics::Spice(_) => Err(HypervisorError::Libvirt(
                        "this driver can't take screenshots of a SPICE display".into(),
                    )),
                };
            }
            Err(e) => return Err(lv(e)),
        };
        let mut data = Vec::new();
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            let n = stream.recv(&mut buf).map_err(lv)?;
            if n <= 0 {
                break;
            }
            data.extend_from_slice(&buf[..n as usize]);
            if data.len() > MAX_SCREENSHOT {
                return Err(HypervisorError::Libvirt("screenshot is too large".into()));
            }
        }
        stream.finish().map_err(lv)?;
        Ok(Screenshot { mime, data })
    }

    fn open_graphics(&self, name: &str) -> Result<Graphics> {
        let dom = self.lookup(name)?;
        if !matches!(power_state(&dom)?, PowerState::Running | PowerState::Paused) {
            return Err(HypervisorError::NotRunning(name.to_owned()));
        }
        // VNC if the VM has it (simplest, and what we know best), else
        // SPICE. A VM can have SPICE first, so go by index.
        let live = dom.xml_desc(0).map_err(lv)?;
        // bhyve can't hand over the display socket; its VNC server is a
        // TCP port on this machine.
        if self.uri.starts_with("bhyve:") {
            let (address, port) = tunnel::vnc_address(&live).map_err(tunnel_err)?;
            return tunnel::open_tcp(&address, port)
                .map(Graphics::Vnc)
                .map_err(tunnel_err);
        }
        let parsed = vo_model::Domain::parse(&live).ok();
        // A display with no video card behind it connects but never shows
        // a picture.
        if parsed
            .as_ref()
            .is_some_and(|d| d.video_model().as_deref() == Some("none"))
        {
            return Err(HypervisorError::NoVideo(name.to_owned()));
        }
        let displays = parsed.map(|d| d.displays()).unwrap_or_default();
        let pick = |kind: &str| displays.iter().position(|k| k == kind);
        let (kind, index) = match (pick("vnc"), pick("spice")) {
            (Some(i), _) => ("vnc", i),
            (None, Some(i)) => ("spice", i),
            (None, None) => {
                return Err(HypervisorError::NoVncDisplay {
                    name: name.to_owned(),
                    kind: displays.first().cloned().unwrap_or_default(),
                });
            }
        };
        // Sound has a channel of its own, there when the VM has a sound card.
        let sound = crate::has_sound_card(&live);
        // File descriptors can't cross ssh: tunnel to the port QEMU
        // picked (it's in the live XML) instead, one tunnel per socket.
        if let Some(ssh) = SshTarget::from_uri(&self.uri) {
            let (address, port) = tunnel::display_address(&live, kind).map_err(tunnel_err)?;
            let open = || tunnel::open_tunnel(&ssh, &address, port).map_err(tunnel_err);
            return Ok(if kind == "vnc" {
                Graphics::Vnc(open()?)
            } else {
                Graphics::Spice(SpiceSockets {
                    main: open()?,
                    display: open()?,
                    inputs: open()?,
                    cursor: open()?,
                    playback: sound.then(open).transpose()?,
                    local: false,
                    render_node: None,
                })
            });
        }
        // libvirt connects to QEMU's display for us and hands over the
        // socket; SKIPAUTH spares us the password. SPICE wants one
        // socket per channel, so ask four times.
        let open = || -> Result<Socket> {
            let fd = dom
                .open_graphics_fd(index as u32, virt::sys::VIR_DOMAIN_OPEN_GRAPHICS_SKIPAUTH)
                .map_err(lv)?;
            // SAFETY: libvirt gives us a new descriptor that nothing else owns.
            #[cfg(unix)]
            return Ok(unsafe { Socket::from_raw_fd(fd as i32) });
            #[cfg(not(unix))]
            {
                let _ = fd;
                Err(HypervisorError::Libvirt(
                    "libvirt can't hand a display to this system; use a remote host over ssh"
                        .into(),
                ))
            }
        };
        Ok(if kind == "vnc" {
            Graphics::Vnc(open()?)
        } else {
            Graphics::Spice(SpiceSockets {
                main: open()?,
                display: open()?,
                inputs: open()?,
                cursor: open()?,
                playback: sound.then(open).transpose()?,
                local: true,
                render_node: vo_model::Domain::parse(&live)
                    .ok()
                    .filter(|d| d.spice_gl())
                    .and_then(|d| d.display3d().render_node),
            })
        })
    }

    fn networks(&self) -> Result<Vec<NetworkInfo>> {
        let mut out = Vec::new();
        for n in self.conn.list_all_networks(0).map_err(lv)? {
            out.push(NetworkInfo {
                name: n.name().map_err(lv)?,
                active: n.is_active().map_err(lv)?,
            });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    fn network(&self, name: &str) -> Result<NetworkDef> {
        let n = self.conn.lookup_network_by_name(name).map_err(lv)?;
        Ok(NetworkDef {
            // The test driver rejects INACTIVE; its live XML is the same.
            xml: n
                .xml_desc(virt::sys::VIR_NETWORK_XML_INACTIVE)
                .or_else(|_| n.xml_desc(0))
                .map_err(lv)?,
            active: n.is_active().map_err(lv)?,
            autostart: n.autostart().map_err(lv)?,
        })
    }

    fn define_network(&mut self, xml: &str) -> Result<()> {
        self.conn.define_network_xml(xml).map(|_| ()).map_err(lv)
    }

    fn start_network(&mut self, name: &str) -> Result<()> {
        self.conn
            .lookup_network_by_name(name)
            .and_then(|n| n.create())
            .map_err(lv)
    }

    fn stop_network(&mut self, name: &str) -> Result<()> {
        self.conn
            .lookup_network_by_name(name)
            .and_then(|n| n.destroy())
            .map_err(lv)
    }

    fn undefine_network(&mut self, name: &str) -> Result<()> {
        self.conn
            .lookup_network_by_name(name)
            .and_then(|n| n.undefine())
            .map_err(lv)
    }

    fn set_network_autostart(&mut self, name: &str, on: bool) -> Result<()> {
        self.conn
            .lookup_network_by_name(name)
            .and_then(|n| n.set_autostart(on))
            .map_err(lv)
    }

    fn update_network_dhcp_host(&mut self, name: &str, host: &str, add: bool) -> Result<()> {
        let n = self.conn.lookup_network_by_name(name).map_err(lv)?;
        let mut flags = virt::sys::VIR_NETWORK_UPDATE_AFFECT_CONFIG;
        if n.is_active().map_err(lv)? {
            flags |= virt::sys::VIR_NETWORK_UPDATE_AFFECT_LIVE;
        }
        let cmd = if add {
            virt::sys::VIR_NETWORK_UPDATE_COMMAND_ADD_LAST
        } else {
            virt::sys::VIR_NETWORK_UPDATE_COMMAND_DELETE
        };
        n.update(
            cmd,
            virt::sys::VIR_NETWORK_SECTION_IP_DHCP_HOST,
            -1,
            host,
            flags,
        )
        .map_err(lv)
    }

    fn host_pci_devices(&self) -> Result<Vec<PciDevice>> {
        let flags = virt::sys::VIR_CONNECT_LIST_NODE_DEVICES_CAP_PCI_DEV
            | virt::sys::VIR_CONNECT_LIST_NODE_DEVICES_CAP_DRM;
        let xmls: Vec<String> = self
            .conn
            .list_all_node_devices(flags)
            .map_err(lv)?
            .into_iter()
            .filter_map(|d| d.xml_desc(0).ok())
            .collect();
        Ok(crate::parse_node_devices(&xmls))
    }

    fn hypervisor_version(&self) -> Result<u64> {
        self.conn.hyp_version().map(u64::from).map_err(lv)
    }

    fn host_memory_kib(&self) -> Result<u64> {
        self.conn.node_info().map(|n| n.memory).map_err(lv)
    }

    fn host_usb_devices(&self) -> Result<Vec<crate::UsbDevice>> {
        let xmls: Vec<String> = self
            .conn
            .list_all_node_devices(virt::sys::VIR_CONNECT_LIST_NODE_DEVICES_CAP_USB_DEV)
            .map_err(lv)?
            .into_iter()
            .filter_map(|d| d.xml_desc(0).ok())
            .collect();
        Ok(crate::parse_usb_devices(&xmls))
    }

    fn network_notes(&self) -> Vec<String> {
        if !self.uri.starts_with("bhyve") {
            return Vec::new();
        }
        crate::freebsd::run_on_host(&self.uri, crate::freebsd::PF_CHECK)
            .ok()
            .and_then(|out| crate::freebsd::pf_issue(&out))
            .map(|i| vec![i.to_string()])
            .unwrap_or_default()
    }

    fn host_nics(&self) -> Result<Vec<HostNic>> {
        // bhyve has no node devices: ask the host's ifconfig.
        if self.uri.starts_with("bhyve") {
            return crate::freebsd::run_on_host(&self.uri, "ifconfig")
                .map(|t| crate::freebsd::parse_ifconfig(&t))
                .map_err(|e| HypervisorError::Libvirt(e.to_string()));
        }
        let devs = self
            .conn
            .list_all_node_devices(virt::sys::VIR_CONNECT_LIST_NODE_DEVICES_CAP_NET)
            .map_err(lv)?;
        let mut out = Vec::new();
        for d in devs {
            let Ok(xml) = d.xml_desc(0) else { continue };
            let Ok(root) = xmltree::Element::parse(xml.as_bytes()) else {
                continue;
            };
            let text = |e: Option<&xmltree::Element>| {
                e.and_then(|e| e.get_text()).map(|t| t.trim().to_owned())
            };
            let cap = root.get_child("capability");
            let Some(name) = text(cap.and_then(|c| c.get_child("interface"))) else {
                continue;
            };
            if name == "lo" {
                continue;
            }
            let path = text(root.get_child("path")).unwrap_or_default();
            out.push(HostNic {
                name,
                mac: text(cap.and_then(|c| c.get_child("address"))),
                physical: !path.contains("/virtual/"),
            });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    fn storage_pools(&self) -> Result<Vec<PoolInfo>> {
        let mut out = Vec::new();
        for p in self.conn.list_all_storage_pools(0).map_err(lv)? {
            let xml = p.xml_desc(0).map_err(lv)?;
            let path = xmltree::Element::parse(xml.as_bytes())
                .ok()
                .and_then(|root| {
                    let t = root.get_child("target")?.get_child("path")?;
                    t.get_text().map(|s| s.trim().to_owned())
                })
                .filter(|p| !p.is_empty());
            let kind = xmltree::Element::parse(xml.as_bytes())
                .ok()
                .and_then(|root| root.attributes.get("type").cloned())
                .unwrap_or_default();
            let info = p.info().ok();
            out.push(PoolInfo {
                name: p.name().map_err(lv)?,
                active: p.is_active().map_err(lv)?,
                path,
                available: info.as_ref().map_or(0, |i| i.available),
                capacity: info.as_ref().map_or(0, |i| i.capacity),
                allocation: info.as_ref().map_or(0, |i| i.allocation),
                kind,
            });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    fn create_volume(
        &mut self,
        pool: &str,
        name: &str,
        capacity: u64,
        format: &str,
    ) -> Result<String> {
        let p = self.conn.lookup_storage_pool_by_name(pool).map_err(lv)?;
        let xml = format!(
            "<volume><name>{}</name><capacity unit='bytes'>{capacity}</capacity>\
             <target><format type='{}'/></target></volume>",
            xml_escape(name),
            xml_escape(format)
        );
        let vol = virt::storage_vol::StorageVol::create_xml(&p, &xml, 0).map_err(lv)?;
        vol.path().map_err(lv)
    }

    fn ensure_dir_pool(&mut self, name: &str, dir: &str) -> Result<()> {
        let pool = match self.conn.lookup_storage_pool_by_name(name) {
            Ok(p) => p,
            Err(_) => {
                let xml = format!(
                    "<pool type='dir'><name>{}</name><target><path>{}</path></target></pool>",
                    xml_escape(name),
                    xml_escape(dir)
                );
                let p = self.conn.define_storage_pool_xml(&xml, 0).map_err(lv)?;
                // Makes the directory if it isn't there.
                p.build(0).map_err(lv)?;
                p
            }
        };
        if !pool.is_active().map_err(lv)? {
            pool.create(0).map_err(lv)?;
        }
        // A pool virt-oxide relies on comes back after the host restarts.
        if !pool.autostart().unwrap_or(true) {
            pool.set_autostart(true).map_err(lv)?;
        }
        Ok(())
    }

    fn volumes(&self, pool: &str) -> Result<Vec<VolumeInfo>> {
        let p = self.conn.lookup_storage_pool_by_name(pool).map_err(lv)?;
        // Pick up files copied in by hand; the test driver can't refresh.
        let _ = p.refresh(0);
        let mut out = Vec::new();
        for v in p.list_all_volumes(0).map_err(lv)? {
            let xml = v.xml_desc(0).map_err(lv)?;
            let root = xmltree::Element::parse(xml.as_bytes())
                .map_err(|e| HypervisorError::Libvirt(e.to_string()))?;
            let bytes = |tag: &str| {
                root.get_child(tag)
                    .and_then(|e| e.get_text())
                    .and_then(|t| t.trim().parse::<u64>().ok())
                    .unwrap_or(0)
            };
            let format = root
                .get_child("target")
                .and_then(|t| t.get_child("format"))
                .and_then(|f| f.attributes.get("type").cloned())
                .unwrap_or_default();
            out.push(VolumeInfo {
                name: v.name().map_err(lv)?,
                path: v.path().map_err(lv)?,
                format,
                capacity: bytes("capacity"),
                allocation: bytes("allocation"),
            });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    fn delete_volume(&mut self, pool: &str, name: &str) -> Result<()> {
        let p = self.conn.lookup_storage_pool_by_name(pool).map_err(lv)?;
        let v = p.lookup_storage_vol_by_name(name).map_err(lv)?;
        v.delete(0).map_err(lv)
    }

    fn resize_volume(&mut self, pool: &str, name: &str, capacity: u64) -> Result<()> {
        let p = self.conn.lookup_storage_pool_by_name(pool).map_err(lv)?;
        let v = p.lookup_storage_vol_by_name(name).map_err(lv)?;
        v.resize(capacity, 0).map_err(lv)
    }

    fn copy_volume(
        &mut self,
        pool: &str,
        name: &str,
        new_name: &str,
        format: &str,
    ) -> Result<String> {
        use virt::storage_vol::StorageVol;
        let p = self.conn.lookup_storage_pool_by_name(pool).map_err(lv)?;
        let src = p.lookup_storage_vol_by_name(name).map_err(lv)?;
        let capacity = src.info().map_err(lv)?.capacity;
        let xml = format!(
            "<volume><name>{}</name><capacity unit='bytes'>{capacity}</capacity>\
             <target><format type='{}'/></target></volume>",
            xml_escape(new_name),
            xml_escape(format)
        );
        let vol = StorageVol::create_xml_from(&p, &xml, &src, 0).map_err(lv)?;
        vol.path().map_err(lv)
    }

    fn import_volume(
        &mut self,
        pool: &str,
        name: &str,
        source: &str,
        format: &str,
    ) -> Result<String> {
        use virt::storage_vol::StorageVol;
        let dest = self.conn.lookup_storage_pool_by_name(pool).map_err(lv)?;
        // libvirt clones (and converts) volume to volume. A source outside
        // every pool gets a short-lived pool for its directory.
        let mut transient = None;
        let src = match self.conn.lookup_storage_vol_by_path(source) {
            Ok(v) => v,
            Err(_) => {
                let dir = std::path::Path::new(source)
                    .parent()
                    .and_then(|d| d.to_str())
                    .filter(|d| !d.is_empty())
                    .ok_or_else(|| {
                        HypervisorError::Libvirt(format!("{source} is not a file path"))
                    })?;
                let pool_xml = format!(
                    "<pool type='dir'><name>virt-oxide-import-{}</name>\
                     <target><path>{}</path></target></pool>",
                    std::process::id(),
                    xml_escape(dir)
                );
                let p = self
                    .conn
                    .create_storage_pool_xml(&pool_xml, 0)
                    .map_err(lv)?;
                let file = std::path::Path::new(source)
                    .file_name()
                    .and_then(|f| f.to_str())
                    .unwrap_or_default();
                let found = p.lookup_storage_vol_by_name(file).map_err(lv);
                transient = Some(p);
                match found {
                    Ok(v) => v,
                    Err(e) => {
                        if let Some(p) = &transient {
                            let _ = p.destroy();
                        }
                        return Err(e);
                    }
                }
            }
        };
        let result = src
            .info()
            .map_err(lv)
            .and_then(|info| {
                let xml = format!(
                    "<volume><name>{}</name><capacity unit='bytes'>{}</capacity>\
                     <target><format type='{}'/></target></volume>",
                    xml_escape(name),
                    info.capacity,
                    xml_escape(format)
                );
                StorageVol::create_xml_from(&dest, &xml, &src, 0).map_err(lv)
            })
            .and_then(|v| v.path().map_err(lv));
        if let Some(p) = transient {
            let _ = p.destroy();
        }
        result
    }

    fn watch(&mut self, notify: Notify) -> bool {
        let notify = std::sync::Arc::new(notify);
        let boxed = |n: &std::sync::Arc<Notify>| {
            let n = n.clone();
            let f: Notify = Box::new(move || n());
            Box::into_raw(Box::new(f)) as *mut std::os::raw::c_void
        };
        type Lifecycle = unsafe extern "C" fn(
            virt::sys::virConnectPtr,
            virt::sys::virDomainPtr,
            std::os::raw::c_int,
            std::os::raw::c_int,
            *mut std::os::raw::c_void,
        ) -> std::os::raw::c_int;
        type Generic = unsafe extern "C" fn(
            virt::sys::virConnectPtr,
            virt::sys::virDomainPtr,
            *mut std::os::raw::c_void,
        );
        let opaque = boxed(&notify);
        // SAFETY: libvirt calls a LIFECYCLE callback with the lifecycle
        // signature; the generic type is only how the API passes it.
        // opaque is freed by free_notify.
        let id = unsafe {
            let cb = std::mem::transmute::<Lifecycle, Generic>(on_lifecycle);
            virt::sys::virConnectDomainEventRegisterAny(
                self.conn.as_ptr(),
                std::ptr::null_mut(),
                virt::sys::VIR_DOMAIN_EVENT_ID_LIFECYCLE as i32,
                Some(cb),
                opaque,
                Some(free_notify),
            )
        };
        if id < 0 {
            // SAFETY: not registered, so still ours.
            unsafe { free_notify(opaque) };
            return false;
        }
        self.callbacks.push(id);
        // A failure here (some drivers) just means no early disconnect notice.
        let opaque = boxed(&notify);
        // SAFETY: as above.
        unsafe {
            if virt::sys::virConnectRegisterCloseCallback(
                self.conn.as_ptr(),
                Some(on_close),
                opaque,
                Some(free_notify),
            ) != 0
            {
                free_notify(opaque);
            }
        }
        true
    }

    fn watch_devices(&mut self, notify: Notify) -> bool {
        type Lifecycle = unsafe extern "C" fn(
            virt::sys::virConnectPtr,
            virt::sys::virNodeDevicePtr,
            std::os::raw::c_int,
            std::os::raw::c_int,
            *mut std::os::raw::c_void,
        );
        type Generic = unsafe extern "C" fn(
            virt::sys::virConnectPtr,
            virt::sys::virNodeDevicePtr,
            *mut std::os::raw::c_void,
        );
        let opaque = Box::into_raw(Box::new(notify)) as *mut std::os::raw::c_void;
        // SAFETY: libvirt calls a node device LIFECYCLE callback with the
        // lifecycle signature; the generic type is only how the API passes
        // it. opaque is freed by free_notify.
        let id = unsafe {
            let cb = std::mem::transmute::<Lifecycle, Generic>(on_device);
            virt::sys::virConnectNodeDeviceEventRegisterAny(
                self.conn.as_ptr(),
                std::ptr::null_mut(),
                virt::sys::VIR_NODE_DEVICE_EVENT_ID_LIFECYCLE as i32,
                Some(cb),
                opaque,
                Some(free_notify),
            )
        };
        if id < 0 {
            // SAFETY: not registered, so still ours.
            unsafe { free_notify(opaque) };
            return false;
        }
        self.device_callbacks.push(id);
        true
    }
}

fn descendants_deepest_first(all: &[SnapshotInfo], parent: &str, out: &mut Vec<String>) {
    for s in all.iter().filter(|s| s.parent.as_deref() == Some(parent)) {
        descendants_deepest_first(all, &s.name, out);
        out.push(s.name.clone());
    }
}

/// Largest screenshot we accept (a 4K PPM is about 25 MB).
const MAX_SCREENSHOT: usize = 64 * 1024 * 1024;

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn tunnel_err(e: TunnelError) -> HypervisorError {
    HypervisorError::Libvirt(e.to_string())
}
