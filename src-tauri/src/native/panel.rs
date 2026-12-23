use super::{
    canvas::Bounds,
    data::{Atlas, Options},
    panel_fallback::{Menu, Page},
    tray, window, EVENT_ACTION, EVENT_LAYOUT,
};
use raw_window_handle::{HandleError, HasWindowHandle, Win32WindowHandle, WindowHandle};
use serde::Deserialize;
use std::{
    cell::RefCell,
    collections::VecDeque,
    io::{self, Read},
    num::NonZeroIsize,
    ptr::null,
};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*};
use wry::{WebContext, WebView, WebViewBuilder};

pub const CLOSE: u16 = 101;
pub const ROUTE: u16 = 102;
pub const MODE: u16 = 103;
pub const EXTRA: u16 = 104;
pub const ASK_EXIT: u16 = 105;
pub const EXIT: u16 = 106;
pub const READY: u16 = 107;
pub const HIDE: u16 = 108;
pub const OPEN: u16 = 109;
pub const TRAY_MENU: u16 = 110;
pub const DIAG: u16 = 111;
pub const COMPAT: u16 = 113;
pub const KEYS: u16 = 116;
pub const BOSS: u16 = 114;
pub const CAPTURE: u16 = 115;
pub const RESTORE: u16 = 112;
pub const HEALTH_TIMER: usize = 2;

thread_local! {
    static DEFERRED: RefCell<VecDeque<MSG>> = const { RefCell::new(VecDeque::new()) };
}

pub(super) unsafe fn next_message(msg: &mut MSG) -> i32 {
    if let Some(pending) = DEFERRED.with_borrow_mut(|queue| queue.pop_front()) {
        *msg = pending;
        1
    } else {
        GetMessageW(msg, std::ptr::null_mut(), 0, 0)
    }
}

