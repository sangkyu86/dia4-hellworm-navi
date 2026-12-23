use std::{io, mem, ptr::null_mut};
const PIXEL_FORMAT_32BPP_PARGB: i32 = 0x000e200b;
use windows_sys::Win32::{
    Foundation::{HWND, POINT, SIZE},
    Graphics::{Gdi::*, GdiPlus as gp},
    UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA},
};

fn check(status: gp::Status) -> io::Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::other(format!("GDI+ ({status})")))
    }
}

pub struct DrawingSystem(usize);
impl DrawingSystem {
    pub fn start() -> io::Result<Self> {
        let mut token = 0;
        let input = gp::GdiplusStartupInput {
            GdiplusVersion: 1,
            DebugEventCallback: 0,
            SuppressBackgroundThread: 0,
            SuppressExternalCodecs: 1,
        };
        unsafe {
            check(gp::GdiplusStartup(&mut token, &input, null_mut()))?;
        }
        Ok(Self(token))
    }
}
impl Drop for DrawingSystem {
    fn drop(&mut self) {
        unsafe { gp::GdiplusShutdown(self.0) }
    }
}

pub struct Preview {
    image: *mut gp::GpBitmap,
    _pixels: Vec<u8>,
}
impl Preview {
    pub fn load(bytes: &'static [u8]) -> io::Result<Self> {
        let rgba = image::load_from_memory_with_format(bytes, image::ImageFormat::WebP)
            .map_err(io::Error::other)?
            .into_rgba8();
        let (w, h) = rgba.dimensions();
        let mut pixels = rgba.into_raw();
        // The embedded previews are opaque RGB; GDI+ consumes BGRA.
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2);
            debug_assert_eq!(pixel[3], 255);
        }
        let mut image = null_mut();
        unsafe {
            check(gp::GdipCreateBitmapFromScan0(
                w as i32,
                h as i32,
                4 * w as i32,
                PIXEL_FORMAT_32BPP_PARGB,
                pixels.as_ptr(),
                &mut image,
            ))?;
        }
        Ok(Self {
            image,
            _pixels: pixels,
        })
    }
}
impl Drop for Preview {
    fn drop(&mut self) {
        unsafe {
            gp::GdipDisposeImage(self.image.cast());
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

// Windows and GDI+ share the same premultiplied pixels. Reuse the DIB and
// drawing objects while the map size stays constant (especially on the HUD).
pub struct Canvas {
    pub w: i32,
    pub h: i32,
    dc: HDC,
    dib: HBITMAP,
    old: HGDIOBJ,
    bitmap: *mut gp::GpBitmap,
    g: *mut gp::GpGraphics,
    pen: *mut gp::GpPen,
    brush: *mut gp::GpSolidFill,
}
impl Canvas {
    #[cfg(test)]
    pub fn pixels(&self) -> &[u32] {
        unsafe {
            check(gp::GdipFlush(self.g, gp::FlushIntentionSync)).unwrap();
            let mut section: DIBSECTION = mem::zeroed();
            assert_ne!(
                GetObjectW(
                    self.dib,
                    mem::size_of::<DIBSECTION>() as i32,
                    (&mut section as *mut DIBSECTION).cast()
                ),
                0
            );
            std::slice::from_raw_parts(
                section.dsBm.bmBits.cast(),
                self.w as usize * self.h as usize,
            )
        }
    }
    pub fn new(w: i32, h: i32) -> io::Result<Self> {
        if w <= 0 || h <= 0 {
            return Err(io::Error::other("empty canvas"));
        }
        unsafe {
            let mut c = Self {
                w,
                h,
                dc: CreateCompatibleDC(null_mut()),
                dib: null_mut(),
                old: null_mut(),
                bitmap: null_mut(),
                g: null_mut(),
                pen: null_mut(),
                brush: null_mut(),
            };
            if c.dc.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut info: BITMAPINFO = mem::zeroed();
            info.bmiHeader.biSize = mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = w;
            info.bmiHeader.biHeight = -h;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            let mut bits = null_mut();
            c.dib = CreateDIBSection(c.dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if c.dib.is_null() || bits.is_null() {
                return Err(io::Error::last_os_error());
            }
            c.old = SelectObject(c.dc, c.dib);
            if c.old.is_null() || c.old as isize == -1 {
                c.old = null_mut();
                return Err(io::Error::last_os_error());
            }
            check(gp::GdipCreateBitmapFromScan0(
                w,
                h,
                4 * w,
                PIXEL_FORMAT_32BPP_PARGB,
                bits.cast(),
                &mut c.bitmap,
            ))?;
            check(gp::GdipGetImageGraphicsContext(c.bitmap.cast(), &mut c.g))?;
            check(gp::GdipSetPageUnit(c.g, gp::UnitPixel))?;
            check(gp::GdipSetSmoothingMode(c.g, gp::SmoothingModeAntiAlias))?;
            check(gp::GdipCreatePen1(
                0xff000000,
                1.,
                gp::UnitPixel,
                &mut c.pen,
            ))?;
            check(gp::GdipSetPenLineJoin(c.pen, gp::LineJoinRound))?;
            check(gp::GdipCreateSolidFill(0xff000000, &mut c.brush))?;
            Ok(c)
        }
    }
    pub fn begin(&self, sx: f32, sy: f32, x: f32, y: f32) -> io::Result<()> {
        unsafe {
            check(gp::GdipResetClip(self.g))?;
            check(gp::GdipResetWorldTransform(self.g))?;
            check(gp::GdipGraphicsClear(self.g, 0))?;
            check(gp::GdipTranslateWorldTransform(
                self.g,
                x,
                y,
                gp::MatrixOrderPrepend,
            ))?;
            check(gp::GdipScaleWorldTransform(
                self.g,
                sx,
                sy,
                gp::MatrixOrderPrepend,
            ))
        }
    }
    pub fn screen_coordinates(&self) -> io::Result<()> {
        unsafe { check(gp::GdipResetWorldTransform(self.g)) }
    }
    pub fn clip_minimap(&self) -> io::Result<()> {
        unsafe {
            let mut p = null_mut();
            check(gp::GdipCreatePath(gp::FillModeAlternate, &mut p))?;
            for (x, y, a) in [
                (4., 4., 180.),
                (208., 4., 270.),
                (208., 208., 0.),
                (4., 208., 90.),
            ] {
                gp::GdipAddPathArc(p, x, y, 28., 28., a, 90.);
            }
            gp::GdipClosePathFigure(p);
            let result = check(gp::GdipSetClipPath(self.g, p, gp::CombineModeReplace));
            gp::GdipDeletePath(p);
            result
        }
    }
    pub fn background(&self, image: &Preview, w: f32, h: f32) {
        unsafe {
            gp::GdipDrawImageRect(self.g, image.image.cast(), 0., 0., w, h);
        }
    }
    fn stroke(&self, color: u32, width: f32) {
        unsafe {
            gp::GdipSetPenColor(self.pen, color);
            gp::GdipSetPenWidth(self.pen, width);
        }
    }
    pub fn line(&self, p: &[gp::PointF], color: u32, width: f32) {
        if p.len() < 2 {
            return;
        }
        self.stroke(color, width);
        unsafe {
            gp::GdipDrawLines(self.g, self.pen, p.as_ptr(), p.len() as i32);
        }
    }
    pub fn polygon(&self, p: &[gp::PointF], color: u32) {
        if p.len() < 3 {
            return;
        }
        unsafe {
            gp::GdipSetSolidFillColor(self.brush, color);
            gp::GdipFillPolygon(
                self.g,
                self.brush.cast(),
                p.as_ptr(),
                p.len() as i32,
                gp::FillModeAlternate,
            );
        }
    }
    pub fn dot(&self, p: gp::PointF, r: f32, fill: u32, edge: u32, width: f32) {
        unsafe {
            if fill != 0 {
                gp::GdipSetSolidFillColor(self.brush, fill);
                gp::GdipFillEllipse(self.g, self.brush.cast(), p.X - r, p.Y - r, 2. * r, 2. * r);
            }
            if width > 0. {
                self.stroke(edge, width);
                gp::GdipDrawEllipse(self.g, self.pen, p.X - r, p.Y - r, 2. * r, 2. * r);
            }
        }
    }
    /// Turn the GDI status strip into premultiplied pixels. Only the dark
    /// background is translucent. Glyph interiors stay opaque.
    pub fn paint_status(&mut self, menu: &super::panel_fallback::Menu) -> io::Result<()> {
        self.paint_strip(|dc| unsafe { menu.paint(dc) })
    }

    pub fn paint_strip(&mut self, draw: impl FnOnce(HDC)) -> io::Result<()> {
        self.paint_pixels(draw, |pixels| {
            for pixel in pixels {
                let rgb = *pixel & 0xffffff;
                *pixel = if rgb == 0x020617 {
                    0x8001030c
                } else {
                    0xff000000 | rgb
                };
            }
        })
    }

    /// Convert GDI output to premultiplied BGRA before presenting a layered window.
    pub fn paint_pixels(
        &mut self,
        draw: impl FnOnce(HDC),
        finish: impl FnOnce(&mut [u32]),
    ) -> io::Result<()> {
        draw(self.dc);
        unsafe {
            GdiFlush();
            let mut section: DIBSECTION = mem::zeroed();
            if GetObjectW(
                self.dib,
                mem::size_of::<DIBSECTION>() as i32,
                (&mut section as *mut DIBSECTION).cast(),
            ) == 0
                || section.dsBm.bmBits.is_null()
            {
                return Err(io::Error::last_os_error());
            }
            // Canvas owns a top-down 32-bit DIB of exactly w*h pixels.
            let pixels = std::slice::from_raw_parts_mut(
                section.dsBm.bmBits.cast::<u32>(),
                self.w as usize * self.h as usize,
            );
            finish(pixels);
        }
        Ok(())
    }

    pub fn copy_to(&self, dc: HDC, x: i32, y: i32) -> io::Result<()> {
        unsafe {
            check(gp::GdipFlush(self.g, gp::FlushIntentionSync))?;
            if BitBlt(dc, x, y, self.w, self.h, self.dc, 0, 0, SRCCOPY) == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }

    fn blend() -> BLENDFUNCTION {
        BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 248,
            AlphaFormat: AC_SRC_ALPHA as u8,
        }
    }

    #[cfg(test)]
    pub fn preview_on(&self, dc: HDC, x: i32, y: i32) {
        unsafe {
            assert_ne!(
                AlphaBlend(
                    dc,
                    x,
                    y,
                    self.w,
                    self.h,
                    self.dc,
                    0,
                    0,
                    self.w,
                    self.h,
                    Self::blend()
                ),
                0
            );
        }
    }

    pub fn present(&self, hwnd: HWND, b: Bounds) -> io::Result<()> {
        unsafe {
            check(gp::GdipFlush(self.g, gp::FlushIntentionSync))?;
            let blend = Self::blend();
            if UpdateLayeredWindow(
                hwnd,
                null_mut(),
                &POINT { x: b.x, y: b.y },
                &SIZE {
                    cx: self.w,
                    cy: self.h,
                },
                self.dc,
                &POINT { x: 0, y: 0 },
                0,
                &blend,
                ULW_ALPHA,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }
}
impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            if !self.brush.is_null() {
                gp::GdipDeleteBrush(self.brush.cast());
            }
            if !self.pen.is_null() {
                gp::GdipDeletePen(self.pen);
            }
            if !self.g.is_null() {
                gp::GdipDeleteGraphics(self.g);
            }
            if !self.bitmap.is_null() {
                gp::GdipDisposeImage(self.bitmap.cast());
            }
            if !self.old.is_null() {
                SelectObject(self.dc, self.old);
            }
            if !self.dib.is_null() {
                DeleteObject(self.dib);
            }
            if !self.dc.is_null() {
                DeleteDC(self.dc);
            }
        }
    }
}
