//! Ctrl+Tab and Ctrl+Shift+Tab go round Home and the VM tabs; in full
//! screen Ctrl+Alt+Right and Ctrl+Alt+Left go round the powered-on VMs.

use vo_core::tabs::{step_powered_on, step_tab};

#[test]
fn next_and_previous_tab_go_round_through_home() {
    assert_eq!(step_tab(None, 2, true), Some(0));
    assert_eq!(step_tab(Some(0), 2, true), Some(1));
    assert_eq!(step_tab(Some(1), 2, true), None, "after the last is Home");
    assert_eq!(step_tab(None, 2, false), Some(1), "before Home is the last");
    assert_eq!(step_tab(Some(0), 2, false), None);
    assert_eq!(step_tab(None, 0, true), None, "only Home");
    assert_eq!(step_tab(None, 0, false), None);
}

#[test]
fn the_powered_on_vm_switch_skips_vms_that_are_off_and_goes_round() {
    let on = [true, false, true, false];
    assert_eq!(step_powered_on(Some(0), &on, true), Some(2));
    assert_eq!(step_powered_on(Some(2), &on, true), Some(0));
    assert_eq!(step_powered_on(Some(0), &on, false), Some(2));
    assert_eq!(step_powered_on(Some(2), &on, false), Some(0));
    assert_eq!(step_powered_on(Some(1), &on, true), Some(2));
    assert_eq!(step_powered_on(Some(1), &on, false), Some(0));
}

#[test]
fn with_no_other_powered_on_vm_it_stays() {
    assert_eq!(step_powered_on(Some(0), &[true, false], true), None);
    assert_eq!(step_powered_on(Some(0), &[true, false], false), None);
    assert_eq!(step_powered_on(None, &[], true), None);
    assert_eq!(step_powered_on(None, &[false, true], true), Some(1));
}
