use super::{panel, APP_ICON_ID};
use std::{
    mem,
    ptr::{null, null_mut},
    sync::OnceLock,
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT},
        UI::{
            Controls::{LoadIconMetric, LIM_SMALL},
            Shell::*,
            WindowsAndMessaging::*,
        },
    },
};

pub(super) const CALLBACK: u32 = WM_APP + 4;
pub(super) const RETRY_TIMER: usize = 1;
const ICON_ID: u32 = 1;
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;

pub(super) fn taskbar_created() -> u32 {
    static MESSAGE: OnceLock<u32> = OnceLock::new();
    *MESSAGE.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
}

fn identity(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut data: NOTIFYICONDATAW = unsafe { mem::zeroed() };
    data.cbSize = mem::size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = hwnd;
    data.uID = ICON_ID;
    data
}

pub(super) unsafe fn add(hwnd: HWND) {
    let mut data = identity(hwnd);
    data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
    let module = GetWindowLongPtrW(hwnd, GWLP_HINSTANCE) as _;
    let mut small_icon = null_mut();
    data.hIcon = if LoadIconMetric(module, APP_ICON_ID as _, LIM_SMALL, &mut small_icon) >= 0 {
        small_icon
    } else {
        GetClassLongPtrW(hwnd, GCLP_HICON) as HICON
    };
    data.uCallbackMessage = CALLBACK;
    for (dest, src) in data
        .szTip
        .iter_mut()
        .zip("디아블로 IV 지옥벌레 오버레이".encode_utf16())
    {
        *dest = src;
    }
    // Explorer also broadcasts TaskbarCreated on DPI changes, when the icon may still exist.
    data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
    let registered =
        Shell_NotifyIconW(NIM_ADD, &data) != 0 || Shell_NotifyIconW(NIM_MODIFY, &data) != 0;
    if registered && Shell_NotifyIconW(NIM_SETVERSION, &data) != 0 {
        KillTimer(hwnd, RETRY_TIMER);
    } else {
        SetTimer(hwnd, RETRY_TIMER, 5000, None);
    }
    if !small_icon.is_null() {
        DestroyIcon(small_icon);
    }
}

pub(super) fn action(event: LPARAM) -> Option<u16> {
    let event = event as u32;
    if event >> 16 != ICON_ID {
        return None;
    }
    match event & 0xffff {
        NIN_SELECT | NIN_KEYSELECT => Some(panel::OPEN),
        WM_CONTEXTMENU => Some(panel::TRAY_MENU),
        _ => None,
    }
}

unsafe fn menu_anchor(hwnd: HWND, packed: LPARAM) -> POINT {
    let mut point = POINT {
        x: packed as i16 as i32,
        y: (packed >> 16) as i16 as i32,
    };
    if point.x == -1 && point.y == -1 {
        // Keyboard invocation may omit the pointer position.
        let mut icon: NOTIFYICONIDENTIFIER = mem::zeroed();
        icon.cbSize = mem::size_of_val(&icon) as u32;
        icon.hWnd = hwnd;
        icon.uID = ICON_ID;
        let mut bounds: RECT = mem::zeroed();
        if Shell_NotifyIconGetRect(&icon, &mut bounds) >= 0 {
            point.x = (bounds.left + bounds.right) / 2;
            point.y = (bounds.top + bounds.bottom) / 2;
        } else {
            GetCursorPos(&mut point);
        }
    }
    point
}

pub(super) unsafe fn context_menu(hwnd: HWND, anchor: LPARAM, visible: bool, keys: [u8; 2]) -> u16 {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return 0;
    }
    let visibility = super::wide(&format!(
        "오버레이 {}\t{}",
        if visible { "숨기기" } else { "표시" },
        super::hotkeys::label(keys[0])
    ));
    let settings = super::wide(&format!("설정\t{}", super::hotkeys::label(keys[1])));
    let items = [
        (panel::HIDE, visibility.as_ptr()),
        (panel::OPEN, settings.as_ptr()),
        (
            panel::CAPTURE,
            w!("스크린샷·녹화에 오버레이 포함 (이번 실행)"),
        ),
        (panel::RESTORE, w!("오버레이 복구")),
        (panel::DIAG, w!("진단 정보 복사")),
        (panel::ASK_EXIT, w!("프로그램 종료")),
    ];
    let mut command = 0;
    if items
        .into_iter()
        .all(|(id, label)| AppendMenuW(menu, MF_STRING, id as usize, label) != 0)
    {
        let supported = dia4_overlay_lib::compatibility::use_exclusion();
        if super::overlay::include_in_capture() || !supported {
            CheckMenuItem(menu, panel::CAPTURE as u32, MF_BYCOMMAND | MF_CHECKED);
        }
        if !supported {
            EnableMenuItem(menu, panel::CAPTURE as u32, MF_BYCOMMAND | MF_GRAYED);
        }
        let pos = menu_anchor(hwnd, anchor);
        SetForegroundWindow(GetAncestor(hwnd, GA_ROOT));
        command = TrackPopupMenuEx(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_WORKAREA,
            pos.x,
            pos.y,
            hwnd,
            null(),
        ) as u16;
        // End shell menu tracking before the next activation of the icon.
        PostMessageW(hwnd, WM_NULL, 0, 0);
        if command == 0 {
            Shell_NotifyIconW(NIM_SETFOCUS, &identity(hwnd));
        }
    }
    DestroyMenu(menu);
    command
}

pub(super) unsafe fn remove(hwnd: HWND) {
    KillTimer(hwnd, RETRY_TIMER);
    Shell_NotifyIconW(NIM_DELETE, &identity(hwnd));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primary_activation_opens_settings_and_context_activation_opens_the_menu() {
        let event = |id: u32, message: u32| ((id << 16) | message) as LPARAM;
        for message in [NIN_SELECT, NIN_KEYSELECT] {
            assert_eq!(action(event(ICON_ID, message)), Some(panel::OPEN));
        }
        assert_eq!(
            action(event(ICON_ID, WM_CONTEXTMENU)),
            Some(panel::TRAY_MENU)
        );
        assert_eq!(action(event(ICON_ID + 1, WM_CONTEXTMENU)), None);
        assert_eq!(action(event(ICON_ID + 1, NIN_SELECT)), None);
        assert_eq!(action(event(ICON_ID, NIN_POPUPOPEN)), None);
        assert_eq!(action(event(ICON_ID, WM_MOUSEMOVE)), None);
    }
}
