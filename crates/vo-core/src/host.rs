//! One worker thread per host.
//!
//! libvirt calls block (a `qemu+ssh://` host can take seconds to answer), so
//! the UI never calls libvirt. Each host gets a [`HostWorker`] whose thread
//! opens and owns the connection, takes [`HostCommand`]s over a channel and
//! reports back with [`HostEvent`]s through a callback. The callback is how
//! the UI wakes up; this module knows nothing about GPUI.

use std::collections::HashMap;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use vo_libvirt::{Hypervisor, Result};
use vo_model::Domain;

use crate::library::VmNode;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostCommand {
    /// Re-list domains, or reconnect if the host is offline.
    Refresh,
    /// Fetch the live domain XML for a VM tab.
    FetchXml(String),
    Start(String),
    /// Ask the guest to shut down (ACPI).
    Shutdown(String),
    /// Pull the plug.
    PowerOff(String),
    Pause(String),
    Resume(String),
}

impl HostCommand {
    /// The domain this command acts on, if any.
    pub fn domain(&self) -> Option<&str> {
        match self {
            Self::Refresh => None,
            Self::FetchXml(n)
            | Self::Start(n)
            | Self::Shutdown(n)
            | Self::PowerOff(n)
            | Self::Pause(n)
            | Self::Resume(n) => Some(n),
        }
    }

    /// How the command reads in an error message ("Failed to power on").
    pub fn verb(&self) -> &'static str {
        match self {
            Self::Refresh => "refresh",
            Self::FetchXml(_) => "read the configuration of",
            Self::Start(_) => "power on",
            Self::Shutdown(_) => "shut down",
            Self::PowerOff(_) => "power off",
            Self::Pause(_) => "pause",
            Self::Resume(_) => "resume",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostEvent {
    Connected,
    /// The connection could not be opened. Send [`HostCommand::Refresh`] to retry.
    Disconnected(String),
    /// The host's VMs, sorted by name. Sent on connect and whenever they change.
    Domains(Vec<VmNode>),
    Xml {
        name: String,
        xml: String,
    },
    Failed {
        name: String,
        action: &'static str,
        error: String,
    },
}

/// Handle to a host's worker thread. Dropping it stops the thread once its
/// current libvirt call returns; it is never joined, so a hung remote host
/// can't freeze the UI.
pub struct HostWorker {
    tx: mpsc::Sender<HostCommand>,
}

impl HostWorker {
    /// Starts the thread. `connect` runs on it, so the connection is opened
    /// and used by that thread only. With `poll` set, the worker re-lists
    /// domains at that interval and emits [`HostEvent::Domains`] when
    /// something changed outside virt-oxide.
    pub fn spawn(
        connect: impl FnMut() -> Result<Box<dyn Hypervisor>> + Send + 'static,
        poll: Option<Duration>,
        emit: impl Fn(HostEvent) + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("vo-host".into())
            .spawn(move || Worker::new(connect, emit).run(rx, poll))
            .expect("spawn host worker thread");
        Self { tx }
    }

    /// Queues a command. Returns false if the worker thread has gone.
    pub fn send(&self, cmd: HostCommand) -> bool {
        self.tx.send(cmd).is_ok()
    }
}

struct Worker<C, E> {
    connect: C,
    emit: E,
    hv: Option<Box<dyn Hypervisor>>,
    last: Option<Vec<VmNode>>,
    /// Whether each domain has PCI passthrough, so listing only fetches XML
    /// for domains it hasn't seen.
    gpu: HashMap<String, bool>,
}

impl<C, E> Worker<C, E>
where
    C: FnMut() -> Result<Box<dyn Hypervisor>>,
    E: Fn(HostEvent),
{
    fn new(connect: C, emit: E) -> Self {
        Self {
            connect,
            emit,
            hv: None,
            last: None,
            gpu: HashMap::new(),
        }
    }

    fn run(mut self, rx: mpsc::Receiver<HostCommand>, poll: Option<Duration>) {
        self.connect();
        loop {
            let cmd = match poll {
                Some(p) => match rx.recv_timeout(p) {
                    Ok(c) => c,
                    Err(RecvTimeoutError::Timeout) => HostCommand::Refresh,
                    Err(RecvTimeoutError::Disconnected) => return,
                },
                None => match rx.recv() {
                    Ok(c) => c,
                    Err(_) => return,
                },
            };
            self.handle(cmd);
        }
    }

    fn connect(&mut self) {
        match (self.connect)() {
            Ok(hv) => {
                self.hv = Some(hv);
                self.last = None;
                (self.emit)(HostEvent::Connected);
                self.refresh();
            }
            Err(e) => (self.emit)(HostEvent::Disconnected(e.to_string())),
        }
    }

    fn handle(&mut self, cmd: HostCommand) {
        let Some(hv) = self.hv.as_mut() else {
            if cmd == HostCommand::Refresh {
                self.connect();
            }
            return;
        };
        let result = match &cmd {
            HostCommand::Refresh => Ok(()),
            HostCommand::FetchXml(name) => hv.domain_xml(name).map(|xml| {
                if let Ok(d) = Domain::parse(&xml) {
                    self.gpu.insert(name.clone(), !d.pci_hostdevs().is_empty());
                }
                (self.emit)(HostEvent::Xml {
                    name: name.clone(),
                    xml,
                })
            }),
            HostCommand::Start(n) => hv.start(n),
            HostCommand::Shutdown(n) => hv.shutdown(n),
            HostCommand::PowerOff(n) => hv.destroy(n),
            HostCommand::Pause(n) => hv.pause(n),
            HostCommand::Resume(n) => hv.resume(n),
        };
        if let Err(e) = result {
            (self.emit)(HostEvent::Failed {
                name: cmd.domain().unwrap_or_default().to_owned(),
                action: cmd.verb(),
                error: e.to_string(),
            });
        }
        if !matches!(cmd, HostCommand::FetchXml(_)) {
            self.refresh();
        }
    }

    fn refresh(&mut self) {
        let Some(hv) = self.hv.as_deref() else {
            return;
        };
        match list_vms(hv, &mut self.gpu) {
            Ok(vms) if self.last.as_ref() != Some(&vms) => {
                self.last = Some(vms.clone());
                (self.emit)(HostEvent::Domains(vms));
            }
            Ok(_) => {}
            Err(e) => {
                // A failed listing usually means the connection dropped.
                self.hv = None;
                (self.emit)(HostEvent::Disconnected(e.to_string()));
            }
        }
    }
}

/// Lists a host's VMs, fetching XML only for domains not already in `gpu`.
pub fn list_vms(h: &dyn Hypervisor, gpu: &mut HashMap<String, bool>) -> Result<Vec<VmNode>> {
    let infos = h.list_domains()?;
    gpu.retain(|name, _| infos.iter().any(|i| &i.name == name));
    let mut vms: Vec<VmNode> = infos
        .into_iter()
        .map(|info| {
            let has_gpu = *gpu.entry(info.name.clone()).or_insert_with(|| {
                h.domain_xml(&info.name)
                    .ok()
                    .and_then(|xml| Domain::parse(&xml).ok())
                    .is_some_and(|d| !d.pci_hostdevs().is_empty())
            });
            VmNode {
                name: info.name,
                state: info.state,
                gpu: has_gpu,
            }
        })
        .collect();
    vms.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(vms)
}
