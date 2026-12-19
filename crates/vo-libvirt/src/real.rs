//! [`Hypervisor`] backed by libvirt through the `virt` crate.

use virt::connect::Connect;
use virt::domain::{Domain as VirtDomain, DomainState};
use virt::enumutil::Enum;
use virt::error::ErrorNumber;
use vo_model::PowerState;

use crate::{DomainInfo, Hypervisor, HypervisorError, Result};

pub struct LibvirtHypervisor {
    uri: String,
    conn: Connect,
}

// `Connect` closes itself on drop. A virConnect may be used from any one thread at a time; we move it to the
// host's worker thread and never share it.
unsafe impl Send for LibvirtHypervisor {}

impl LibvirtHypervisor {
    pub fn open(uri: &str) -> Result<Self> {
        let conn = Connect::open(Some(uri)).map_err(lv)?;
        Ok(Self {
            uri: uri.to_owned(),
            conn,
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
                })
            })
            .collect::<Result<Vec<_>>>()?;
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    fn domain_xml(&self, name: &str) -> Result<String> {
        self.lookup(name)?.xml_desc(0).map_err(lv)
    }

    fn state(&self, name: &str) -> Result<PowerState> {
        power_state(&self.lookup(name)?)
    }

    fn define_xml(&mut self, xml: &str) -> Result<()> {
        self.conn.define_domain_xml(xml).map(|_| ()).map_err(lv)
    }

    fn undefine(&mut self, name: &str) -> Result<()> {
        self.lookup(name)?.undefine().map_err(lv)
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

    fn pause(&mut self, name: &str) -> Result<()> {
        self.lookup(name)?.suspend().map(|_| ()).map_err(lv)
    }

    fn resume(&mut self, name: &str) -> Result<()> {
        self.lookup(name)?.resume().map(|_| ()).map_err(lv)
    }
}
