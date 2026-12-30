//! What a new VM's network adapter joins on each host, and what a network
//! adapter added in VM Settings starts on, set in Preferences > Networking
//! or from the New VM wizard's Network page. VMware Workstation has no such
//! setting (docs/reference-log.md). A host with none set is automatic:
//! libvirt's `default` network, else the host's first running network, else
//! user mode.

use std::collections::BTreeMap;

use vo_libvirt::NetworkInfo;
use vo_model::NetSource;

/// The settings key that holds every host's choice.
pub const PREF: &str = "default_networks";

/// The network a new VM gets with nothing set: libvirt's `default` if it
/// runs, else the first running network, else QEMU's user mode (it needs no
/// setup on the host).
pub fn automatic(networks: &[NetworkInfo]) -> NetSource {
    let running = |n: &&NetworkInfo| n.active;
    networks
        .iter()
        .filter(running)
        .find(|n| n.name == "default")
        .or_else(|| networks.iter().find(running))
        .map_or(NetSource::User, |n| NetSource::Network(n.name.clone()))
}

/// What a new VM joins on a host with `networks`, given its saved choice
/// (`None`: automatic; `Some(None)`: no adapter). A saved virtual network
/// the host no longer runs falls back to [`automatic`].
pub fn resolve(saved: Option<&Option<NetSource>>, networks: &[NetworkInfo]) -> Option<NetSource> {
    match saved {
        Some(Some(NetSource::Network(n))) if !networks.iter().any(|h| h.active && &h.name == n) => {
            Some(automatic(networks))
        }
        Some(s) => s.clone(),
        None => Some(automatic(networks)),
    }
}

/// The source as the settings file keeps it.
fn encode_source(s: &Option<NetSource>) -> Option<String> {
    Some(match s {
        None => "none".into(),
        Some(NetSource::Network(n)) => format!("network:{n}"),
        Some(NetSource::Bridge(b)) => format!("bridge:{b}"),
        Some(NetSource::Direct(d)) => format!("direct:{d}"),
        Some(NetSource::User) => "user".into(),
        Some(NetSource::Other(_)) => return None,
    })
}

fn decode_source(text: &str) -> Option<Option<NetSource>> {
    let named = |n: &str| (!n.is_empty()).then(|| n.to_owned());
    Some(match text.split_once(':') {
        None if text == "none" => None,
        None if text == "user" => Some(NetSource::User),
        Some(("network", n)) => Some(NetSource::Network(named(n)?)),
        Some(("bridge", b)) => Some(NetSource::Bridge(named(b)?)),
        Some(("direct", d)) => Some(NetSource::Direct(named(d)?)),
        _ => return None,
    })
}

/// Every host's choice, by host URI. A host not listed is automatic.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PerHost(BTreeMap<String, Option<NetSource>>);

impl PerHost {
    /// Host `uri`'s saved choice; `None` when it is automatic.
    pub fn get(&self, uri: &str) -> Option<&Option<NetSource>> {
        self.0.get(uri)
    }

    /// Saves host `uri`'s choice; `None` makes it automatic.
    pub fn set(&mut self, uri: &str, choice: Option<Option<NetSource>>) {
        match choice {
            Some(s) if encode_source(&s).is_some() => {
                self.0.insert(uri.to_owned(), s);
            }
            _ => {
                self.0.remove(uri);
            }
        }
    }

    /// As the settings file keeps it: tab-separated `uri source` entries.
    pub fn encode(&self) -> String {
        self.0
            .iter()
            .filter_map(|(uri, s)| Some(format!("{uri} {}", encode_source(s)?)))
            .collect::<Vec<_>>()
            .join("\t")
    }

    /// What [`PerHost::encode`] wrote; entries it can't read are skipped.
    pub fn decode(text: &str) -> Self {
        Self(
            text.split('\t')
                .filter_map(|e| {
                    let (uri, source) = e.split_once(' ')?;
                    (!uri.is_empty()).then_some(())?;
                    Some((uri.to_owned(), decode_source(source.trim())?))
                })
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net(name: &str, active: bool) -> NetworkInfo {
        NetworkInfo {
            name: name.into(),
            active,
        }
    }

    #[test]
    fn automatic_takes_default_then_the_first_running_network_then_user_mode() {
        let n = NetSource::Network;
        assert_eq!(
            automatic(&[net("lab", true), net("default", true)]),
            n("default".into())
        );
        assert_eq!(
            automatic(&[net("default", false), net("off", false), net("lab", true)]),
            n("lab".into())
        );
        assert_eq!(automatic(&[net("default", false)]), NetSource::User);
        assert_eq!(automatic(&[]), NetSource::User);
    }

    #[test]
    fn a_saved_network_the_host_no_longer_runs_falls_back_to_automatic() {
        let nets = [net("default", true), net("lab", false)];
        let lab = Some(NetSource::Network("lab".into()));
        assert_eq!(
            resolve(Some(&lab), &nets),
            Some(NetSource::Network("default".into()))
        );
        let gone = Some(NetSource::Network("gone".into()));
        assert_eq!(
            resolve(Some(&gone), &nets),
            Some(NetSource::Network("default".into()))
        );
        let nets = [net("default", true), net("lab", true)];
        assert_eq!(resolve(Some(&lab), &nets), lab);
    }

    #[test]
    fn bridges_user_mode_and_no_adapter_are_kept_as_saved() {
        let nets = [net("default", true)];
        for s in [
            Some(NetSource::Bridge("br0".into())),
            Some(NetSource::Direct("eth0".into())),
            Some(NetSource::User),
            None,
        ] {
            assert_eq!(resolve(Some(&s), &nets), s);
        }
        assert_eq!(
            resolve(None, &nets),
            Some(NetSource::Network("default".into()))
        );
    }

    #[test]
    fn every_hosts_choice_survives_the_settings_file() {
        let mut p = PerHost::default();
        p.set(
            "qemu+ssh://root@box/system",
            Some(Some(NetSource::Bridge("br0".into()))),
        );
        p.set(
            "qemu:///system",
            Some(Some(NetSource::Network("lab".into()))),
        );
        p.set("qemu:///session", Some(Some(NetSource::User)));
        p.set("bhyve:///system", Some(None));
        p.set(
            "qemu+ssh://other/system",
            Some(Some(NetSource::Direct("enp3s0".into()))),
        );
        let back = PerHost::decode(&p.encode());
        assert_eq!(back, p);
        assert_eq!(back.get("bhyve:///system"), Some(&None));
        p.set("qemu:///session", None);
        assert_eq!(PerHost::decode(&p.encode()).get("qemu:///session"), None);
        assert_eq!(
            PerHost::decode("junk\tqemu:///system network:"),
            PerHost::default()
        );
    }
}
