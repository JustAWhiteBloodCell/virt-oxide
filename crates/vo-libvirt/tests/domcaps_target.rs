//! Domain capabilities are asked for the host's own architecture: an
//! aarch64 host has no q35 and often no x86 QEMU at all.

use vo_libvirt::domcaps_target;

fn host(arch: &str) -> String {
    format!("<capabilities><host><cpu><arch>{arch}</arch></cpu></host></capabilities>")
}

#[test]
fn an_aarch64_host_is_asked_about_its_own_arch_and_default_machine() {
    assert_eq!(domcaps_target(&host("aarch64")), ("aarch64".into(), None));
}

#[test]
fn an_x86_64_host_is_asked_about_q35() {
    assert_eq!(
        domcaps_target(&host("x86_64")),
        ("x86_64".into(), Some("q35"))
    );
}

#[test]
fn a_host_that_doesnt_say_is_asked_about_x86_64_q35() {
    assert_eq!(
        domcaps_target("<capabilities/>"),
        ("x86_64".into(), Some("q35"))
    );
    assert_eq!(domcaps_target("not xml"), ("x86_64".into(), Some("q35")));
}
