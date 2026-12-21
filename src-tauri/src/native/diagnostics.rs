use super::*;
use std::time::Instant;
use windows_sys::Wdk::System::SystemServices::RtlGetVersion;
use windows_sys::Win32::{
    System::{DataExchange::*, Memory::*, SystemInformation::*},
    UI::HiDpi::GetDpiForWindow,
};

pub(super) struct Health {
    pub keys: [bool; 2],
    pub repairs: u32,
    pub last_repair: Option<Instant>,
    pub fault: Option<String>,
    pub raise: bool,
    pub map_expected: bool,
    active: String,
    last_tab: String,
    tab_peak: f32,
    hud_peak: f32,
    was_tab: bool,
    tab_time: Option<Instant>,
}

fn yes(value: bool) -> &'static str {
    if value {
        "예"
    } else {
        "아니요"
    }
}

impl Health {
    pub fn new(f8: bool, f9: bool) -> Self {
        Self {
            keys: [f8, f9],
            repairs: 0,
            last_repair: None,
            fault: None,
            raise: true,
            map_expected: false,
            active: "아직 없음".into(),
            last_tab: "감지 이력 없음".into(),
            tab_peak: 0.,
            hud_peak: 0.,
            was_tab: false,
            tab_time: None,
        }
    }

    pub fn observe(&mut self, event: &AutoVisionEvent) {
        if event.window.found && event.window.is_foreground {
            // Never include screenshots, window titles, OCR content or file paths.
            use std::fmt::Write;
            let tab = event.screen_state == "world_map";
            if tab {
                if !self.was_tab {
                    self.tab_peak = 0.;
                }
                self.tab_peak = self.tab_peak.max(event.best_world_score);
                self.tab_time = Some(Instant::now());
                self.last_tab.clear();
                let _ = write!(
                    self.last_tab,
                    "{}x{} / {} / 최고 {:.2} / 플레이어 {}",
                    event.window.width,
                    event.window.height,
                    event.status,
                    self.tab_peak,
                    yes(event
                        .world_map
                        .as_ref()
                        .is_some_and(|m| m.player_on_map.is_some()))
                );
            }
            self.was_tab = tab;
            self.hud_peak = self.hud_peak.max(event.best_minimap_score);
            self.active.clear();
            let _ = write!(
                self.active,
                "{} / {} / Tab {} ({:.2}) / 미니맵 {} ({:.2})",
                event.screen_state,
                event.status,
                yes(event.world_map.is_some()),
                event.best_world_score,
                yes(event.minimap.is_some()),
                event.best_minimap_score
            );
        }
    }

    pub fn key_warning(&self) -> Option<&'static str> {
        match self.keys {
            [true, true] => None,
            [true, false] => Some("F9 등록 실패 · 트레이 설정 사용"),
            [false, true] => Some("F8 등록 실패 · 트레이 사용"),
            _ => Some("F8/F9 등록 실패 · 트레이 사용"),
        }
    }
}

impl Interface {
    pub(super) fn diagnostics(&self) -> String {
        let w = &self.event.window;
        let h = &self.health;
        unsafe {
            let mut os: OSVERSIONINFOW = mem::zeroed();
            os.dwOSVersionInfoSize = mem::size_of_val(&os) as u32;
            let version = if RtlGetVersion(&mut os) == 0 {
                format!(
                    "{}.{}.{} x64",
                    os.dwMajorVersion, os.dwMinorVersion, os.dwBuildNumber
                )
            } else {
                "확인 실패".into()
            };
            let mut m: MEMORYSTATUSEX = mem::zeroed();
            m.dwLength = mem::size_of_val(&m) as u32;
            let ram = if GlobalMemoryStatusEx(&mut m) != 0 {
                format!("{} / {} MiB", m.ullAvailPhys >> 20, m.ullTotalPhys >> 20)
            } else {
                "확인 실패".into()
            };
            let hwnd = self.panel.hwnd;
            let capture = match self.shared.capture_status.load(Ordering::Relaxed) {
                1 => "성공",
                2 => "실패",
                3 => "검은 화면 반복",
                _ => "대기",
            };
            format!(concat!(
                "Dia4 Hellworm Overlay v{}\r\nWindows {} · RAM 가용/전체 {} · 경량 {}\r\n",
                "주 화면 {}x{} · 모니터 {}개 · 설정 창 DPI {}\r\n",
                "게임 감지 {} · 게임/설정 활성 {} · 영역 {}x{} @ {},{}\r\n",
                "표시 설정 {} · 설정 열림 {} · 패널 표시 {} · 경로 창 표시 {}\r\n",
                "단축키 등록 F8 {} / F9 {} · 캡처 제외 실패 {}\r\n",
                "최근 캡처 {} · 현재 상태 {} · 수동 경로 {}\r\n최근 활성 화면 {}\r\n최근 Tab {} {} · 미니맵 최고 {:.2}\r\n복구 {}회 · 표시 오류 {}"),
                env!("CARGO_PKG_VERSION"),version,ram,yes(dia4_overlay_lib::resources::light()),
                GetSystemMetrics(SM_CXSCREEN),GetSystemMetrics(SM_CYSCREEN),GetSystemMetrics(SM_CMONITORS),GetDpiForWindow(hwnd),
                yes(w.found),yes(w.is_foreground && w.found),w.width,w.height,w.x,w.y,
                yes(self.visible),yes(self.open),yes(IsWindowVisible(hwnd)!=0),yes(IsWindowVisible(self.layer)!=0),
                yes(h.keys[0]),yes(h.keys[1]),yes(overlay::capture_warning()),capture,self.event.status,
                self.manual.map(|i|self.atlas.routes[i].name.as_str()).unwrap_or("자동"),
                h.active,h.last_tab,h.tab_time.map(|t|format!("({}초 전)",t.elapsed().as_secs())).unwrap_or_default(),h.hud_peak,h.repairs,h.fault.as_deref().unwrap_or("없음"))
        }
    }
}

// Ownership of a movable block transfers to Windows only on success.
pub(super) fn copy(hwnd: HWND, text: &str) -> bool {
    let data = wide(text);
    unsafe {
        let block = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2);
        if block.is_null() {
            return false;
        }
        let dst = GlobalLock(block);
        if !dst.is_null() {
            std::ptr::copy_nonoverlapping(data.as_ptr(), dst.cast::<u16>(), data.len());
            GlobalUnlock(block);
            if OpenClipboard(hwnd) != 0 {
                const UNICODE_TEXT: u32 = 13;
                let ok = EmptyClipboard() != 0 && !SetClipboardData(UNICODE_TEXT, block).is_null();
                CloseClipboard();
                if ok {
                    return true;
                }
            }
        }
        GlobalFree(block);
        false
    }
}
