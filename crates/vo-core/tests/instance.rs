//! Launching virt-oxide while it already runs hands over to the running
//! one instead of starting a second app.
#![cfg(unix)]

use std::time::Duration;

use vo_core::instance::{Launch, Request, claim};

const TESTS: &[&str] = &[
    "the_first_launch_becomes_the_running_instance",
    "launching_again_asks_the_running_instance_to_show_its_window",
    "launching_again_with_open_passes_the_vm_on",
    "every_later_launch_is_handed_over",
    "a_launch_after_the_app_quit_starts_a_new_one",
];

struct Dir(std::path::PathBuf);

impl Dir {
    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A short path: a socket's must fit in 104 bytes on macOS, whose temp
/// directory is long already.
fn dir_for(test: &str) -> Dir {
    let n = TESTS
        .iter()
        .position(|t| *t == test)
        .expect("listed in TESTS");
    let d = std::env::temp_dir().join(format!("vo-in-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("temp dir");
    Dir(d)
}

fn primary(launch: Launch) -> vo_core::instance::Primary {
    match launch {
        Launch::Primary(p) => p,
        Launch::Handed => panic!("expected to be the running instance"),
    }
}

#[test]
fn the_first_launch_becomes_the_running_instance() {
    let d = dir_for("the_first_launch_becomes_the_running_instance");
    let p = primary(claim(d.path(), &Request::Show).unwrap());
    assert!(p.requests.try_recv().is_err(), "nothing asked yet");
}

#[test]
fn launching_again_asks_the_running_instance_to_show_its_window() {
    let d = dir_for("launching_again_asks_the_running_instance_to_show_its_window");
    let p = primary(claim(d.path(), &Request::Show).unwrap());
    let second = claim(d.path(), &Request::Show).unwrap();
    assert!(matches!(second, Launch::Handed), "no second app");
    assert_eq!(
        p.requests.recv_timeout(Duration::from_secs(2)),
        Ok(Request::Show)
    );
}

#[test]
fn launching_again_with_open_passes_the_vm_on() {
    let d = dir_for("launching_again_with_open_passes_the_vm_on");
    let p = primary(claim(d.path(), &Request::Show).unwrap());
    let vm = Request::Open("win 11".into());
    assert!(matches!(claim(d.path(), &vm).unwrap(), Launch::Handed));
    assert_eq!(p.requests.recv_timeout(Duration::from_secs(2)), Ok(vm));
}

#[test]
fn every_later_launch_is_handed_over() {
    let d = dir_for("every_later_launch_is_handed_over");
    let p = primary(claim(d.path(), &Request::Show).unwrap());
    for _ in 0..3 {
        assert!(matches!(
            claim(d.path(), &Request::Show).unwrap(),
            Launch::Handed
        ));
        assert_eq!(
            p.requests.recv_timeout(Duration::from_secs(2)),
            Ok(Request::Show)
        );
    }
}

#[test]
fn a_launch_after_the_app_quit_starts_a_new_one() {
    let d = dir_for("a_launch_after_the_app_quit_starts_a_new_one");
    drop(primary(claim(d.path(), &Request::Show).unwrap()));
    // The socket file is still there, as after a crash.
    assert!(d.path().join("virt-oxide.sock").exists());
    primary(claim(d.path(), &Request::Show).unwrap());
}

#[test]
fn requests_round_trip() {
    for r in [Request::Show, Request::Open("debian 13".into())] {
        assert_eq!(Request::decode(&format!("{}\n", r.encode())), Some(r));
    }
    assert_eq!(Request::decode("open "), None);
    assert_eq!(Request::decode("reboot"), None);
}
