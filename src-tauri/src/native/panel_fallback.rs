use super::{panel, wide};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::*,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Settings,
    Routes,
    Modes,
    Confirm,
}

pub struct Menu {
    pub names: Vec<String>,
    pub status: String,
    pub open: bool,
    pub pickers: bool,
    pub choice: usize,
    pub overview: bool,
    pub show_extra: bool,
    pub compatibility: bool,
    pub page: Page,
    pub dpi: u32,
    status_width: i32,
    focus: usize,
    pressed: Option<usize>,
}

const BACK: u16 = 1;
const OPEN_ROUTES: u16 = 2;
const OPEN_MODES: u16 = 3;
const MODES: [&str; 2] = ["현재 순환로", "성역 전체"];
const BG: u32 = 0x020617;
const FIELD: u32 = 0x1e293b;
const TEXT: u32 = 0xf1f5f9;
const MUTED: u32 = 0x94a3b8;
const ACCENT: u32 = 0xfcd34d;
const RED: u32 = 0xfca5a5;

struct Item<'a> {
    rect: RECT,
    label: &'a str,
    id: u16,
    value: usize,
    fill: u32,
    color: u32,
}

fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

impl Menu {
    pub fn new(names: Vec<String>) -> Self {
        Self {
            names,
            status: String::new(),
            open: false,
            pickers: false,
            choice: 0,
            overview: false,
            show_extra: true,
            compatibility: false,
            page: Page::Settings,
            dpi: 96,
            status_width: 0,
            focus: 0,
            pressed: None,
        }
    }
    pub fn size(&self) -> (i32, i32) {
        if !self.open {
            return (self.status_width, 26);
        }
        let h = match self.page {
            Page::Settings => {
                if self.pickers {
                    140
                } else {
                    105
                }
            }
            Page::Routes => 50 + 32 * self.names.len().div_ceil(2) as i32,
            Page::Modes | Page::Confirm => 105,
        };
        (560, h)
    }
    pub fn select_page(&mut self, page: Page) {
        self.page = page;
        self.focus = match page {
            Page::Routes => self.choice,
            Page::Modes => self.overview as usize,
            _ => 0,
        };
        self.pressed = None;
    }
    fn items(&self) -> Vec<Item<'_>> {
        let mut items = Vec::new();
        let mut add = |r, label, id, value, fill, color| {
            items.push(Item {
                rect: r,
                label,
                id,
                value,
                fill,
                color,
            });
        };
        if !self.open {
            return items;
        }
        match self.page {
            Page::Settings => {
                add(
                    rect(440, 5, 108, 28),
                    "설정 닫기 (F9)",
                    panel::CLOSE,
                    0,
                    BG,
                    ACCENT,
                );
                if self.pickers {
                    add(
                        rect(60, 44, 261, 28),
                        &self.names[self.choice],
                        OPEN_ROUTES,
                        0,
                        FIELD,
                        TEXT,
                    );
                    add(
                        rect(376, 44, 172, 28),
                        MODES[self.overview as usize],
                        OPEN_MODES,
                        0,
                        FIELD,
                        TEXT,
                    );
                }
                add(
                    rect(14, self.size().1 - 61, 185, 26),
                    if self.show_extra {
                        "경로 외 지옥벌레 표시  켜짐"
                    } else {
                        "경로 외 지옥벌레 표시  꺼짐"
                    },
                    panel::EXTRA,
                    (!self.show_extra) as _,
                    FIELD,
                    if self.show_extra { ACCENT } else { MUTED },
                );
                add(
                    rect(207, self.size().1 - 61, 225, 26),
                    if self.compatibility {
                        "호환성 모드 켜짐 (재시작 후 적용)"
                    } else {
                        "호환성 모드 꺼짐 (재시작 후 적용)"
                    },
                    panel::COMPAT,
                    (!self.compatibility) as _,
                    FIELD,
                    if self.compatibility { ACCENT } else { MUTED },
                );
                add(
                    rect(440, self.size().1 - 61, 108, 26),
                    "프로그램 종료",
                    panel::ASK_EXIT,
                    0,
                    BG,
                    RED,
                );
            }
            Page::Routes | Page::Modes => {
                let routes = self.page == Page::Routes;
                let count = if routes {
                    self.names.len()
                } else {
                    MODES.len()
                };
                for i in 0..count {
                    let selected = if routes {
                        self.choice
                    } else {
                        self.overview as usize
                    };
                    add(
                        rect(12 + (i % 2) as i32 * 271, 41 + (i / 2) as i32 * 32, 264, 27),
                        if routes { &self.names[i] } else { MODES[i] },
                        if routes { panel::ROUTE } else { panel::MODE },
                        i,
                        FIELD,
                        if i == selected { ACCENT } else { TEXT },
                    );
                }
                add(rect(463, 5, 85, 27), "돌아가기", BACK, 0, BG, MUTED);
            }
            Page::Confirm => {
                add(rect(183, 55, 92, 32), "취소", BACK, 0, FIELD, TEXT);
                add(
                    rect(285, 55, 92, 32),
                    "종료",
                    panel::EXIT,
                    0,
                    0x991b1b,
                    TEXT,
                );
            }
        }
        items
    }
    fn hit(&self, lp: isize) -> Option<usize> {
        let x = (lp as i16 as i32) * 96 / self.dpi as i32;
        let y = ((lp >> 16) as i16 as i32) * 96 / self.dpi as i32;
        self.items().iter().position(|i| {
            x >= i.rect.left && x < i.rect.right && y >= i.rect.top && y < i.rect.bottom
        })
    }
    pub unsafe fn input(&mut self, hwnd: HWND, msg: u32, key: usize, lp: isize) {
        if !self.open {
            return;
        }
        let count = self.items().len();
        let select = match msg {
            WM_LBUTTONDOWN => {
                self.pressed = self.hit(lp);
                if let Some(i) = self.pressed {
                    self.focus = i;
                }
                None
            }
            WM_LBUTTONUP => self.pressed.take().filter(|i| Some(*i) == self.hit(lp)),
            WM_KEYDOWN => match key as u16 {
                VK_TAB | VK_DOWN | VK_RIGHT | VK_UP | VK_LEFT => {
                    let back = key as u16 == VK_UP
                        || key as u16 == VK_LEFT
                        || (key as u16 == VK_TAB && GetKeyState(VK_SHIFT as i32) < 0);
                    self.focus = (self.focus + if back { count - 1 } else { 1 }) % count;
                    None
                }
                VK_HOME => {
                    self.focus = 0;
                    None
                }
                VK_END => {
                    self.focus = count - 1;
                    None
                }
                VK_ESCAPE => {
                    if self.page == Page::Settings {
                        PostMessageW(hwnd, super::EVENT_ACTION, panel::CLOSE as usize, 0);
                    }
                    self.select_page(Page::Settings);
                    None
                }
                VK_RETURN | VK_SPACE if lp & (1 << 30) == 0 => Some(self.focus),
                _ => return,
            },
            _ => return,
        };
        if let Some((id, val)) = select.and_then(|i| self.items().get(i).map(|v| (v.id, v.value))) {
            match id {
                OPEN_ROUTES => self.select_page(Page::Routes),
                OPEN_MODES => self.select_page(Page::Modes),
                BACK => self.select_page(Page::Settings),
                _ => {
                    self.select_page(Page::Settings);
                    PostMessageW(hwnd, super::EVENT_ACTION, id as usize, val as isize);
                }
            }
        }
        PostMessageW(hwnd, super::EVENT_LAYOUT, 0, 0);
        InvalidateRect(hwnd, std::ptr::null(), 0);
    }

    pub fn measure_status(&mut self) {
        unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            if dc.is_null() {
                self.status_width = 320;
                return;
            }
            let font = menu_font(self.dpi);
            let previous = SelectObject(dc, font);
            let mut r = rect(0, 0, 0, 0);
            DrawTextW(
                dc,
                wide(&self.status).as_ptr(),
                -1,
                &mut r,
                DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
            );
            // Two 7px margins, a 10px gap and a small shortcut hint.
            self.status_width =
                ((r.right * 96 + self.dpi as i32 - 1) / self.dpi as i32 + 24 + 22).min(440);
            SelectObject(dc, previous);
            DeleteObject(font);
            DeleteDC(dc);
        }
    }

    pub unsafe fn paint(&self, dc: HDC) {
        let (w, h) = self.size();
        let saved = SaveDC(dc);
        SetMapMode(dc, MM_ANISOTROPIC);
        SetWindowExtEx(dc, 96, 96, std::ptr::null_mut());
        SetViewportExtEx(dc, self.dpi as i32, self.dpi as i32, std::ptr::null_mut());
        let rgb = |c: u32| ((c & 255) << 16) | (c & 0xff00) | ((c >> 16) & 255);
        let fill = |r: RECT, color| {
            SetDCBrushColor(dc, rgb(color));
            FillRect(dc, &r, GetStockObject(DC_BRUSH).cast());
        };
        let label = |mut r: RECT, s: &str, color, align| {
            SetTextColor(dc, rgb(color));
            DrawTextW(
                dc,
                wide(s).as_ptr(),
                -1,
                &mut r,
                DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX | align,
            );
        };
        let font = menu_font(96);
        SelectObject(dc, font);
        SetBkMode(dc, TRANSPARENT as i32);
        fill(rect(0, 0, w, h), BG);
        match self.page {
            Page::Settings => {
                if self.open {
                    label(rect(14, 2, w - 145, 30), &self.status, TEXT, DT_LEFT);
                    fill(rect(12, 37, w - 24, 1), 0x334155);
                    if self.pickers {
                        label(rect(14, 44, 44, 28), "순환로", MUTED, DT_LEFT);
                        label(rect(338, 44, 38, 28), "지도", MUTED, DT_LEFT);
                    }
                    label(
                        rect(0, h - 30, w, 25),
                        "배틀태그 : chl39#3379   ·   문의: sangkyu86@gmail.com",
                        MUTED,
                        DT_CENTER,
                    );
                } else {
                    label(rect(7, 0, w - 46, h), &self.status, TEXT, DT_LEFT);
                    label(rect(w - 29, 0, 22, h), "F9", MUTED, DT_RIGHT);
                }
            }
            Page::Routes | Page::Modes => label(
                rect(14, 4, 330, 29),
                if self.page == Page::Routes {
                    "순환로"
                } else {
                    "지도"
                },
                TEXT,
                DT_LEFT,
            ),
            Page::Confirm => label(
                rect(12, 10, w - 24, 34),
                "오버레이를 종료할까요?",
                TEXT,
                DT_CENTER,
            ),
        }
        for (i, item) in self.items().iter().enumerate() {
            let r = item.rect;
            if self.focus == i {
                fill(r, ACCENT);
                fill(
                    rect(
                        r.left + 1,
                        r.top + 1,
                        r.right - r.left - 2,
                        r.bottom - r.top - 2,
                    ),
                    item.fill,
                );
            } else {
                fill(r, item.fill);
            }
            label(r, item.label, item.color, DT_CENTER);
        }
        RestoreDC(dc, saved);
        DeleteObject(font);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compatibility_control_toggles_without_overlapping_neighbors() {
        let mut menu = Menu::new(vec!["자동".into()]);
        menu.open = true;
        for enabled in [true, false] {
            menu.compatibility = enabled;
            for pickers in [true, false] {
                menu.pickers = pickers;
                let items = menu.items();
                let i = items
                    .iter()
                    .position(|item| item.id == panel::COMPAT)
                    .unwrap();
                let button = &items[i];
                assert_eq!(button.value, usize::from(!enabled));
                assert!(items[i - 1].rect.right <= button.rect.left);
                assert!(button.rect.right <= items[i + 1].rect.left);
                assert_eq!(
                    menu.hit(((button.rect.top + 10) << 16 | 300) as isize),
                    Some(i)
                );
            }
        }
    }
}

unsafe fn menu_font(dpi: u32) -> HFONT {
    CreateFontW(
        -((14 * dpi as i32 + 48) / 96),
        0,
        0,
        0,
        400,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        0,
        0,
        ANTIALIASED_QUALITY as u32,
        0,
        wide("Malgun Gothic").as_ptr(),
    )
}
