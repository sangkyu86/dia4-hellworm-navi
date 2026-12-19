use image::RgbaImage;
use std::{cell::RefCell, ptr::NonNull};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC,
    HGDIOBJ, SRCCOPY,
};

struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    pixels: NonNull<u8>,
    width: usize,
    height: usize,
}

impl Surface {
    fn new(screen: HDC, width: i32, height: i32) -> Result<Self, String> {
        let byte_size = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .filter(|&n| n <= isize::MAX as usize)
            .ok_or("Invalid screen capture size")?;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut bits, None, 0)
                .map_err(|e| format!("CreateDIBSection: {e}"))?;
            let Some(pixels) = NonNull::new(bits.cast::<u8>()) else {
                let _ = DeleteObject(bitmap);
                return Err("CreateDIBSection returned no pixels".into());
            };
            // Initialize the reserved fourth byte and unused row tails, which
            // some drivers leave untouched when blitting a small rectangle.
            pixels.as_ptr().write_bytes(0, byte_size);
            let dc = CreateCompatibleDC(screen);
            if dc.0.is_null() {
                let _ = DeleteObject(bitmap);
                return Err("CreateCompatibleDC failed".into());
            }
            let previous = SelectObject(dc, bitmap);
            if previous.0.is_null() || previous.0 as isize == -1 {
                let _ = DeleteDC(dc);
                let _ = DeleteObject(bitmap);
                return Err("SelectObject failed".into());
            }
            Ok(Self {
                dc,
                bitmap,
                previous,
                pixels,
                width: width as usize,
                height: height as usize,
            })
        }
    }

    fn read(&mut self, screen: HDC, x: i32, y: i32, w: i32, h: i32) -> Result<RgbaImage, String> {
        unsafe {
            BitBlt(self.dc, 0, 0, w, h, screen, x, y, SRCCOPY)
                .map_err(|e| format!("BitBlt: {e}"))?;
            // Synchronize GDI's writes before accessing the DIB on the CPU.
            if !GdiFlush().as_bool() {
                return Err("GdiFlush failed".into());
            }
            let stride = self.width * 4;
            let rows = std::slice::from_raw_parts(self.pixels.as_ptr(), stride * h as usize);
            let mut rgba = Vec::new();
            rgba.try_reserve_exact(w as usize * h as usize).map_err(|_| {
                crate::resources::reduce_load();
                "화면 캡처 메모리 부족".to_string()
            })?;
            for row in rows.chunks_exact(stride) {
                let (pixels, _) = row[..w as usize * 4].as_chunks::<4>();
                rgba.extend(pixels.iter().map(|&[b, g, r, _]| [r, g, b, 255]));
            }
            Ok(
                RgbaImage::from_raw(w as u32, h as u32, rgba.into_flattened())
                    .expect("one RGBA pixel per DIB pixel"),
            )
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            let _ = SelectObject(self.dc, self.previous);
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.bitmap);
        }
    }
}

thread_local! { static SURFACE: RefCell<Option<Surface>> = const { RefCell::new(None) }; }

pub(crate) fn release_capture() {
    SURFACE.with_borrow_mut(|cached| *cached = None);
}

/// A thread owns one reusable top-down DIB. Smaller captures use only its
/// upper-left rectangle, even when switching between the HUD and a full map.
pub fn capture_screen_roi(x: i32, y: i32, width: i32, height: i32) -> Result<RgbaImage, String> {
    let (w, h) = (width.max(1), height.max(1));
    let screen = unsafe { GetDC(None) };
    if screen.0.is_null() {
        return Err("GetDC failed".into());
    }
    let result = SURFACE.with_borrow_mut(|cached| {
        if cached
            .as_ref()
            .is_none_or(|s| s.width < w as usize || s.height < h as usize)
        {
            *cached = None;
            *cached = Some(Surface::new(screen, w, h)?);
        }
        let result = cached.as_mut().unwrap().read(screen, x, y, w, h);
        // A display driver or desktop change may invalidate the memory DC.
        // Rebuild against the current desktop on the next capture.
        if result.is_err() {
            *cached = None;
        }
        result
    });
    unsafe {
        let _ = ReleaseDC(None, screen);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_roi_keeps_rgb_and_top_down_rows_on_a_larger_surface() {
        let screen = unsafe { GetDC(None) };
        assert!(!screen.0.is_null());
        let source = Surface::new(screen, 13, 9).unwrap();
        let mut target = Surface::new(screen, 17, 12).unwrap();
        unsafe {
            let _ = ReleaseDC(None, screen);
        }
        for y in 0..source.height {
            for x in 0..source.width {
                let bgra = [x as u8, (x + y) as u8, y as u8, 0];
                unsafe {
                    source
                        .pixels
                        .as_ptr()
                        .add(4 * (y * source.width + x))
                        .copy_from_nonoverlapping(bgra.as_ptr(), 4);
                }
            }
        }
        for (x, y, w, h) in [(0, 0, 13, 9), (3, 2, 7, 4), (12, 8, 1, 1)] {
            let capture = target.read(source.dc, x, y, w, h).unwrap();
            assert_eq!(capture.dimensions(), (w as u32, h as u32));
            for (u, v, pixel) in capture.enumerate_pixels() {
                let (i, j) = (x as u8 + u as u8, y as u8 + v as u8);
                assert_eq!(pixel.0, [j, i + j, i, 255]);
            }
        }
    }
}
