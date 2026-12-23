//! Read-only comparison of an existing overlay window with an independent auto tracker.
//! No input, graphics hooks, screenshots on disk, or writes to the landmark cache.
#[cfg(windows)]
fn main() {
    use dia4_overlay_lib::{overlay, worker};
    use std::{
        sync::{atomic::Ordering, mpsc, Arc},
        time::{Duration, Instant},
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, IsWindowVisible};
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
    let class = wide("Dia4NativeMap");
    let title = wide("Diablo IV 경로");
    let shared = Arc::new(worker::WorkerShared::default());
    let (send, recv) = mpsc::channel();
    let start = Instant::now();
    let handle = worker::spawn(shared.clone(), None, move |ev| {
        let _ = send.send(ev);
    })
    .unwrap();
    let mut last = String::new();
    let mut state = String::from("waiting");
    let mut score = 0.;
    let mut changed = start;
    let seconds = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(30u64)
        .min(180);
    while start.elapsed() < Duration::from_secs(seconds) {
        if let Ok(e) = recv.recv_timeout(Duration::from_millis(40)) {
            state = format!(
                "{} {}x{} {} {} {}",
                e.screen_state,
                e.window.width,
                e.window.height,
                e.pinned_route_id.as_deref().unwrap_or("-"),
                if e.minimap.is_some() {
                    "HUD"
                } else if e.world_map.is_some() {
                    "Tab"
                } else {
                    "-"
                },
                if e.world_map.is_some() { "" } else { &e.status }
            );
            score = e.best_minimap_score;
        }
        let hwnd = unsafe { FindWindowW(class.as_ptr(), title.as_ptr()) };
        let shown = if hwnd.is_null() {
            "absent"
        } else if unsafe { IsWindowVisible(hwnd) } != 0 {
            "on"
        } else {
            "off"
        };
        let win = overlay::find_diablo_window(None);
        let status = format!(
            "jitter={} lost={} last_ms={} raw={}x{} origin={},{} active={} trackable={} layer={} {}",
            shared.bar_jitter.load(Ordering::Relaxed),
            shared.hud_losses.load(Ordering::Relaxed),
            shared.last_hud_gap_ms.load(Ordering::Relaxed),
            win.width,
            win.height,
            win.x,
            win.y,
            win.is_foreground,
            win.can_track(),
            shown,
            state
        );
        if status != last || changed.elapsed() > Duration::from_secs(5) {
            println!("{}ms {} {:.2}", start.elapsed().as_millis(), status, score);
            last = status;
            changed = Instant::now();
        }
    }
    shared.stopping.store(true, Ordering::Relaxed);
    handle.thread().unpark();
    handle.join().unwrap();
}
#[cfg(not(windows))]
fn main() {}