pub unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let menu = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<Menu>;
    match msg {
        // The main loop normally consumes these before DispatchMessageW. A native
        // menu or WebView startup can dispatch them here from a nested loop.
        EVENT_ACTION | EVENT_LAYOUT | WM_HOTKEY
            if msg != WM_HOTKEY || (1..=super::hotkeys::LAST as usize).contains(&wp) =>
        {
            DEFERRED.with_borrow_mut(|queue| {
                queue.push_back(MSG {
                    hwnd,
                    message: msg,
                    wParam: wp,
                    lParam: lp,
                    ..std::mem::zeroed()
                })
            });
            0
        }
        WM_CREATE => {
            tray::add(hwnd);
            0
        }
        WM_TIMER if wp == tray::RETRY_TIMER => {
            tray::add(hwnd);
            0
        }
        id if id >= 0xc000 && id == tray::taskbar_created() => {
            tray::add(hwnd);
            0
        }
        tray::CALLBACK => {
            if let Some(id) = tray::action(lp) {
                PostMessageW(hwnd, EVENT_ACTION, id as usize, wp as isize);
            }
            0
        }
        WM_DESTROY => {
            tray::remove(hwnd);
            0
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut paint = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut paint);
            if let Some(menu) = menu.as_ref().and_then(|m| m.try_borrow().ok()) {
                menu.paint(dc);
            }
            EndPaint(hwnd, &paint);
            0
        }
        WM_KEYDOWN | WM_LBUTTONDOWN | WM_LBUTTONUP => {
            if let Some(mut menu) = menu.as_ref().and_then(|m| m.try_borrow_mut().ok()) {
                if !menu.open && msg == WM_LBUTTONUP {
                    PostMessageW(hwnd, EVENT_ACTION, OPEN as usize, 0);
                } else {
                    menu.input(hwnd, msg, wp, lp);
                }
            }
            0
        }
        WM_CLOSE => {
            PostMessageW(hwnd, EVENT_ACTION, ASK_EXIT as usize, 0);
            0
        }
        WM_DPICHANGED => {
            PostMessageW(hwnd, EVENT_LAYOUT, 0, 0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

// The host outlives its WebView. Drop the child before destroying the HWND.
struct Host(NonZeroIsize);
impl HasWindowHandle for Host {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        Ok(unsafe { WindowHandle::borrow_raw(Win32WindowHandle::new(self.0).into()) })
    }
}

fn create_web(hwnd: HWND) -> Option<WebView> {
    let mut html = String::new();
    flate2::read::GzDecoder::new(&include_bytes!("../../resources/settings.html.gz")[..])
        .read_to_string(&mut html)
        .ok()?;
    let host = Host(NonZeroIsize::new(hwnd as isize)?);
    let mut context = WebContext::new(Some(dia4_overlay_lib::data_dir()?.join("settings-webview")));
    let initial_document = std::cell::Cell::new(true);
    WebViewBuilder::new_with_web_context(&mut context)
        .with_html(html)
        .with_visible(false)
        .with_focused(false)
        .with_background_color((2, 6, 23, 255))
        .with_devtools(false)
        .with_navigation_handler(move |url| {
            url == "about:blank"
                || (url.starts_with("data:text/html") && initial_document.replace(false))
        })
        .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
        .with_ipc_handler(move |req| {
            #[derive(Deserialize)]
            struct Message {
                action: String,
                value: Option<String>,
            }
            let Ok(m) = serde_json::from_str::<Message>(req.body()) else {
                return;
            };
            let (id, value) = match (m.action.as_str(), m.value.as_deref()) {
                ("keys", Some("0")) => (KEYS, 0),
                ("keys", Some("1")) => (KEYS, 1),
                ("keys", Some("2")) => (KEYS, 2),
                ("ready", _) => (READY, 0),
                ("exit", _) => (EXIT, 0),
                ("close", _) => (CLOSE, 0),
                ("hide", _) => (HIDE, 0),
                ("route", Some("")) => (ROUTE, 0),
                ("route", Some(v)) => match v.parse::<u16>() {
                    Ok(i) => (ROUTE, i),
                    Err(_) => return,
                },
                ("compatibility", Some("0")) => (COMPAT, 0),
                ("compatibility", Some("1")) => (COMPAT, 1),
                ("boss", Some("0")) => (BOSS, 0),
                ("boss", Some("1")) => (BOSS, 1),
                ("extra", Some("0")) => (EXTRA, 0),
                ("extra", Some("1")) => (EXTRA, 1),
                ("mode", Some("0")) => (MODE, 0),
                ("mode", Some("1")) => (MODE, 1),
                _ => return,
            };
            unsafe {
                PostMessageW(hwnd, EVENT_ACTION, id as usize, value as isize);
            }
        })
        .build_as_child(&host)
        .ok()
}

pub struct Panel {
    pub hwnd: HWND,
    menu: Box<RefCell<Menu>>,
    web: Option<WebView>,
    tried: bool,
    ready: bool,
    web_visible: bool,
    bounds: Option<Bounds>,
    desktop: bool,
    shown: bool,
    epoch: u32,
    confirm: u32,
    dirty: bool,
}
impl Panel {
    pub fn new(atlas: &Atlas) -> io::Result<Self> {
        let menu = Box::new(RefCell::new(Menu::new(
            std::iter::once("현재 지역 자동 선택".into())
                .chain(atlas.routes.iter().map(|r| r.name.clone()))
                .collect(),
        )));
        unsafe {
            let hwnd = window(
                "Dia4NativePanel",
                "Diablo IV Hellworm Overlay",
                WS_POPUP | WS_CLIPCHILDREN,
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_APPWINDOW,
                std::ptr::null_mut(),
                0,
            )?;
            // The compact status strip uses per-pixel alpha. Only the open
            // settings window uses SetLayeredWindowAttributes.
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, menu.as_ref() as *const _ as isize);
            Ok(Self {
                hwnd,
                menu,
                web: None,
                tried: false,
                ready: false,
                web_visible: false,
                bounds: None,
                desktop: false,
                shown: false,
                epoch: 0,
                confirm: 0,
                dirty: true,
            })
        }
    }
    pub fn set_host(&mut self, owner: HWND, desktop: bool) -> io::Result<()> {
        if self.switch_host(owner, desktop).is_err() {
            // A WebView child can prevent a window style or parent change.
            self.use_builtin();
            self.switch_host(owner, desktop)?;
        }
        Ok(())
    }

    fn switch_host(&mut self, owner: HWND, desktop: bool) -> io::Result<()> {
        if self.desktop == desktop {
            return Ok(());
        }
        unsafe {
            ShowWindow(self.hwnd, SW_HIDE);
            let style = GetWindowLongPtrW(self.hwnd, GWL_STYLE) as u32;
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32;
            if desktop {
                // A child is clipped to the header and moves with the map window.
                if dia4_overlay_lib::compatibility::use_exclusion() {
                    SetWindowDisplayAffinity(self.hwnd, WDA_NONE);
                }
                SetWindowLongPtrW(self.hwnd, GWLP_HWNDPARENT, 0);
                SetWindowPos(
                    self.hwnd,
                    HWND_NOTOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                );
                SetWindowLongPtrW(
                    self.hwnd,
                    GWL_EXSTYLE,
                    (ex & !(WS_EX_TOPMOST
                        | WS_EX_LAYERED
                        | WS_EX_APPWINDOW
                        | WS_EX_TRANSPARENT
                        | WS_EX_NOACTIVATE)) as isize,
                );
                SetWindowLongPtrW(
                    self.hwnd,
                    GWL_STYLE,
                    ((style & !WS_POPUP) | WS_CHILD) as isize,
                );
                SetParent(self.hwnd, owner);
                if GetParent(self.hwnd) != owner {
                    return Err(io::Error::last_os_error());
                }
            } else {
                SetParent(self.hwnd, std::ptr::null_mut());
                SetWindowLongPtrW(
                    self.hwnd,
                    GWL_STYLE,
                    ((style & !WS_CHILD) | WS_POPUP) as isize,
                );
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, (ex | WS_EX_APPWINDOW) as isize);
                // The route layer is hidden or replaced independently of settings.
                SetWindowLongPtrW(self.hwnd, GWLP_HWNDPARENT, 0);
                if GetWindowLongPtrW(self.hwnd, GWL_STYLE) as u32 & WS_CHILD != 0
                    || !GetWindow(self.hwnd, GW_OWNER).is_null()
                {
                    return Err(io::Error::other("설정 창 분리 실패"));
                }
                super::overlay::apply_overlay_flags(self.hwnd as isize, true, true)
                    .map_err(io::Error::other)?;
            }
            SetWindowPos(
                self.hwnd,
                if desktop { HWND_TOP } else { HWND_TOPMOST },
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOMOVE | SWP_FRAMECHANGED,
            );
        }
        self.desktop = desktop;
        self.bounds = None;
        self.shown = false;
        self.dirty = true;
        Ok(())
    }

    pub fn use_builtin(&mut self) {
        self.web.take();
        self.web_visible = false;
        self.ready = false;
        self.tried = true;
        self.invalidate();
    }

    pub fn invalidate(&mut self) {
        self.bounds = None;
        self.shown = false;
        self.dirty = true;
    }

    pub fn height(&self) -> i32 {
        self.bounds.map_or(0, |b| b.h)
    }

    pub fn ready(&mut self) {
        self.ready = true;
        self.dirty = true;
    }
    pub fn ask_exit(&mut self) {
        self.menu.borrow_mut().select_page(Page::Confirm);
        self.confirm = self.confirm.wrapping_add(1);
        self.dirty = true;
    }
    pub fn focus(&self) {
        if self.web_visible {
            if let Some(web) = &self.web {
                let _ = web.focus();
            }
        } else {
            unsafe {
                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(self.hwnd);
            }
        }
    }
    // Only update the open settings panel. Avoid resending all routes or
    // touching the map renderer on every countdown tick.
    pub fn tick_boss(&self) {
        if !self.shown {
            return;
        }
        if let Some(web) = self.web.as_ref().filter(|_| self.web_visible) {
            let _ = web.evaluate_script(&format!(
                "window.updateBossCountdown?.('{}')",
                super::boss::countdown()
            ));
        } else if self.menu.borrow().page == Page::Settings {
            unsafe {
                InvalidateRect(self.hwnd, null(), 0);
            }
        }
    }

    pub fn update(
        &mut self,
        area: Bounds,
        shown: bool,
        open: bool,
        pickers: bool,
        status: &str,
        choice: usize,
        opt: &Options,
    ) {
        let dpi = unsafe { super::dpi::window(self.hwnd) }.max(96);
        {
            let mut m = self.menu.borrow_mut();
            if open != m.open
                || !shown
                || (m.pickers && !pickers && matches!(m.page, Page::Routes | Page::Modes))
            {
                m.select_page(Page::Settings);
            }
            self.dirty |= m.open != open
                || m.pickers != pickers
                || m.status != status
                || m.choice != choice
                || m.overview != opt.sanctuary
                || m.keys != opt.hotkeys
                || m.show_boss == opt.hide_boss
                || m.show_extra == opt.hide_extra
                || m.compatibility != opt.compatibility
                || m.dpi != dpi
                || shown != self.shown;
            if m.status != status {
                status.clone_into(&mut m.status);
            }
            m.keys = opt.hotkeys;
            if !open && self.dirty {
                m.dpi = dpi;
                m.measure_status();
            }
            if open && (!m.open || !self.shown) && !self.desktop {
                unsafe {
                    SetLayeredWindowAttributes(self.hwnd, 0, 248, LWA_ALPHA);
                }
            }
            m.open = open;
            m.pickers = pickers;
            m.choice = choice;
            m.overview = opt.sanctuary;
            m.show_boss = !opt.hide_boss;
            m.show_extra = !opt.hide_extra;
            m.compatibility = opt.compatibility;
            m.dpi = dpi;
        }
        if shown && open && !self.tried && !dia4_overlay_lib::resources::light() {
            self.tried = true;
            self.web = create_web(self.hwnd);
        }
        let show_web = shown && open && self.ready && self.web.is_some();
        if !show_web && self.web_visible {
            if let Some(web) = &self.web {
                let _ = web.set_visible(false);
            }
            self.epoch = self.epoch.wrapping_add(1);
            self.confirm = 0;
            self.web_visible = false;
        }
        if !shown {
            if self.shown {
                unsafe {
                    ShowWindow(self.hwnd, SW_HIDE);
                }
            }
            self.shown = false;
            return;
        }
        let (w, h) = if show_web {
            (560, if pickers { 204 } else { 172 })
        } else {
            self.menu.borrow().size()
        };
        let px = |v: i32| (v * dpi as i32 + 48) / 96;
        let b = Bounds {
            x: if self.desktop {
                (area.w - px(w)) / 2
            } else {
                area.x + px(8)
            },
            y: if self.desktop { 0 } else { area.y + px(8) },
            w: px(w),
            h: px(h),
        };
        if !self.desktop && !open && (self.dirty || self.bounds != Some(b)) {
            let result = super::canvas::Canvas::new(b.w, b.h).and_then(|mut strip| {
                strip.paint_status(&self.menu.borrow())?;
                strip.present(self.hwnd, b)
            });
            if result.is_ok() {
                self.bounds = Some(b);
                self.dirty = false;
            } else {
                // Keep a readable GDI strip on systems without per-pixel composition.
                unsafe {
                    SetLayeredWindowAttributes(self.hwnd, 0, 185, LWA_ALPHA);
                }
            }
        }
        if self.bounds != Some(b) || (show_web && !self.web_visible) {
            self.bounds = Some(b);
            unsafe {
                SetWindowPos(
                    self.hwnd,
                    if self.desktop { HWND_TOP } else { HWND_TOPMOST },
                    b.x,
                    b.y,
                    b.w,
                    b.h,
                    SWP_NOACTIVATE,
                );
            }
            if let Some(web) = &self.web {
                let _ = web.set_bounds(wry::Rect {
                    position: wry::dpi::PhysicalPosition::new(0, 0).into(),
                    size: wry::dpi::PhysicalSize::new(b.w as u32, b.h as u32).into(),
                });
            }
            self.dirty = true;
        }
        if self.dirty {
            if let Some(web) = self.web.as_ref().filter(|_| show_web) {
                let m = self.menu.borrow();
                let routes: Vec<_> = m
                    .names
                    .iter()
                    .enumerate()
                    .skip(1)
                    .map(|(i, name)| serde_json::json!({"value": i.to_string(), "name": name}))
                    .collect();
                let state = serde_json::json!({"status":status, "routeName":"", "isLocked":false,
                    "pickers":pickers, "routes":routes, "choice": if choice == 0 { String::new() } else { choice.to_string() },
                    "version":env!("CARGO_PKG_VERSION"),"hotkeys":opt.hotkeys.map(super::hotkeys::label),"compatibility":opt.compatibility,"showBoss":!opt.hide_boss,"bossCountdown":super::boss::countdown(),"showExtra":!opt.hide_extra, "overview":opt.sanctuary, "confirmRequest":self.confirm, "epoch":self.epoch});
                let _ = web.evaluate_script(&format!("window.updateToolbar({state})"));
            }
            unsafe {
                InvalidateRect(self.hwnd, null(), 0);
            }
            self.dirty = false;
        }
        if !self.shown {
            unsafe {
                ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
        }
        self.shown = true;
        if show_web && !self.web_visible {
            if let Some(web) = &self.web {
                let _ = web.set_visible(true);
                let _ = web.focus();
            }
            self.web_visible = true;
        }
    }
}
impl Drop for Panel {
    fn drop(&mut self) {
        self.web.take();
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_fits_the_message_and_keeps_letters_opaque() {
        use crate::native::canvas::{Canvas, DrawingSystem};
        let _drawing = DrawingSystem::start().unwrap();
        let mut menu = Menu::new(vec![]);
        for dpi in [96, 120, 144, 192] {
            menu.dpi = dpi;
            menu.status = "Tab 지도 대기".into();
            menu.measure_status();
            let small = menu.size().0;
            menu.status = "미니맵 현재 위치 확인됨".into();
            menu.measure_status();
            let (w, h) = menu.size();
            assert!(small < w && w < 440);
            let px = |v| (v * dpi as i32 + 48) / 96;
            let mut strip = Canvas::new(px(w), px(h)).unwrap();
            strip.paint_status(&menu).unwrap();
            let pixels = strip.pixels();
            assert_eq!(pixels[0] >> 24, 128);
            assert!(pixels.iter().any(|p| *p >> 24 == 255 && *p & 255 > 220));
        }
    }

    #[test]
    fn nested_menu_dispatch_preserves_panel_readiness_and_hotkeys_in_order() {
        let hwnd = std::ptr::null_mut();
        unsafe {
            proc(hwnd, EVENT_ACTION, READY as usize, 0);
            proc(hwnd, WM_HOTKEY, 8, 0);
        }
        DEFERRED.with_borrow_mut(|queue| {
            let messages: Vec<_> = queue
                .drain(..)
                .map(|msg| (msg.message, msg.wParam))
                .collect();
            assert_eq!(messages, [(EVENT_ACTION, READY as usize), (WM_HOTKEY, 8)]);
        });
    }
}
