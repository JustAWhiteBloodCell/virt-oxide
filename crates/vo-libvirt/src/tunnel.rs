//! Consoles of VMs on remote hosts.
//!
//! Locally libvirt hands us the display socket itself. Over `qemu+ssh://`
//! it can't (file descriptors don't cross ssh), so we run
//! `ssh -W address:port` to the VNC server QEMU opened on the remote host,
//! with the same user, port and key as the libvirt connection, and talk VNC
//! over ssh's stdin and stdout.

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use vo_vnc::socket::Socket;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TunnelError {
    #[error("the VM has no graphical display")]
    NoGraphics,
    #[error("the VM's display is {0}; virt-oxide's console speaks VNC only so far")]
    NotVnc(String),
    #[error("the VM's display listens on a UNIX socket ({0}), which can't be reached over ssh yet")]
    UnixSocket(String),
    #[error("the VM's display has no port yet")]
    NoPort,
    #[error(
        "the VM's display takes local connections only (listen type none), so it can't be reached over ssh"
    )]
    LocalOnly,
    #[error("unreadable domain XML: {0}")]
    Xml(String),
    #[error("could not start ssh: {0}")]
    Spawn(String),
}

/// Where libvirt's own ssh connection goes, from its URI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshTarget {
    pub user: Option<String>,
    pub host: String,
    pub port: Option<u16>,
    pub keyfile: Option<String>,
}

impl SshTarget {
    /// `None` unless the URI is an `ssh` transport (`qemu+ssh://…`).
    pub fn from_uri(uri: &str) -> Option<Self> {
        let (scheme, rest) = uri.split_once("://")?;
        if !scheme.ends_with("+ssh") {
            return None;
        }
        let (authority, tail) = rest.split_once('/').unwrap_or((rest, ""));
        let keyfile = tail.split_once('?').and_then(|(_, q)| {
            q.split('&')
                .find_map(|kv| kv.strip_prefix("keyfile=").map(str::to_owned))
        });
        let (user, hostport) = match authority.rsplit_once('@') {
            Some((u, h)) => (Some(u.to_owned()), h),
            None => (None, authority),
        };
        let (host, port) = if let Some(v6) = hostport.strip_prefix('[') {
            let (h, after) = v6.split_once(']')?;
            (
                h.to_owned(),
                after.strip_prefix(':').and_then(|p| p.parse().ok()),
            )
        } else {
            match hostport.rsplit_once(':') {
                Some((h, p)) => (h.to_owned(), p.parse().ok()),
                None => (hostport.to_owned(), None),
            }
        };
        if host.is_empty() {
            return None;
        }
        Some(Self {
            user,
            host,
            port,
            keyfile,
        })
    }

    /// `user@host`, or `host` when the URI names no user.
    pub fn destination(&self) -> String {
        match &self.user {
            Some(u) => format!("{u}@{}", self.host),
            None => self.host.clone(),
        }
    }
}

/// The address and port of the first graphics device's VNC server, from the
/// running VM's live XML, as seen from the remote host itself.
pub fn vnc_address(live_xml: &str) -> Result<(String, u16), TunnelError> {
    display_address(live_xml, "vnc")
}

/// Where the VM's first `kind` (`vnc` or `spice`) display listens.
pub fn display_address(live_xml: &str, wanted: &str) -> Result<(String, u16), TunnelError> {
    let root = xmltree::Element::parse(live_xml.as_bytes())
        .map_err(|e| TunnelError::Xml(e.to_string()))?;
    let devices = root.get_child("devices").ok_or(TunnelError::NoGraphics)?;
    let graphics: Vec<&xmltree::Element> = devices
        .children
        .iter()
        .filter_map(xmltree::XMLNode::as_element)
        .filter(|e| e.name == "graphics")
        .collect();
    let kind = |g: &xmltree::Element| g.attributes.get("type").cloned().unwrap_or_default();
    let first = graphics.first().ok_or(TunnelError::NoGraphics)?;
    // SPICE may come first when the console wants the VNC one.
    let g = *graphics
        .iter()
        .find(|g| kind(g) == wanted)
        .ok_or_else(|| TunnelError::NotVnc(kind(first)))?;
    if let Some(l) = g.get_child("listen")
        && l.attributes.get("type").map(String::as_str) == Some("socket")
    {
        let path = l.attributes.get("socket").cloned().unwrap_or_default();
        return Err(TunnelError::UnixSocket(path));
    }
    if let Some(l) = g.get_child("listen")
        && l.attributes.get("type").map(String::as_str) == Some("none")
    {
        return Err(TunnelError::LocalOnly);
    }
    let port: i32 = g
        .attributes
        .get("port")
        .and_then(|p| p.parse().ok())
        .unwrap_or(-1);
    if !(1..=65535).contains(&port) {
        return Err(TunnelError::NoPort);
    }
    let listen = g
        .get_child("listen")
        .and_then(|l| l.attributes.get("address"))
        .or_else(|| g.attributes.get("listen"))
        .map(String::as_str)
        .unwrap_or("127.0.0.1");
    let address = match listen {
        "" | "0.0.0.0" => "127.0.0.1",
        "::" => "::1",
        other => other,
    };
    Ok((address.to_owned(), port as u16))
}

