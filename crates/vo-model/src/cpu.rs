//! Virtual CPUs: how many (`<vcpu>`) and how they are laid out
//! (`<cpu><topology>`). libvirt refuses a definition whose topology
//! doesn't multiply out to the vCPU count, so the two only change together.

use std::fmt;

use xmltree::Element;

use crate::{Domain, child_or_insert, remove_children, set_text};

/// `<cpu><topology>`: sockets × dies × clusters × cores × threads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Topology {
    pub sockets: u32,
    pub dies: u32,
    pub clusters: u32,
    pub cores: u32,
    pub threads: u32,
}

impl Topology {
    /// `n` single-core, single-thread processors: what a VM without a
    /// topology is shown as.
    pub fn sockets_only(n: u32) -> Self {
        Self {
            sockets: n.max(1),
            dies: 1,
            clusters: 1,
            cores: 1,
            threads: 1,
        }
    }

    /// The vCPUs this layout has.
    pub fn total(&self) -> u64 {
        [
            self.sockets,
            self.dies,
            self.clusters,
            self.cores,
            self.threads,
        ]
        .iter()
        .map(|&v| v as u64)
        .product()
    }

    /// This layout changed as little as it can to hold `n` vCPUs: the
    /// cores per die change first, then sockets (and dies and clusters)
    /// go to one, then threads per core go to one.
    pub fn fit(self, n: u32) -> Self {
        let n = n.max(1);
        if self.total() == n as u64 {
            return self;
        }
        let rest = self.sockets.max(1) * self.dies.max(1) * self.clusters.max(1);
        let threads = self.threads.max(1);
        if n.is_multiple_of(rest * threads) {
            return Self {
                cores: n / (rest * threads),
                ..self
            };
        }
        let single = Self {
            sockets: 1,
            dies: 1,
            clusters: 1,
            ..self
        };
        if n.is_multiple_of(threads) {
            Self {
                cores: n / threads,
                ..single
            }
        } else {
            Self {
                cores: n,
                threads: 1,
                ..single
            }
        }
    }
}

impl fmt::Display for Topology {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let plural =
            |n: u32, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        write!(f, "{}", plural(self.sockets, "processor", "processors"))?;
        if self.dies > 1 {
            write!(f, " × {}", plural(self.dies, "die", "dies"))?;
        }
        if self.clusters > 1 {
            write!(f, " × {}", plural(self.clusters, "cluster", "clusters"))?;
        }
        write!(
            f,
            " × {} × {}",
            plural(self.cores, "core", "cores"),
            plural(self.threads, "thread", "threads")
        )
    }
}

fn num(el: &Element, name: &str) -> Option<u32> {
    el.attributes.get(name)?.trim().parse().ok()
}

impl Domain {
    /// The VM's `<cpu><topology>`, if it has one.
    pub fn topology(&self) -> Option<Topology> {
        let t = self.root.get_child("cpu")?.get_child("topology")?;
        Some(Topology {
            sockets: num(t, "sockets").unwrap_or(1),
            dies: num(t, "dies").unwrap_or(1),
            clusters: num(t, "clusters").unwrap_or(1),
            cores: num(t, "cores").unwrap_or(1),
            threads: num(t, "threads").unwrap_or(1),
        })
    }

    /// Writes the topology and makes the vCPU count its total, so the two
    /// always agree.
    pub fn set_topology(&mut self, t: Topology) {
        let total = u32::try_from(t.total()).unwrap_or(u32::MAX);
        let cpu = child_or_insert(&mut self.root, "cpu");
        let el = child_or_insert(cpu, "topology");
        for (name, v) in [
            ("sockets", t.sockets),
            ("dies", t.dies),
            ("clusters", t.clusters),
            ("cores", t.cores),
            ("threads", t.threads),
        ] {
            // Dies and clusters are only written where they mean something.
            let optional = matches!(name, "dies" | "clusters");
            if optional && v == 1 && !el.attributes.contains_key(name) {
                continue;
            }
            el.attributes.insert(name.into(), v.to_string());
        }
        self.write_vcpus(total);
    }

    /// Drops `migratable='on'` from a host-passthrough CPU, for a host
    /// whose QEMU has no such switch (aarch64: libvirt refuses the whole
    /// definition). `off` is kept: libvirt takes it everywhere. Returns
    /// whether anything changed.
    pub fn drop_passthrough_migratable(&mut self) -> bool {
        let Some(cpu) = self.root.get_mut_child("cpu") else {
            return false;
        };
        let passthrough = cpu
            .attributes
            .get("mode")
            .is_some_and(|m| m == "host-passthrough");
        let on = cpu.attributes.get("migratable").is_some_and(|m| m != "off");
        if passthrough && on {
            cpu.attributes.shift_remove("migratable");
            return true;
        }
        false
    }

    /// Sets the number of virtual CPUs, keeping `placement` and `cpuset`.
    /// A topology is refitted to the new count ([`Topology::fit`]), since
    /// libvirt refuses one that doesn't add up.
    pub fn set_vcpus(&mut self, n: u32) {
        let n = n.max(1);
        match self.topology() {
            Some(t) if t.total() != n as u64 => self.set_topology(t.fit(n)),
            _ => self.write_vcpus(n),
        }
    }

    pub fn vcpus(&self) -> u32 {
        self.child_text(&["vcpu"])
            .and_then(|t| t.trim().parse().ok())
            .unwrap_or(1)
    }

    /// `<vcpu>` and what must agree with it: `current` no higher, the
    /// per-vCPU `<vcpus>` list (dropped when the count changes; libvirt
    /// fills it in again) and pins on vCPUs that are gone.
    fn write_vcpus(&mut self, n: u32) {
        let before = self.vcpus();
        let vcpu = child_or_insert(&mut self.root, "vcpu");
        set_text(vcpu, &n.to_string());
        if vcpu
            .attributes
            .get("current")
            .and_then(|c| c.trim().parse::<u32>().ok())
            .is_some_and(|c| c >= n)
        {
            vcpu.attributes.shift_remove("current");
        }
        if before != n {
            remove_children(&mut self.root, "vcpus");
        }
        if let Some(tune) = self.root.get_mut_child("cputune") {
            tune.children.retain(|c| {
                c.as_element()
                    .is_none_or(|e| e.name != "vcpupin" || num(e, "vcpu").is_none_or(|v| v < n))
            });
        }
    }
}
