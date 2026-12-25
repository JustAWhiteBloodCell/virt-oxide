//! One virt-oxide per user: launching it again while it runs (in the
//! tray, say) hands the request to the running one, which shows its
//! window, and the new process exits.
//!
//! The running instance holds a lock on `virt-oxide.lock` and listens on
//! `virt-oxide.sock`, both in `$XDG_RUNTIME_DIR`. The lock says whether
//! one is running (the kernel lets go of it when the process dies, so a
//! crash leaves nothing stale); the socket carries one request line and
//! an `ok` back. Elsewhere than Unix, every launch is its own app.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::Duration;
#[cfg(unix)]
use {
    std::fs::OpenOptions,
    std::io::{BufRead, BufReader, Write},
    std::os::unix::net::{UnixListener, UnixStream},
    std::sync::mpsc::channel,
    std::time::Instant,
};

/// What a later launch asks the running instance to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// Show the main window (reopening it if it was closed to the tray).
    Show,
    /// Show the window and open this VM of the first host (`--open VM`).
    Open(String),
}

impl Request {
    pub fn encode(&self) -> String {
        match self {
            Request::Show => "show".into(),
            Request::Open(vm) => format!("open {vm}"),
        }
    }

    pub fn decode(line: &str) -> Option<Self> {
        let line = line.trim_end_matches(['\r', '\n']);
        match line.split_once(' ') {
            None if line == "show" => Some(Request::Show),
            Some(("open", vm)) if !vm.is_empty() => Some(Request::Open(vm.into())),
            _ => None,
        }
    }
}

/// This process is the running instance: later launches' requests arrive
/// on `requests`.
#[derive(Debug)]
pub struct Primary {
    pub requests: Receiver<Request>,
    // Held for the life of the process.
    _lock: Option<File>,
}

#[derive(Debug)]
pub enum Launch {
    /// Run as usual, and act on what later launches send.
    Primary(Primary),
    /// The running instance took the request; this process should exit.
    Handed,
}

/// How long a later launch waits for the running instance to answer
/// (it may be still starting up).
pub const ANSWER_WAIT: Duration = Duration::from_secs(3);

#[derive(Debug, thiserror::Error)]
pub enum InstanceError {
    #[error("virt-oxide is already running but isn't answering")]
    NotAnswering,
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// `$XDG_RUNTIME_DIR`, the per-user directory the lock and socket live in.
#[cfg(unix)]
pub fn default_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

#[cfg(not(unix))]
pub fn default_dir() -> Option<PathBuf> {
    None
}

/// Every launch runs on its own.
#[cfg(not(unix))]
pub fn claim(_dir: &Path, _request: &Request) -> Result<Launch, InstanceError> {
    let (_tx, requests) = std::sync::mpsc::channel();
    Ok(Launch::Primary(Primary {
        requests,
        _lock: None,
    }))
}

#[cfg(unix)]
fn lock_path(dir: &Path) -> PathBuf {
    dir.join("virt-oxide.lock")
}

#[cfg(unix)]
fn socket_path(dir: &Path) -> PathBuf {
    dir.join("virt-oxide.sock")
}

/// Becomes the running instance in `dir`, or hands `request` to the one
/// already there.
#[cfg(unix)]
pub fn claim(dir: &Path, request: &Request) -> Result<Launch, InstanceError> {
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_path(dir))?;
    match lock.try_lock() {
        Ok(()) => {
            let path = socket_path(dir);
            // Left by an instance that died; nobody holds the lock.
            let _ = std::fs::remove_file(&path);
            let listener = UnixListener::bind(&path)?;
            Ok(Launch::Primary(Primary {
                requests: listen(listener),
                _lock: Some(lock),
            }))
        }
        Err(std::fs::TryLockError::WouldBlock) => {
            hand_over(dir, request, ANSWER_WAIT)?;
            Ok(Launch::Handed)
        }
        Err(std::fs::TryLockError::Error(e)) => Err(e.into()),
    }
}

/// Sends `request` to the running instance, retrying while it starts up.
#[cfg(unix)]
fn hand_over(dir: &Path, request: &Request, wait: Duration) -> Result<(), InstanceError> {
    let until = Instant::now() + wait;
    loop {
        if let Ok(()) = send(dir, request, until) {
            return Ok(());
        }
        if Instant::now() >= until {
            return Err(InstanceError::NotAnswering);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(unix)]
fn send(dir: &Path, request: &Request, until: Instant) -> io::Result<()> {
    let mut stream = UnixStream::connect(socket_path(dir))?;
    let left = until
        .saturating_duration_since(Instant::now())
        .max(Duration::from_millis(10));
    stream.set_read_timeout(Some(left))?;
    stream.set_write_timeout(Some(left))?;
    writeln!(stream, "{}", request.encode())?;
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer)?;
    if answer.trim_end() == "ok" {
        Ok(())
    } else {
        Err(io::Error::other("no answer"))
    }
}

/// Accepts later launches on a thread of its own, answering each and
/// passing its request on.
#[cfg(unix)]
fn listen(listener: UnixListener) -> Receiver<Request> {
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("virt-oxide instance".into())
        .spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let _ = stream.set_read_timeout(Some(ANSWER_WAIT));
                let mut line = String::new();
                if BufReader::new(&stream).read_line(&mut line).is_err() {
                    continue;
                }
                let Some(req) = Request::decode(&line) else {
                    continue;
                };
                if tx.send(req).is_err() {
                    return;
                }
                let _ = stream.write_all(b"ok\n");
            }
        })
        .expect("spawn the instance listener");
    rx
}