/// The user, port and key of libvirt's connection, and no password
/// prompts: there is no terminal to ask on, so keys or an agent only, like
/// libvirt's own ssh transport in a GUI.
fn ssh_options(t: &SshTarget) -> Vec<String> {
    let mut args = vec!["-o".to_owned(), "BatchMode=yes".to_owned()];
    if let Some(p) = t.port {
        args.extend(["-p".to_owned(), p.to_string()]);
    }
    if let Some(k) = &t.keyfile {
        args.extend(["-i".to_owned(), k.clone()]);
    }
    args
}

/// Arguments for `ssh` that run `command` on the host.
pub fn exec_args(t: &SshTarget, command: &str) -> Vec<String> {
    let mut args = ssh_options(t);
    args.extend([t.destination(), command.to_owned()]);
    args
}

/// Arguments for `ssh` that forward its stdio to `address:port`.
pub fn tunnel_args(t: &SshTarget, address: &str, port: u16) -> Vec<String> {
    let mut args = ssh_options(t);
    let target = if address.contains(':') {
        format!("[{address}]:{port}")
    } else {
        format!("{address}:{port}")
    };
    args.extend(["-W".to_owned(), target, t.destination()]);
    args
}

/// Starts `ssh` (or `program`, for tests) and returns our end of its stdio.
/// ssh exits when the stream is closed. Its complaints go to the log.
pub fn open_tunnel_with(
    program: &str,
    t: &SshTarget,
    address: &str,
    port: u16,
) -> Result<Socket, TunnelError> {
    let spawn = |e: std::io::Error| TunnelError::Spawn(e.to_string());
    let (ours, theirs) = vo_vnc::socket::pair().map_err(spawn)?;
    let mut command = Command::new(program);
    command
        .args(tunnel_args(t, address, port))
        .stderr(Stdio::piped());
    // ssh reads and writes our socket's other end directly.
    #[cfg(unix)]
    let mut child = {
        let stdin: std::os::fd::OwnedFd = theirs.try_clone().map_err(spawn)?.into();
        let stdout: std::os::fd::OwnedFd = theirs.into();
        command
            .stdin(Stdio::from(stdin))
            .stdout(Stdio::from(stdout))
            .spawn()
            .map_err(spawn)?
    };
    // A socket can't be a child's stdio here: copy between them.
    #[cfg(not(unix))]
    let mut child = {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(spawn)?;
        let (Some(mut stdin), Some(mut stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(TunnelError::Spawn("ssh has no stdio".into()));
        };
        let mut from = theirs.try_clone().map_err(spawn)?;
        let mut to = theirs;
        std::thread::spawn(move || std::io::copy(&mut from, &mut stdin));
        std::thread::spawn(move || std::io::copy(&mut stdout, &mut to));
        child
    };
    let stderr = child.stderr.take();
    let host = t.host.clone();
    std::thread::Builder::new()
        .name("vo-ssh-tunnel".into())
        .spawn(move || {
            if let Some(err) = stderr {
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    eprintln!("ssh tunnel to {host}: {line}");
                }
            }
            let _ = child.wait();
        })
        .map_err(spawn)?;
    Ok(ours)
}

/// Connects to a VNC server on this machine over TCP, for drivers that
/// can't hand over the display socket (bhyve). The stream is relayed into a
/// UNIX socket so consoles get the same kind of stream either way.
pub fn open_tcp(address: &str, port: u16) -> Result<Socket, TunnelError> {
    let io = |e: std::io::Error| TunnelError::Spawn(e.to_string());
    let tcp = std::net::TcpStream::connect((address, port))
        .map_err(|e| TunnelError::Spawn(format!("{address}:{port}: {e}")))?;
    let _ = tcp.set_nodelay(true);
    let (ours, theirs) = vo_vnc::socket::pair().map_err(io)?;
    let relay = |mut from: Box<dyn std::io::Read + Send>,
                 mut to: Box<dyn std::io::Write + Send>,
                 done: Box<dyn FnOnce() + Send>| {
        std::thread::Builder::new()
            .name("vo-vnc-tcp".into())
            .spawn(move || {
                let _ = std::io::copy(&mut from, &mut to);
                done();
            })
            .map(|_| ())
            .map_err(io)
    };
    let (tcp_r, tcp_w) = (tcp.try_clone().map_err(io)?, tcp);
    let (sock_r, sock_w) = (theirs.try_clone().map_err(io)?, theirs);
    let tcp_shut = tcp_w.try_clone().map_err(io)?;
    let sock_shut = sock_w.try_clone().map_err(io)?;
    // When either side closes, close the other so neither thread lingers.
    relay(
        Box::new(tcp_r),
        Box::new(sock_w),
        Box::new(move || {
            let _ = sock_shut.shutdown(std::net::Shutdown::Both);
        }),
    )?;
    relay(
        Box::new(sock_r),
        Box::new(tcp_w),
        Box::new(move || {
            let _ = tcp_shut.shutdown(std::net::Shutdown::Both);
        }),
    )?;
    Ok(ours)
}

/// [`open_tunnel_with`] the system's `ssh`.
pub fn open_tunnel(t: &SshTarget, address: &str, port: u16) -> Result<Socket, TunnelError> {
    open_tunnel_with("ssh", t, address, port)
}
