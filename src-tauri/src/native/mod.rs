mod boss;
mod canvas;
mod data;
mod desktop;
mod diagnostics;
mod dpi;
mod instance;
mod hotkeys;
mod map;
mod panel;
mod panel_fallback;
mod startup;
mod tray;

use canvas::{Bounds, DrawingSystem};
use data::{Atlas, Options};
use dia4_overlay_lib::{
    compatibility, overlay,
    worker::{self, AutoVisionEvent, WorkerShared},
};
use map::{Renderer, Scene};
use panel::Panel;
use std::{
    io, mem,
    ptr::{null, null_mut},
    sync::{atomic::Ordering, Arc, Mutex},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const EVENT_FRAME: u32 = WM_APP + 1;
const EVENT_ACTION: u32 = WM_APP + 2;
const EVENT_LAYOUT: u32 = WM_APP + 3;
const MAP_CLASS: &str = "Dia4NativeMap";
const MAP_TITLE: &str = "Diablo IV 경로";
// tauri-winres embeds the application's icon group under this resource ID.
const APP_ICON_ID: usize = 32512;
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
pub fn error(msg: &str) {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(msg).as_ptr(),
            wide("Dia4 Hellworm Overlay").as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

fn register(name: &str, handler: WNDPROC, background: HBRUSH) -> io::Result<()> {
    unsafe {
        let name = wide(name);
        let mut class: WNDCLASSW = mem::zeroed();
        class.hInstance = GetModuleHandleW(null());
        class.lpfnWndProc = handler;
        class.lpszClassName = name.as_ptr();
        class.hbrBackground = background;
        class.hIcon = LoadIconW(class.hInstance, APP_ICON_ID as _);
        class.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        if RegisterClassW(&class) == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}
fn window(
    class: &str,
    title: &str,
    style: u32,
    ex: u32,
    parent: HWND,
    id: u16,
) -> io::Result<HWND> {
    unsafe {
        let hwnd = CreateWindowExW(
            ex,
            wide(class).as_ptr(),
            wide(title).as_ptr(),
            style,
            0,
            0,
            1,
            1,
            parent,
            id as usize as _,
            GetModuleHandleW(null()),
            null(),
        );
        if hwnd.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(hwnd)
        }
    }
}

fn create_layer(title: &str) -> io::Result<HWND> {
    let hwnd = window(
        MAP_CLASS,
        title,
        WS_POPUP,
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        null_mut(),
        0,
    )?;
    if let Err(e) = overlay::apply_overlay_flags(hwnd as isize, true, true) {
        unsafe {
            DestroyWindow(hwnd);
        }
        return Err(io::Error::other(e));
    }
    Ok(hwnd)
}

unsafe fn raise(hwnd: HWND) {
    SetWindowPos(
        hwnd,
        HWND_TOPMOST,
        0,
        0,
        0,
        0,
        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
    );
}

struct Interface {
    atlas: std::rc::Rc<Atlas>,
    opts: Options,
    renderer: Renderer,
    layer: HWND,
    panel: Panel,
    desktop: desktop::Desktop,
    shared: Arc<WorkerShared>,
    event: AutoVisionEvent,
    selected: usize,
    manual: Option<usize>,
    preview_route: usize,
    open: bool,
    visible: bool,
    settings_warning: bool,
    health: diagnostics::Health,
}
impl Interface {
    fn config(&self) {
        if let Ok(mut c) = self.shared.config.lock() {
            c.visible = self.visible;
            c.manual_route_id = self.manual.map(|i| self.atlas.routes[i].id.clone());
            c.preferred_route_id = Some(self.atlas.routes[self.selected].id.clone());
        }
        self.shared.republish.store(true, Ordering::Relaxed);
        if let Some(t) = self.shared.thread.get() {
            t.unpark();
        }
    }
    fn pin(&self) -> Option<usize> {
        self.manual.or_else(|| {
            self.event
                .pinned_route_id
                .as_deref()
                .and_then(|id| self.atlas.index(id))
        })
    }
    fn frame(&mut self, e: AutoVisionEvent) {
        if !self.visible {
            return;
        }
        if e.window.found
            && (!self.event.window.found
                || (e.window.can_track() && !self.event.window.can_track()))
        {
            self.health.raise = true;
        }
        if self.event.window.found != e.window.found {
            self.open = !e.window.found;
        }
        self.event = e;
        self.health.observe(&self.event);
        let choice = self.pin().or_else(|| {
            self.event
                .world_map
                .as_ref()
                .and_then(|m| self.atlas.index(&m.route_id))
        });
        if let Some(i) = choice.filter(|&i| i != self.selected) {
            self.selected = i;
            self.config();
        }
    }
    fn draw(&mut self) -> io::Result<()> {
        let e = &self.event;
        let win = &e.window;
        let pin = self.pin();
        let selected = if win.found {
            self.selected
        } else {
            self.preview_route
        };
        let standalone = !win.found;
        if let Err(err) = self.panel.set_host(self.desktop.hwnd, standalone) {
            // Keep the tray and event loop alive for a retry.
            self.health.fault = Some(err.to_string());
            return Ok(());
        }
        let scene = Scene::from_event(
            &self.atlas,
            e,
            selected,
            pin,
            &self.opts,
            self.open,
            self.visible,
        );
        let expected = scene.is_some();
        self.health.raise |= expected && !self.health.map_expected;
        self.health.map_expected = expected;
        if self.health.fault.is_none() || !expected {
            if let Err(err) = self.renderer.update(self.layer, &self.atlas, scene) {
                unsafe {
                    ShowWindow(self.layer, SW_HIDE);
                }
                self.renderer = Renderer::default();
                self.health.fault = Some(err.to_string());
            }
        }
        let status = if self.health.fault.is_some() {
            "표시 오류 · 트레이에서 오버레이 복구"
        } else if let Some(warning) = self.health.key_warning() {
            warning
        } else if self.open && self.opts.compatibility != compatibility::manual() {
            "호환성 설정 변경 · 프로그램을 종료한 뒤 다시 실행하세요"
        } else if self.open
            && !standalone
            && (overlay::include_in_capture() || overlay::capture_warning() || !compatibility::use_exclusion())
        {
            "캡처 제외 꺼짐 · 화면 녹화에 표시될 수 있음"
        } else if standalone {
            "지도 미리보기"
        } else if e.world_map.is_some() && pin.is_none() && win.found {
            "현재 위치의 순환로 확인 중"
        } else {
            &e.status
        };
        let mut text = pin
            .filter(|_| !standalone)
            .map(|i| format!("{}  ·  ", self.atlas.routes[i].name))
            .unwrap_or_default();
        if self.open && !standalone && win.is_foreground && pin.is_none() {
            text.push_str("게임 연결 · ");
        }
        text.push_str(if self.settings_warning {
            "설정 저장 실패 · 저장 폴더 권한 확인"
        } else {
            status
        });
        let area = if standalone {
            self.desktop.area()
        } else {
            Bounds {
                x: win.x,
                y: win.y,
                w: win.width,
                h: win.height,
            }
        };
        let choice = if win.found {
            self.manual.map(|i| i + 1).unwrap_or(0)
        } else {
            self.preview_route + 1
        };
        self.panel.update(
            area,
            self.visible && (standalone || self.open || win.can_track()),
            self.open,
            true,
            &text,
            choice,
            &self.opts,
        );
        if !standalone && self.visible && (self.open || win.can_track()) && self.health.raise {
            unsafe {
                if expected {
                    raise(self.layer);
                }
                raise(self.panel.hwnd);
            }
            self.health.raise = false;
        }
        self.desktop.update(
            standalone && self.visible,
            selected,
            self.opts.sanctuary,
            !self.opts.hide_extra,
            self.panel.height(),
        );
        Ok(())
    }
    fn toggle_panel(&mut self) -> io::Result<()> {
        let shown = self.visible && self.open && unsafe { IsWindowVisible(self.panel.hwnd) != 0 };
        self.set_panel_open(!shown)
    }

    fn repair(&mut self) {
        self.health.last_repair = Some(std::time::Instant::now());
        self.health.repairs += 1;
        self.health.raise = true;
        self.panel.invalidate();
        self.health.map_expected = false;
        self.renderer = Renderer::default();
        match create_layer(MAP_TITLE) {
            Ok(layer) => {
                let old = mem::replace(&mut self.layer, layer);
                unsafe {
                    DestroyWindow(old);
                }
                self.health.fault = if self.event.window.found {
                    overlay::apply_overlay_flags(self.panel.hwnd as isize, !self.open, true).err()
                } else {
                    None
                };
            }
            Err(err) => self.health.fault = Some(err.to_string()),
        }
    }

    fn check_windows(&mut self) -> io::Result<()> {
        let hwnd = self.panel.hwnd;
        let before = self.health.keys;
        for (i, key) in self.opts.hotkeys.into_iter().enumerate() {
            if !self.health.keys[i] {
                self.health.keys[i] =
                    hotkeys::register(hwnd,key);
            }
        }
        let w = &self.event.window;
        let active = w.found && self.visible && (w.can_track() || self.open);
        let lost = |window| unsafe {
            IsWindowVisible(window) == 0
                || GetWindowLongPtrW(window, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST == 0
        };
        let broken = active && (lost(hwnd) || (self.health.map_expected && lost(self.layer)));
        // A fullscreen game can raise itself after our first frame without
        // removing WS_EX_TOPMOST. Check stacking only during the slow timer.
        if active && !broken && w.is_foreground {
            unsafe {
                let fg = GetForegroundWindow();
                if !fg.is_null()
                    && fg != hwnd
                    && GetWindowLongPtrW(fg, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0
                {
                    let mut above = if self.health.map_expected {
                        self.layer
                    } else {
                        hwnd
                    };
                    for _ in 0..64 {
                        above = GetWindow(above, GW_HWNDPREV);
                        if above.is_null() {
                            break;
                        }
                        if above == fg {
                            if self.health.map_expected {
                                raise(self.layer);
                            }
                            raise(hwnd);
                            break;
                        }
                    }
                }
            }
        }
        if (broken || self.health.fault.is_some())
            && self
                .health
                .last_repair
                .is_none_or(|t| t.elapsed().as_secs() >= 5)
        {
            self.repair();
            self.draw()?;
        } else if before != self.health.keys {
            self.draw()?;
        }
        Ok(())
    }

    fn toggle_visible(&mut self) -> io::Result<()> {
        self.visible = !self.visible;
        self.health.raise = self.visible;
        self.event.world_map = None;
        self.event.minimap = None;
        self.config();
        self.draw()
    }
    fn set_panel_open(&mut self, open: bool) -> io::Result<()> {
        if self.event.window.found && self.open && !open {
            // Clear constant-alpha mode before UpdateLayeredWindow resumes.
            // apply_overlay_flags below restores layering and capture exclusion.
            unsafe {
                let style = GetWindowLongPtrW(self.panel.hwnd, GWL_EXSTYLE);
                SetWindowLongPtrW(
                    self.panel.hwnd,
                    GWL_EXSTYLE,
                    style & !(WS_EX_LAYERED as isize),
                );
            }
        }
        if open && !self.visible {
            // Hidden sessions suppress worker publications. Reattach before opening
            // so the first F9 after launching the game goes to the correct host.
            self.event.window = overlay::find_diablo_window(Some(self.panel.hwnd as isize));
            self.event.world_map = None;
            self.event.minimap = None;
            if let Err(e) = self
                .panel
                .set_host(self.desktop.hwnd, !self.event.window.found)
            {
                self.health.fault = Some(e.to_string());
                self.visible = true;
                self.open = true;
                self.config();
                return Ok(());
            }
        }
        if open && !self.event.window.found {
            unsafe {
                if IsIconic(self.desktop.hwnd) != 0 {
                    ShowWindow(self.desktop.hwnd, SW_RESTORE);
                }
            }
        }
        self.open = open;
        self.health.raise |= open;
        if self.open && !self.visible {
            self.visible = true;
            self.config();
        }
        if self.event.window.found {
            if let Err(e) = overlay::apply_overlay_flags(self.panel.hwnd as isize, !self.open, true)
            {
                unsafe {
                    ShowWindow(self.panel.hwnd, SW_HIDE);
                }
                self.health.fault = Some(e);
                return Ok(());
            }
        }
        self.draw()?;
        if self.open && !cfg!(test) {
            unsafe {
                SetForegroundWindow(GetAncestor(self.panel.hwnd, GA_ROOT));
                self.panel.focus();
            }
        }
        Ok(())
    }
    fn refresh_capture(&mut self) {
        for (window, passthrough) in [(self.layer,true), (self.panel.hwnd,!self.open)] {
            if window == self.panel.hwnd && !self.event.window.found { continue; }
            if let Err(error) = overlay::apply_overlay_flags(window as isize, passthrough, true) {
                self.health.fault = Some(error);
            }
        }
    }

    fn action(&mut self, id: u16, value: isize) -> io::Result<bool> {
        let id = if id == panel::TRAY_MENU {
            unsafe { tray::context_menu(self.panel.hwnd, value, self.visible,self.opts.hotkeys) }
        } else {
            id
        };
        match id {
            panel::CAPTURE if compatibility::use_exclusion() => {
                overlay::set_include_in_capture(!overlay::include_in_capture());
                self.refresh_capture();
                self.draw()?;
            }
            panel::DIAG => {
                let copied = diagnostics::copy(self.panel.hwnd, &self.diagnostics());
                let message = if copied {
                    "진단 정보를 복사했습니다. 이메일에 붙여넣어 주세요."
                } else {
                    "클립보드를 열 수 없습니다. 잠시 후 다시 시도해 주세요."
                };
                unsafe {
                    MessageBoxW(
                        null_mut(),
                        wide(message).as_ptr(),
                        wide("지옥벌레 경로").as_ptr(),
                        MB_OK | MB_TOPMOST,
                    );
                }
            }
            panel::RESTORE => {
                self.repair();
                self.panel.use_builtin();
                self.shared.route_changed.store(true, Ordering::Relaxed);
                self.config();
                self.set_panel_open(true)?;
            }
            panel::READY => {
                self.panel.ready();
                self.draw()?;
            }
            panel::KEYS if self.open && self.visible && (0..=2).contains(&value) => {
                self.edit_keys(value as usize);
                self.draw()?;
            }
            panel::OPEN => self.set_panel_open(true)?,
            panel::CLOSE if self.open => self.set_panel_open(false)?,
            panel::HIDE => self.toggle_visible()?,
            panel::ASK_EXIT => {
                self.set_panel_open(true)?;
                self.panel.ask_exit();
                self.draw()?;
            }
            panel::EXIT if self.open && self.visible => return Ok(false),
            panel::ROUTE
                if self.open
                    && self.visible
                    && (0..=self.atlas.routes.len() as isize).contains(&value) =>
            {
                let choice = (value as usize).checked_sub(1);
                if self.event.window.found {
                    self.manual = choice;
                    if let Some(i) = choice {
                        self.selected = i;
                    }
                    self.event.minimap = None;
                    self.event.pinned_route_id = None;
                    self.config();
                } else {
                    self.preview_route = choice.unwrap_or(0);
                }
                if choice.is_some() && self.opts.sanctuary {
                    self.opts.sanctuary = false;
                    self.settings_warning = self.opts.save().is_err();
                }
                self.draw()?;
            }
            panel::COMPAT if self.open && self.visible && (0..=1).contains(&value) => {
                let old = self.opts.compatibility;
                self.opts.compatibility = value == 1;
                self.settings_warning = self.opts.save().is_err();
                if self.settings_warning {
                    self.opts.compatibility = old;
                }
                self.draw()?;
            }
            panel::BOSS if self.open && self.visible && (0..=1).contains(&value) => {
                self.opts.hide_boss = value == 0;
                self.settings_warning = self.opts.save().is_err();
                self.draw()?;
            }
            panel::EXTRA if self.open && self.visible && (0..=1).contains(&value) => {
                self.opts.hide_extra = value == 0;
                self.settings_warning = self.opts.save().is_err();
                self.draw()?;
            }
            panel::MODE if self.open && self.visible && (0..=1).contains(&value) => {
                self.opts.sanctuary = value == 1;
                self.settings_warning = self.opts.save().is_err();
                self.draw()?;
            }
            _ => {}
        }
        Ok(true)
    }
}

pub fn run(check_only: bool) -> io::Result<()> {
    let result = run_app(check_only);
    if let Err(e) = &result {
        startup::record(&format!("failed {e}"));
    }
    result
}

fn run_app(check_only: bool) -> io::Result<()> {
    let _instance = if check_only {
        None
    } else {
        let Some(guard) = instance::acquire().inspect_err(|_| startup::begin(false))? else {
            return Ok(());
        };
        Some(guard)
    };
    startup::begin(check_only);
    startup::record("settings");
    let opts = Options::load();
    compatibility::initialize(opts.compatibility);
    startup::probe();
    startup::record("GDI+");
    let _graphics = DrawingSystem::start()?;
    startup::record("atlas");
    let atlas = std::rc::Rc::new(Atlas::load()?);
    unsafe {
        startup::record("windows");
        register(MAP_CLASS, Some(DefWindowProcW), null_mut())?;
        register("Dia4NativePanel", Some(panel::proc), null_mut())?;
        let layer = create_layer(MAP_TITLE)?;
        startup::record("panel");
        let panel = Panel::new(&atlas)?;
        let hwnd = panel.hwnd;
        let desktop = desktop::Desktop::new(hwnd, atlas.clone())?;
        if check_only {
            overlay::apply_overlay_flags(hwnd as isize, true, true).map_err(io::Error::other)?;
            startup::record(&format!(
                "dpi={} exclusion_warning={}",
                dpi::window(hwnd),
                overlay::capture_warning()
            ));
            DestroyWindow(layer);
            if startup::capture_status() != "성공" {
                return Err(io::Error::other("GDI capture"));
            }
            startup::record("check complete");
            return Ok(());
        }
        let [f8,f9] = opts.hotkeys.map(|key|hotkeys::register(hwnd,key));
        overlay::apply_overlay_flags(hwnd as isize, f9, true).map_err(io::Error::other)?;
        startup::record(&format!(
            "{}={f8} {}={f9} exclusion_warning={}",hotkeys::label(opts.hotkeys[0]),hotkeys::label(opts.hotkeys[1]),
            overlay::capture_warning()
        ));
        let shared = Arc::new(WorkerShared::default());
        shared.overlay_hwnd.store(hwnd as isize, Ordering::Relaxed);
        let event = AutoVisionEvent {
            pinned_route_id: None,
            window: overlay::find_diablo_window(Some(hwnd as isize)),
            screen_state: "other".into(),
            world_map: None,
            minimap: None,
            best_world_score: 0.,
            best_minimap_score: 0.,
            ocr_text: None,
            ocr_route_hint: None,
            searching: false,
            status: "Diablo IV 창을 찾는 중".into(),
        };
        let mut ui = Interface {
            atlas,
            opts,
            renderer: Renderer::default(),
            layer,
            panel,
            desktop,
            shared: shared.clone(),
            open: !event.window.found || !f9,
            event,
            selected: 0,
            manual: None,
            preview_route: 0,
            visible: true,
            settings_warning: false,
            health: diagnostics::Health::new(f8, f9),
        };
        let mut boss = boss::Notice::default();
        SetTimer(hwnd, boss::TIMER, 1000, None);
        SetTimer(hwnd, panel::HEALTH_TIMER, 2000, None);
        ui.config();
        startup::record("first draw");
        ui.draw()?;
        startup::record("vision worker");
        // Keep one pending snapshot. A modal dialog or a busy frame must not
        // build a queue of obsolete positions for the minimap.
        let latest = Arc::new(Mutex::new(None));
        let out = latest.clone();
        let target = hwnd as isize;
        let cache = dia4_overlay_lib::data_dir().map(|p| p.join("minimap-landmarks-v3-a86e6a6250"));
        let thread = worker::spawn(shared.clone(), cache, move |event| {
            if let Ok(mut slot) = out.lock() {
                let notify = slot.is_none();
                *slot = Some(event);
                if notify {
                    PostMessageW(target as HWND, EVENT_FRAME, 0, 0);
                }
            }
        })?;
        startup::record("ready");
        let result = (|| -> io::Result<()> {
            let mut msg: MSG = mem::zeroed();
            loop {
                // A native combo or confirmation dialog can consume our wake
                // message in its own modal loop. Always drain before waiting.
                let pending = latest.lock().unwrap().take();
                if let Some(e) = pending {
                    ui.frame(e);
                    ui.draw()?;
                }
                if ui.opts.hide_boss || !ui.visible || !ui.event.window.can_track() {
                    boss.hide();
                }
                match panel::next_message(&mut msg) {
                    0 => break,
                    -1 => return Err(io::Error::last_os_error()),
                    _ => {}
                }
                match msg.message {
                    WM_TIMER if msg.hwnd == hwnd && msg.wParam == boss::TIMER => {
                        if ui.visible && ui.open {
                            ui.panel.tick_boss();
                        }
                        if ui.visible && !ui.opts.hide_boss {
                            boss.tick(&ui.event.window);
                        }
                    }
                    WM_TIMER if msg.hwnd == hwnd && msg.wParam == panel::HEALTH_TIMER => {
                        ui.check_windows()?;
                    }
                    EVENT_FRAME if msg.hwnd == hwnd => {}
                    EVENT_ACTION if msg.hwnd == hwnd => {
                        let capture = overlay::include_in_capture();
                        if !ui.action(msg.wParam as u16, msg.lParam)? {
                            break;
                        }
                        if capture != overlay::include_in_capture() {
                            boss.refresh_capture();
                        }
                    }
                    EVENT_LAYOUT if msg.hwnd == hwnd => ui.draw()?,
                    WM_HOTKEY if msg.hwnd == hwnd && msg.wParam == ui.opts.hotkeys[1] as usize => {
                        ui.toggle_panel()?;
                    }
                    WM_HOTKEY if msg.hwnd == hwnd && msg.wParam == ui.opts.hotkeys[0] as usize => {
                        ui.toggle_visible()?;
                    }
                    // A queued notification may belong to a key released while a popup was open.
                    WM_HOTKEY if msg.hwnd == hwnd => {}
                    WM_KEYDOWN if !ui.health.keys[1] && hotkeys::local(&msg,ui.opts.hotkeys[1]) => {
                        ui.toggle_panel()?;
                    }
                    WM_KEYDOWN if !ui.health.keys[0] && hotkeys::local(&msg,ui.opts.hotkeys[0]) => {
                        ui.toggle_visible()?;
                    }

                    _ => {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            }
            Ok(())
        })();
        shared.stopping.store(true, Ordering::Relaxed);
        thread.thread().unpark();
        let _ = thread.join();
        KillTimer(hwnd, boss::TIMER);
        KillTimer(hwnd, panel::HEALTH_TIMER);
        if ui.health.keys[0] {
            UnregisterHotKey(hwnd, ui.opts.hotkeys[0].into());
        }
        if ui.health.keys[1] {
            UnregisterHotKey(hwnd, ui.opts.hotkeys[1].into());
        }
        let layer = ui.layer;
        drop(ui);
        DestroyWindow(layer);
        result
    }
}
