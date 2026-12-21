//! Resolve per-monitor helpers lazily so the loader can start on early Windows 10.
use super::*;
use std::sync::OnceLock;
use windows_sys::Win32::System::LibraryLoader::GetProcAddress;

type Dpi = unsafe extern "system" fn(HWND) -> u32;
type Adjust = unsafe extern "system" fn(*mut RECT, u32, i32, u32, u32) -> i32;
static DPI: OnceLock<Option<Dpi>> = OnceLock::new();
static ADJUST: OnceLock<Option<Adjust>> = OnceLock::new();

pub unsafe fn window(hwnd: HWND) -> u32 {
    let api = DPI.get_or_init(|| {
        let module = GetModuleHandleW(wide("user32.dll").as_ptr());
        // USER32 is a static dependency and stays loaded for the whole process.
        mem::transmute::<windows_sys::Win32::Foundation::FARPROC, Option<Dpi>>(GetProcAddress(
            module,
            c"GetDpiForWindow".as_ptr().cast(),
        ))
    });
    if let Some(f) = api {
        return f(hwnd).max(96);
    }
    let dc = GetDC(hwnd);
    if dc.is_null() {
        return 96;
    }
    let value = GetDeviceCaps(dc, LOGPIXELSX as i32);
    ReleaseDC(hwnd, dc);
    value.max(96) as u32
}

pub unsafe fn adjust(rect: &mut RECT, style: u32, ex: u32, dpi: u32) {
    let api = ADJUST.get_or_init(|| {
        let module = GetModuleHandleW(wide("user32.dll").as_ptr());
        mem::transmute::<windows_sys::Win32::Foundation::FARPROC, Option<Adjust>>(GetProcAddress(
            module,
            c"AdjustWindowRectExForDpi".as_ptr().cast(),
        ))
    });
    let mut trial = *rect;
    if api.is_some_and(|f| f(&mut trial, style, 0, ex, dpi) != 0) {
        *rect = trial;
    } else {
        AdjustWindowRectEx(rect, style, 0, ex);
    }
}
