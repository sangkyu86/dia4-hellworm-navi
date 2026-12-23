//! Ordinary map window used only when the game is absent.
use super::{panel, register, wide, window, Atlas, Bounds, Renderer, EVENT_ACTION, EVENT_LAYOUT};
use std::{
    cell::{Cell, RefCell},
    io, mem,
    ptr::{null, null_mut},
    rc::Rc,
};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*};

const CLASS: &str = "Dia4DesktopMap";

struct State {
    panel: HWND,
    atlas: Rc<Atlas>,
    selection: Cell<(usize, bool, bool)>,
    renderer: RefCell<Renderer>,
    header: Cell<i32>,
}

pub struct Desktop {
    pub hwnd: HWND,
    state: Box<State>,
}

fn client(hwnd: HWND) -> Bounds {
    unsafe {
        let mut r: RECT = mem::zeroed();
        let mut pt: POINT = mem::zeroed();
        GetClientRect(hwnd, &mut r);
        ClientToScreen(hwnd, &mut pt);
        Bounds {
            x: pt.x,
            y: pt.y,
            w: r.right,
            h: r.bottom,
        }
    }
}

// Compute sizes in client pixels, excluding the title bar and settings row.
fn map_size(aspect: f32, width: i32, height: i32) -> (i32, i32) {
    let w = width.min((height as f32 * aspect).round() as i32).max(1);
    (w, (w as f32 / aspect).round().max(1.0) as i32)
}

impl State {
    fn aspect(&self) -> f32 {
        let (i, all, _) = self.selection.get();
        if all {
            self.atlas.sanctuary_aspect_ratio
        } else {
            self.atlas
                .routes
                .get(i)
                .unwrap_or(&self.atlas.routes[0])
                .aspect_ratio
        }
    }

    unsafe fn place_panel(&self, hwnd: HWND) {
        if GetParent(self.panel) != hwnd {
            return;
        }
        let mut panel: RECT = mem::zeroed();
        GetClientRect(self.panel, &mut panel);
        SetWindowPos(
            self.panel,
            null_mut(),
            (client(hwnd).w - panel.right) / 2,
            0,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

unsafe fn work_area(hwnd: HWND) -> RECT {
    let mut info: MONITORINFO = mem::zeroed();
    info.cbSize = mem::size_of::<MONITORINFO>() as u32;
    GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info);
    info.rcWork
}

unsafe fn trim(hwnd: HWND, header: i32) -> (i32, i32) {
    let mut r: RECT = mem::zeroed();
    super::dpi::adjust(
        &mut r,
        WS_OVERLAPPEDWINDOW,
        WS_EX_APPWINDOW,
        super::dpi::window(hwnd),
    );
    (r.right - r.left, r.bottom - r.top + header)
}

impl Desktop {
    pub fn new(panel: HWND, atlas: Rc<Atlas>) -> io::Result<Self> {
        unsafe {
            register(CLASS, Some(proc), null_mut())?;
            let hwnd = window(
                CLASS,
                "지옥벌레 경로",
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                WS_EX_APPWINDOW,
                null_mut(),
                0,
            )?;
            let desktop = Self {
                hwnd,
                state: Box::new(State {
                    panel,
                    atlas,
                    selection: Cell::new((usize::MAX, false, true)),
                    renderer: RefCell::new(Renderer::default()),
                    header: Cell::new(0),
                }),
            };
            let mut area: RECT = mem::zeroed();
            if SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut area as *mut RECT).cast(), 0) == 0 {
                return Err(io::Error::last_os_error());
            }
            let scale = super::dpi::window(hwnd) as i32;
            let (aw, ah) = (area.right - area.left, area.bottom - area.top);
            let w = (aw * 4 / 5).min(1080 * scale / 96);
            let h = (ah * 4 / 5).min(720 * scale / 96);
            SetWindowPos(
                hwnd,
                null_mut(),
                area.left + (aw - w) / 2,
                area.top + (ah - h) / 2,
                w,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            SetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
                desktop.state.as_ref() as *const State as isize,
            );
            Ok(desktop)
        }
    }

    pub fn area(&self) -> Bounds {
        client(self.hwnd)
    }

