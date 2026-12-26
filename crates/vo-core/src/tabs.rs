//! Moving between the main window's tabs from the keyboard: Ctrl+Tab and
//! Ctrl+Shift+Tab go round Home and every VM tab, and in full screen
//! Ctrl+Alt+Right and Ctrl+Alt+Left go round the powered-on VMs, as in
//! VMware Workstation.

/// The tab after (or before) `active` among Home (`None`) and `count` VM
/// tabs, going round at the ends.
pub fn step_tab(active: Option<usize>, count: usize, forward: bool) -> Option<usize> {
    let n = count + 1;
    let at = active.map_or(0, |i| (i + 1).min(count));
    let next = if forward {
        (at + 1) % n
    } else {
        (at + n - 1) % n
    };
    next.checked_sub(1)
}

/// The next (or previous) VM tab after `active` whose `powered_on` is
/// true, going round at the ends. `None` when there is no other.
pub fn step_powered_on(active: Option<usize>, powered_on: &[bool], forward: bool) -> Option<usize> {
    let n = powered_on.len();
    if n == 0 {
        return None;
    }
    // From Home, forward starts at the first tab and back at the last.
    let start = match active {
        Some(i) => i.min(n - 1),
        None if forward => n - 1,
        None => 0,
    };
    (1..=n)
        .map(|k| {
            if forward {
                (start + k) % n
            } else {
                (start + n - k % n) % n
            }
        })
        .find(|&i| powered_on[i] && Some(i) != active)
}
