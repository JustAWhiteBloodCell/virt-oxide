//! Quitting on Wayland after the console held the host's input.
//!
//! The console takes the desktop's shortcuts and the pointer through its
//! own objects on GPUI's wl_display. At exit GPUI disconnects that display;
//! anything of ours destroyed afterwards used freed memory and the app died
//! with SIGSEGV (`wl_proxy_destroy` → `wl_map_insert_at`). Each case runs
//! the real app in a headless sway, holds input, and quits.
//!
//! No sway (or no Linux): the cases say so and pass, as GPUI can't open a
//! window without a compositor.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

const CHILD: &str = "VO_WAYLAND_EXIT_CASE";

fn main() {
    if let Ok(case) = std::env::var(CHILD) {
        #[cfg(target_os = "linux")]
        child::run(&case);
        #[cfg(not(target_os = "linux"))]
        let _ = case;
        return;
    }
    let cases = [
        "quits_cleanly_after_input_was_captured_and_released",
        "quits_cleanly_with_input_still_captured",
        "quits_cleanly_after_capturing_twice",
    ];
    let Some(sway) = Sway::start() else {
        println!("skipped: no headless sway to run Wayland in");
        return;
    };
    let mut failed = Vec::new();
    for case in cases {
        let status = run_case(&sway, case);
        let ok = status.as_ref().is_some_and(|s| s.success());
        println!("test {case} ... {}", if ok { "ok" } else { "FAILED" });
        if !ok {
            failed.push(format!("{case}: {status:?}"));
        }
    }
    drop(sway);
    assert!(failed.is_empty(), "failed: {failed:#?}");
}

fn run_case(sway: &Sway, case: &str) -> Option<ExitStatus> {
    let mut child = Command::new(std::env::current_exe().ok()?)
        .env(CHILD, case)
        .env("XDG_RUNTIME_DIR", &sway.runtime)
        .env("WAYLAND_DISPLAY", &sway.socket)
        .env_remove("DISPLAY")
        .spawn()
        .ok()?;
    wait(&mut child, Duration::from_secs(60))
}

fn wait(child: &mut Child, limit: Duration) -> Option<ExitStatus> {
    let start = Instant::now();
    loop {
        if let Ok(Some(s)) = child.try_wait() {
            return Some(s);
        }
        if start.elapsed() > limit {
            let _ = child.kill();
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A sway with no screen or input devices, in a runtime folder of its own.
struct Sway {
    child: Child,
    runtime: PathBuf,
    socket: String,
}

impl Sway {
    fn start() -> Option<Self> {
        if !cfg!(target_os = "linux") {
            return None;
        }
        let runtime = std::env::temp_dir().join(format!("vo-wayland-exit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&runtime);
        std::fs::create_dir_all(&runtime).ok()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o700)).ok()?;
        }
        let config = runtime.join("config");
        std::fs::write(&config, "").ok()?;
        let child = Command::new("sway")
            .arg("-c")
            .arg(&config)
            .env("XDG_RUNTIME_DIR", &runtime)
            .env("WLR_BACKENDS", "headless")
            .env("WLR_LIBINPUT_NO_DEVICES", "1")
            .env("WLR_RENDERER", "pixman")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("DISPLAY")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut sway = Sway {
            child,
            runtime,
            socket: String::new(),
        };
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(10) {
            if let Some(s) = socket_in(&sway.runtime) {
                sway.socket = s;
                return Some(sway);
            }
            if let Ok(Some(_)) = sway.child.try_wait() {
                return None;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        None
    }
}

fn socket_in(dir: &Path) -> Option<String> {
    std::fs::read_dir(dir).ok()?.flatten().find_map(|e| {
        let name = e.file_name().into_string().ok()?;
        (name.starts_with("wayland-") && !name.ends_with(".lock")).then_some(name)
    })
}

impl Drop for Sway {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.runtime);
    }
}

#[cfg(target_os = "linux")]
mod child {
    use std::time::Duration;

    use gpui::{
        App, AppContext as _, Bounds, Context, IntoElement, Render, Styled as _, Window,
        WindowOptions, div, point, px, size,
    };
    use vo_ui::host_keys::{self, Hold};

    struct Blank;

    impl Render for Blank {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full()
        }
    }

    pub fn run(case: &str) {
        let case = case.to_string();
        gpui_platform::application().run(move |cx: &mut App| {
            vo_ui::init_components(cx);
            let bounds = Bounds::centered(None, size(px(640.), px(480.)), cx);
            let options = WindowOptions {
                window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                ..Default::default()
            };
            let opening = cx.open_window(options, |_, cx| cx.new(|_| Blank));
            cx.spawn(async move |cx| {
                let handle = opening.await.expect("a window opens on sway");
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                let held = handle
                    .update(cx, |_, window, cx| {
                        if case.ends_with("twice") {
                            // Locked, let go, then confined, as when a
                            // relative mouse is swapped for a tablet.
                            drop(capture(window, cx, true));
                            Some(capture(window, cx, false))
                        } else {
                            Some(capture(window, cx, true))
                        }
                    })
                    .expect("window");
                let keep = case.contains("still_captured");
                if keep {
                    // Held through the quit, as when the window is closed
                    // with the console grabbed.
                    let _ = cx.update(|cx| {
                        cx.set_global(Kept(held));
                    });
                } else {
                    drop(held);
                }
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
    }

    struct Kept(#[allow(dead_code)] Option<Captured>);
    impl gpui::Global for Kept {}

    type Captured = (
        Option<host_keys::HostKeysGrab>,
        Option<Box<dyn host_keys::PointerCapture>>,
    );

    /// What the console takes when clicked: the desktop's shortcuts, and
    /// the pointer (locked for a relative mouse, else confined).
    fn capture(window: &Window, cx: &App, relative: bool) -> Captured {
        let keys = host_keys::grab(window, cx);
        assert!(keys.is_some(), "sway inhibits shortcuts");
        let area = Bounds::new(point(px(10.), px(10.)), size(px(300.), px(200.)));
        let hold = Hold {
            area,
            relative,
            hide_cursor: relative,
        };
        (keys, host_keys::capture_pointer(window, hold, cx))
    }
}
