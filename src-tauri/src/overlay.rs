use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};

static CAPTURE_WARNING: AtomicBool = AtomicBool::new(false);

// The native UI owns all overlay HWNDs. Reset to capture exclusion on restart.
thread_local! {
    static INCLUDE_IN_CAPTURE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn include_in_capture() -> bool {
    INCLUDE_IN_CAPTURE.with(|v| v.get())
}

pub fn set_include_in_capture(enabled: bool) {
    INCLUDE_IN_CAPTURE.with(|v| v.set(enabled));
}

pub fn capture_warning() -> bool {
    CAPTURE_WARNING.load(Ordering::Relaxed)
}

// Display affinity is a best-effort compositor request. Window styles and
// position must still succeed: a non-click-through layer would block the game.
#[cfg(windows)]
fn apply_flags(
    style: impl FnOnce() -> Result<(), String>,
    affinity: impl FnOnce() -> Result<(), windows::core::Error>,
    degraded: impl FnOnce(i32),
) -> Result<(), String> {
    style()?;
    if let Err(err) = affinity() {
        degraded(err.code().0);
    }
    Ok(())
}

#[cfg(windows)]
fn affinity_failed(hr: i32) {
    if matches!(hr as u32, 0x80070008 | 0x8007000e | 0x800705aa | 0x800705af) {
        crate::resources::reduce_load();
    }
    if !CAPTURE_WARNING.swap(true, Ordering::Relaxed) {
        eprintln!("Overlay capture exclusion unavailable (0x{hr:08X})");
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    #[test]
    fn compositor_out_of_memory_is_nonfatal_but_input_style_failure_is_not() {
        let hr = 0x80070008u32 as i32;
        let mut observed = None;
        let result = apply_flags(
            || Ok(()),
            || {
                Err(windows::core::Error::from_hresult(windows::core::HRESULT(
                    hr,
                )))
            },
            |code| observed = Some(code),
        );
        assert!(result.is_ok());
        assert_eq!(observed, Some(hr));
        assert!(apply_flags(
            || Err("invalid window".into()),
            || unreachable!(),
            |_| unreachable!()
        )
        .is_err());
        assert!(apply_flags(|| Ok(()), || Ok(()), |_| unreachable!()).is_ok());
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowRectInfo {
    pub found: bool,
    pub is_foreground: bool,
    #[serde(default)]
    pub background: Background,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub window_title: String,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Background {
    #[default]
    Covered,
    Uncovered,
    Snipping,
}

impl WindowRectInfo {
    pub fn can_track(&self) -> bool {
        self.found && (self.is_foreground || self.background == Background::Uncovered)
    }
}

#[cfg(windows)]
mod win_impl {
    use super::{Background, WindowRectInfo};
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, RECT};
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, FindWindowW, GetAncestor, GetClassNameW, GetClientRect, GetForegroundWindow,
        GetSystemMetrics, GetWindowLongPtrW, GetWindowTextW, IsIconic, IsWindowVisible,
        SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, GA_ROOTOWNER, GWL_EXSTYLE,
        HWND_TOPMOST, SM_CXSCREEN, SM_CYSCREEN, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SWP_NOZORDER, WDA_EXCLUDEFROMCAPTURE, WS_EX_LAYERED, WS_EX_NOACTIVATE,
        WS_EX_TRANSPARENT,
    };

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn apply_overlay_flags(
        raw_hwnd: isize,
        click_through: bool,
        exclude_from_capture: bool,
    ) -> Result<(), String> {
        unsafe {
            let hwnd = HWND(raw_hwnd as *mut core::ffi::c_void);
            let cur_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let mut new_style = cur_style | (WS_EX_LAYERED.0 as isize);
            if click_through {
                new_style |= (WS_EX_TRANSPARENT.0 as isize) | (WS_EX_NOACTIVATE.0 as isize);
            } else {
                new_style &= !(WS_EX_TRANSPARENT.0 as isize);
                new_style &= !(WS_EX_NOACTIVATE.0 as isize);
            }
            super::apply_flags(
                || {
                    if cur_style != new_style {
                        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_style);
                        let mask =
                            (WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0 | WS_EX_NOACTIVATE.0) as isize;
                        if (GetWindowLongPtrW(hwnd, GWL_EXSTYLE) ^ new_style) & mask != 0 {
                            return Err("오버레이 창의 클릭 통과 설정에 실패했습니다.".into());
                        }
                    }
                    SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_NOZORDER,
                    )
                    .map_err(|e| format!("SetWindowPos: {e}"))
                },
                || {
                    if !crate::compatibility::use_exclusion() {
                        return Ok(());
                    }
                    let affinity = if exclude_from_capture && !super::include_in_capture() {
                        WDA_EXCLUDEFROMCAPTURE
                    } else {
                        windows::Win32::UI::WindowsAndMessaging::WDA_NONE
                    };
                    let mut current = 0;
                    if windows::Win32::UI::WindowsAndMessaging::GetWindowDisplayAffinity(
                        hwnd,
                        &mut current,
                    )
                    .is_ok()
                        && current == affinity.0
                    {
                        return Ok(());
                    }
                    SetWindowDisplayAffinity(hwnd, affinity)
                },
                super::affinity_failed,
            )
        }
    }

    pub fn primary_screen_rect() -> WindowRectInfo {
        unsafe {
            let w = GetSystemMetrics(SM_CXSCREEN).max(800);
            let h = GetSystemMetrics(SM_CYSCREEN).max(600);
            WindowRectInfo {
                found: false,
                is_foreground: true,
                background: Background::Covered,
                x: 0,
                y: 0,
                width: w,
                height: h,
                window_title: "Desktop Preview".to_string(),
            }
        }
    }

    use windows::Win32::Graphics::Dwm::{
        DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
    };

    unsafe fn cloaked(hwnd: HWND) -> bool {
        let mut flags = 0u32;
        DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&mut flags as *mut u32).cast(), 4).is_ok()
            && flags != 0
    }

    fn overlaps(a: &RECT, b: &RECT) -> bool {
        a.left.max(b.left) < a.right.min(b.right) && a.top.max(b.top) < a.bottom.min(b.bottom)
    }

    // Inspect only windows above the game. Extended bounds exclude invisible
    // resize borders on snapped windows and work with negative monitor origins.
    unsafe fn background(game: HWND, client: RECT) -> Background {
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;
        if cloaked(game) {
            return Background::Covered;
        }
        let mut above = game.0;
        let mut state = Background::Uncovered;
        for _ in 0..512 {
            above = wm::GetWindow(above, wm::GW_HWNDPREV);
            if above.is_null() {
                return state;
            }
            if wm::IsWindowVisible(above) == 0 || wm::IsIconic(above) != 0 {
                continue;
            }
            let mut pid = 0;
            wm::GetWindowThreadProcessId(above, &mut pid);
            if pid == std::process::id() {
                continue;
            }
            let mut bounds = RECT::default();
            let hwnd = HWND(above);
            // The common side-by-side case needs no compositor queries for
            // windows that are entirely outside the client, even with borders.
            if windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut bounds).is_err()
                || !overlaps(&client, &bounds)
            {
                continue;
            }
            let mut frame = RECT::default();
            if DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&mut frame as *mut RECT).cast(),
                std::mem::size_of::<RECT>() as u32,
            )
            .is_ok()
                && !overlaps(&client, &frame)
            {
                continue;
            }
            if cloaked(hwnd) {
                continue;
            }
            let mut name = [0u16; 96];
            let n = GetClassNameW(hwnd, &mut name) as usize;
            let class = &name[..n];
            if class
                .iter()
                .copied()
                .eq("Microsoft-Windows-SnipperCaptureForm".encode_utf16())
                || class
                    .iter()
                    .copied()
                    .eq("ScreenClippingHost".encode_utf16())
                || class
                    .iter()
                    .copied()
                    .eq("Microsoft-Windows-SnipperToolbar".encode_utf16())
            {
                state = Background::Snipping;
                continue;
            }
            let style = wm::GetWindowLongPtrW(above, wm::GWL_EXSTYLE) as u32;
            let passthrough = wm::WS_EX_TRANSPARENT | wm::WS_EX_LAYERED;
            if style & passthrough == passthrough {
                continue;
            }
            return Background::Covered;
        }
        Background::Covered
    }

    #[test]
    fn snapped_neighbors_do_not_cover_a_client_on_the_left_monitor() {
        let game = RECT {
            left: -1280,
            top: 20,
            right: 0,
            bottom: 740,
        };
        let mut neighbor = RECT {
            left: 0,
            top: 20,
            right: 1000,
            bottom: 740,
        };
        assert!(!overlaps(&game, &neighbor));
        neighbor.left = -10;
        assert!(overlaps(&game, &neighbor));
        neighbor.top = 740;
        assert!(!overlaps(&game, &neighbor));
    }

    struct SearchCtx {
        matched_hwnd: Option<HWND>,
        matched_title: String,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let mut buf = [0u16; 256];
        let len = GetWindowTextW(hwnd, &mut buf);
        if len > 0 {
            let title = String::from_utf16_lossy(&buf[..len as usize]);
            let trimmed = title.trim();
            if trimmed == "Diablo IV" || trimmed == "디아블로 IV" {
                let ctx = &mut *(lparam.0 as *mut SearchCtx);
                ctx.matched_hwnd = Some(hwnd);
                ctx.matched_title = trimmed.to_string();
                return BOOL(0);
            }
        }
        BOOL(1)
    }

    pub fn find_diablo_window(overlay_raw_hwnd: Option<isize>) -> WindowRectInfo {
        unsafe {
            let cls = to_wide("Diablo IV Main Window Class");
            let mut target_hwnd: Option<HWND> = None;
            let mut title_str = "Diablo IV".to_string();

            if let Ok(h) = FindWindowW(PCWSTR(cls.as_ptr()), PCWSTR::null()) {
                if !h.0.is_null() && IsWindowVisible(h).as_bool() {
                    target_hwnd = Some(h);
                }
            }

            // A launcher/splash or another game window can be first in the
            // class lookup. Prefer the actual foreground client of this class.
            let fg = GetForegroundWindow();
            if !fg.0.is_null() && target_hwnd != Some(fg) {
                let mut name = [0u16; 96];
                let n = GetClassNameW(fg, &mut name);
                if n > 0
                    && name[..n as usize] == cls[..cls.len() - 1]
                    && IsWindowVisible(fg).as_bool()
                {
                    target_hwnd = Some(fg);
                }
            }

            if target_hwnd.is_none() {
                let mut ctx = SearchCtx {
                    matched_hwnd: None,
                    matched_title: String::new(),
                };
                let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut SearchCtx as isize));
                if let Some(h) = ctx.matched_hwnd {
                    target_hwnd = Some(h);
                    title_str = ctx.matched_title;
                }
            }

            if let Some(hwnd) = target_hwnd {
                // A minimized game still owns the session. Do not capture
                // the desktop or open the standalone map while it is minimized.
                if IsIconic(hwnd).as_bool() {
                    return WindowRectInfo {
                        found: true,
                        is_foreground: false,
                        window_title: title_str,
                        ..primary_screen_rect()
                    };
                }
                let mut client_rect = RECT::default();
                if GetClientRect(hwnd, &mut client_rect).is_ok() {
                    let mut top_left = POINT {
                        x: client_rect.left,
                        y: client_rect.top,
                    };
                    let _ = ClientToScreen(hwnd, &mut top_left);
                    let w = (client_rect.right - client_rect.left).max(1);
                    let h = (client_rect.bottom - client_rect.top).max(1);
                    let overlay_fg = overlay_raw_hwnd
                        .map(|oh| {
                            !fg.0.is_null()
                                && GetAncestor(fg, GA_ROOTOWNER)
                                    == GetAncestor(HWND(oh as *mut core::ffi::c_void), GA_ROOTOWNER)
                        })
                        .unwrap_or(false);
                    let is_fg = (fg.0 == hwnd.0) || overlay_fg;

                    return WindowRectInfo {
                        found: true,
                        is_foreground: is_fg,
                        background: if is_fg {
                            Background::Covered
                        } else {
                            background(
                                hwnd,
                                RECT {
                                    left: top_left.x,
                                    top: top_left.y,
                                    right: top_left.x + w,
                                    bottom: top_left.y + h,
                                },
                            )
                        },
                        x: top_left.x,
                        y: top_left.y,
                        width: w,
                        height: h,
                        window_title: title_str,
                    };
                }
            }

            primary_screen_rect()
        }
    }
}

pub fn apply_overlay_flags(
    raw_hwnd: isize,
    click_through: bool,
    exclude_from_capture: bool,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        win_impl::apply_overlay_flags(raw_hwnd, click_through, exclude_from_capture)
    }
    #[cfg(not(windows))]
    {
        let _ = (raw_hwnd, click_through, exclude_from_capture);
        Ok(())
    }
}

pub fn find_diablo_window(overlay_raw_hwnd: Option<isize>) -> WindowRectInfo {
    #[cfg(windows)]
    {
        win_impl::find_diablo_window(overlay_raw_hwnd)
    }
    #[cfg(not(windows))]
    {
        let _ = overlay_raw_hwnd;
        WindowRectInfo {
            found: false,
            is_foreground: true,
            background: Background::Covered,
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            window_title: "Desktop".to_string(),
        }
    }
}

pub fn primary_screen_rect() -> WindowRectInfo {
    #[cfg(windows)]
    {
        win_impl::primary_screen_rect()
    }
    #[cfg(not(windows))]
    {
        WindowRectInfo {
            found: false,
            is_foreground: true,
            background: Background::Covered,
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            window_title: "Desktop".to_string(),
        }
    }
}