    pub fn update(&self, shown: bool, route: usize, all: bool, show_extra: bool, header: i32) {
        unsafe {
            let visible = IsWindowVisible(self.hwnd) != 0;
            if !shown {
                if visible {
                    ShowWindow(self.hwnd, SW_HIDE);
                    *self.state.renderer.borrow_mut() = Renderer::default();
                }
                return;
            }
            let old_aspect = self.state.aspect();
            let changed =
                self.state.selection.replace((route, all, show_extra)) != (route, all, show_extra);
            let old_header = self.state.header.replace(header);
            if changed {
                let name = if all {
                    "성역 전체"
                } else {
                    &self.state.atlas.routes[route].name
                };
                SetWindowTextW(self.hwnd, wide(&format!("지옥벌레 경로 · {name}")).as_ptr());
                InvalidateRect(self.hwnd, null(), 0);
            }
            if old_header != header || old_aspect != self.state.aspect() || !visible {
                if IsIconic(self.hwnd) == 0 && IsZoomed(self.hwnd) == 0 {
                    let mut r: RECT = mem::zeroed();
                    GetWindowRect(self.hwnd, &mut r);
                    let work = work_area(self.hwnd);
                    let (tw, th) = trim(self.hwnd, header);
                    let (mw, mh) = map_size(
                        self.state.aspect(),
                        self.area().w.min(work.right - work.left - tw),
                        work.bottom - work.top - th,
                    );
                    let (w, h) = (mw + tw, mh + th);
                    let x = r.left.min(work.right - w).max(work.left);
                    let y = r.top.min(work.bottom - h).max(work.top);
                    SetWindowPos(
                        self.hwnd,
                        null_mut(),
                        x,
                        y,
                        w,
                        h,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                self.state.place_panel(self.hwnd);
                InvalidateRect(self.hwnd, null(), 0);
            }
            if !visible {
                ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
        }
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::canvas::DrawingSystem;

    #[test]
    fn desktop_header_is_a_child_while_the_game_panel_stays_topmost() {
        let _drawing = DrawingSystem::start().unwrap();
        let atlas = Rc::new(Atlas::load().unwrap());
        unsafe {
            register("Dia4NativePanel", Some(DefWindowProcW), null_mut()).unwrap();
            let layer = window(
                "STATIC",
                "Test layer",
                WS_POPUP,
                WS_EX_TOPMOST,
                null_mut(),
                0,
            )
            .unwrap();
            let mut panel = panel::Panel::new(&atlas).unwrap();
            let desk = Desktop::new(panel.hwnd, atlas.clone()).unwrap();
            panel.set_host(desk.hwnd, true).unwrap();
            assert_eq!(GetParent(panel.hwnd), desk.hwnd);
            for hwnd in [desk.hwnd, panel.hwnd] {
                assert_eq!(
                    GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST,
                    0
                );
            }
            assert_eq!(
                GetWindowLongPtrW(desk.hwnd, GWL_STYLE) as u32 & WS_OVERLAPPEDWINDOW,
                WS_OVERLAPPEDWINDOW
            );
            assert_eq!(
                GetWindowLongPtrW(desk.hwnd, GWL_EXSTYLE) as u32
                    & (WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_NOACTIVATE),
                0
            );
            // Exercise real resize messages with the settings expanded and collapsed.
            for (all, header) in [(false, 140), (true, 26)] {
                desk.state.selection.set((0, all, true));
                desk.state.header.set(header);
                let aspect = desk.state.aspect();
                let (tw, th) = trim(desk.hwnd, header);
                for edge in [WMSZ_RIGHT, WMSZ_BOTTOM, WMSZ_TOPLEFT, WMSZ_BOTTOMRIGHT] {
                    let mut proposed = RECT {
                        left: 25,
                        top: 32,
                        right: 1010,
                        bottom: 796,
                    };
                    SendMessageW(
                        desk.hwnd,
                        WM_SIZING,
                        edge as usize,
                        (&mut proposed as *mut RECT) as isize,
                    );
                    let w = proposed.right - proposed.left - tw;
                    let h = proposed.bottom - proposed.top - th;
                    assert!((w as f32 - h as f32 * aspect).abs() < 1.);
                }
            }
            let a = desk.area();
            let mut r: RECT = mem::zeroed();
            GetWindowRect(desk.hwnd, &mut r);
            SetWindowPos(
                desk.hwnd,
                null_mut(),
                r.left + 25,
                r.top + 15,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            assert_eq!(
                desk.area(),
                Bounds {
                    x: a.x + 25,
                    y: a.y + 15,
                    ..a
                }
            );
            assert_eq!(
                GetWindowLongPtrW(desk.hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST,
                0
            );
            let dc = GetDC(desk.hwnd);
            for (route, all, w, h) in [(0, false, 960, 540), (2, true, 800, 600)] {
                desk.state
                    .renderer
                    .borrow_mut()
                    .paint_desktop(dc, &atlas, route, all, true, w, h)
                    .unwrap();
            }
            ReleaseDC(desk.hwnd, dc);
            panel.set_host(layer, false).unwrap();
            assert!(GetWindow(panel.hwnd, GW_OWNER).is_null());
            assert_ne!(
                GetWindowLongPtrW(panel.hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST,
                0
            );
            // Exercise the same preview -> game -> F9 path without requiring a
            // running game or keyboard input. Keep the test popup off-screen.
            use crate::native::{diagnostics::Health, Interface, Options, WorkerShared, MAP_CLASS};
            use dia4_overlay_lib::{overlay::primary_screen_rect, worker::AutoVisionEvent};
            register(MAP_CLASS, Some(DefWindowProcW), null_mut()).unwrap();
            panel.use_builtin();
            panel.set_host(desk.hwnd, true).unwrap();
            let preview = AutoVisionEvent {
                window: primary_screen_rect(),
                screen_state: "other".into(),
                pinned_route_id: None,
                world_map: None,
                minimap: None,
                best_world_score: 0.,
                best_minimap_score: 0.,
                ocr_text: Some("private OCR".into()),
                ocr_route_hint: None,
                searching: false,
                status: "대기".into(),
            };
            let mut game = preview.clone();
            game.window.found = true;
            game.window.is_foreground = true;
            game.window.x = -24000;
            game.window.window_title = "private title".into();
            let mut ui = Interface {
                atlas,
                opts: Options {
                    sanctuary: false,
                    hide_extra: false,
                    compatibility: false,
                    hide_boss: false,
                    hotkeys: crate::native::hotkeys::DEFAULT,
                },
                renderer: Renderer::default(),
                layer,
                panel,
                desktop: desk,
                shared: std::sync::Arc::new(WorkerShared::default()),
                event: preview,
                selected: 0,
                manual: None,
                preview_route: 0,
                open: true,
                visible: true,
                settings_warning: false,
                health: Health::new(true, true),
            };
            ui.frame(game.clone());
            ui.draw().unwrap();
            let hwnd = ui.panel.hwnd;
            assert_ne!(IsWindowVisible(hwnd), 0);
            assert_eq!(IsWindowVisible(ui.layer), 0);
            assert!(GetWindow(hwnd, GW_OWNER).is_null());
            assert_ne!(
                GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT,
                0
            );
            let mut notice = crate::native::boss::Notice::default();
            let spawn = 1_797_854_400;
            notice.update(&game.window, spawn - 300).unwrap();
            let alert = FindWindowW(
                wide(MAP_CLASS).as_ptr(),
                wide("Diablo IV 월드보스 알림").as_ptr(),
            );
            assert!(!alert.is_null() && IsWindowVisible(alert) != 0);
            let flags = WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;
            assert_eq!(GetWindowLongPtrW(alert, GWL_EXSTYLE) as u32 & flags, flags);
            notice.hide();
            notice.update(&game.window, spawn - 299).unwrap();
            assert_eq!(IsWindowVisible(alert), 0);
            notice.update(&game.window, spawn - 240).unwrap();
            assert_ne!(IsWindowVisible(alert), 0);
            notice.update(&game.window, spawn - 236).unwrap();
            assert_eq!(IsWindowVisible(alert), 0);
            drop(notice);
            ui.toggle_panel().unwrap();
            assert!(ui.open && ui.panel.height() >= 140);
            assert_eq!(
                GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT,
                0
            );
            ui.action(panel::ROUTE, 3).unwrap();
            assert_eq!(ui.manual, Some(2));
            assert_eq!(
                ui.shared.config.lock().unwrap().manual_route_id.as_deref(),
                Some(ui.atlas.routes[2].id.as_str())
            );
            assert!(!ui.diagnostics().contains("private"));
            ui.toggle_panel().unwrap();
            ShowWindow(hwnd, SW_HIDE);
            ui.check_windows().unwrap();
            assert_ne!(IsWindowVisible(hwnd), 0);
            assert_eq!(ui.health.repairs, 1);
            assert_ne!(ui.layer, layer);
            ui.toggle_visible().unwrap();
            ui.health.last_repair = None;
            ui.check_windows().unwrap();
            assert_eq!(IsWindowVisible(hwnd), 0);
            assert_eq!(ui.health.repairs, 1);
            ui.toggle_visible().unwrap();
            game.window.is_foreground = false;
            game.window.background = dia4_overlay_lib::overlay::Background::Uncovered;
            game.screen_state = "in_game".into();
            game.minimap = Some(dia4_overlay_lib::worker::AutoMiniMatch {
                route_id: ui.atlas.routes[2].id.clone(),
                confidence: 0.9,
                player_x: 0.5,
                player_y: 0.45,
                minimap_rect: dia4_overlay_lib::vision::NormRect {
                    x: 0.75,
                    y: 0.1,
                    width: 0.125,
                    height: 0.25,
                },
                view_span_x: 0.4,
                view_span_y: 0.4,
            });
            ui.frame(game.clone());
            ui.draw().unwrap();
            assert_ne!(IsWindowVisible(ui.layer), 0);
            assert_ne!(IsWindowVisible(hwnd), 0);
            if dia4_overlay_lib::compatibility::use_exclusion() {
                for expected in [WDA_NONE, WDA_EXCLUDEFROMCAPTURE] {
                    ui.action(panel::CAPTURE, 0).unwrap();
                    for handle in [ui.layer, hwnd] {
                        let mut affinity = u32::MAX;
                        assert_ne!(GetWindowDisplayAffinity(handle, &mut affinity), 0);
                        assert_eq!(affinity, expected);
                        assert_ne!(
                            GetWindowLongPtrW(handle, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT,
                            0
                        );
                    }
                }
            }
            game.window.background = dia4_overlay_lib::overlay::Background::Covered;
            ui.frame(game);
            ui.draw().unwrap();
            ui.check_windows().unwrap();
            assert_eq!(IsWindowVisible(hwnd), 0);
            assert_eq!(ui.health.repairs, 1);
            assert_eq!(IsWindowVisible(ui.layer), 0);
            DestroyWindow(ui.layer);
        }
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // The UI thread owns the boxed state and clears the pointer before destruction.
    let Some(state) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State).as_ref() else {
        return DefWindowProcW(hwnd, msg, wp, lp);
    };
    match msg {
        WM_CLOSE => {
            PostMessageW(state.panel, EVENT_ACTION, panel::ASK_EXIT as usize, 0);
            0
        }
        WM_GETMINMAXINFO => {
            let info = &mut *(lp as *mut MINMAXINFO);
            let work = work_area(hwnd);
            let (tw, th) = trim(hwnd, state.header.get());
            let aspect = state.aspect();
            let (mw, mh) = map_size(
                aspect,
                work.right - work.left - tw,
                work.bottom - work.top - th,
            );
            let min = (560 * super::dpi::window(hwnd) as i32 / 96).min(mw);
            info.ptMinTrackSize = POINT {
                x: min + tw,
                y: (min as f32 / aspect).round() as i32 + th,
            };
            info.ptMaxSize = POINT {
                x: mw + tw,
                y: mh + th,
            };
            info.ptMaxPosition = POINT {
                x: (work.right - work.left - mw - tw) / 2,
                y: (work.bottom - work.top - mh - th) / 2,
            };
            0
        }
        WM_SIZING => {
            let r = &mut *(lp as *mut RECT);
            let edge = wp as u32;
            let (tw, th) = trim(hwnd, state.header.get());
            let aspect = state.aspect();
            if matches!(edge, WMSZ_TOP | WMSZ_BOTTOM) {
                r.right = r.left + tw + ((r.bottom - r.top - th) as f32 * aspect).round() as i32;
            } else {
                let height = th + ((r.right - r.left - tw) as f32 / aspect).round() as i32;
                if matches!(edge, WMSZ_TOPLEFT | WMSZ_TOPRIGHT) {
                    r.top = r.bottom - height;
                } else {
                    r.bottom = r.top + height;
                }
            }
            1
        }
        WM_DPICHANGED => {
            let r = &*(lp as *const RECT);
            SetWindowPos(
                hwnd,
                null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
            0
        }
        WM_SIZE => {
            if IsIconic(hwnd) == 0 {
                state.place_panel(hwnd);
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_EXITSIZEMOVE => {
            PostMessageW(state.panel, EVENT_LAYOUT, 0, 0);
            0
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut paint = mem::zeroed();
            let dc = BeginPaint(hwnd, &mut paint);
            let area = client(hwnd);
            let top = state.header.get();
            SetDCBrushColor(dc, 0x00170602);
            FillRect(
                dc,
                &RECT {
                    left: 0,
                    top: 0,
                    right: area.w,
                    bottom: top,
                },
                GetStockObject(DC_BRUSH).cast(),
            );
            SetViewportOrgEx(dc, 0, top, null_mut());
            let (route, all, show_extra) = state.selection.get();
            if route < state.atlas.routes.len() {
                if let Ok(mut renderer) = state.renderer.try_borrow_mut() {
                    if renderer
                        .paint_desktop(
                            dc,
                            &state.atlas,
                            route,
                            all,
                            show_extra,
                            area.w,
                            area.h - top,
                        )
                        .is_err()
                    {
                        DrawTextW(
                            dc,
                            wide("지도를 불러올 수 없습니다").as_ptr(),
                            -1,
                            &mut paint.rcPaint,
                            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                        );
                    }
                }
            }
            EndPaint(hwnd, &paint);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
