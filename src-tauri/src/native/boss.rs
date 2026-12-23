//! World boss notifications use the published UTC rotation, independent of HUD tracking.
use super::{canvas::Canvas, *};
use dia4_overlay_lib::overlay::WindowRectInfo;
use std::time::{SystemTime, UNIX_EPOCH};

pub const TIMER: usize = 3;
// https://d4guides.gg/ko/world-bosses — 2026-12-19 14:30 UTC, every 210 minutes.
const ANCHOR: i64 = 1_797_690_600;
const PERIOD: i64 = 210 * 60;
const DISPLAY: i64 = 4;

fn now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn remaining(now: i64) -> i64 {
    (ANCHOR - now).rem_euclid(PERIOD)
}

fn countdown_at(now: i64) -> String {
    // At the spawn instant the next boss is one full rotation away.
    let left = remaining(now);
    let next = if left == 0 { PERIOD } else { left };
    format!("{:02}:{:02}:{:02}", next / 3600, next / 60 % 60, next % 60)
}

pub(super) fn countdown() -> String {
    countdown_at(now_seconds())
}

// Use absolute slots rather than a repeating countdown. Missed notifications
// (sleep, background play or disabled settings) never build up in a queue.
fn slot(now: i64) -> Option<(i64, i64)> {
    let left = remaining(now);
    let minutes = (left + 59) / 60;
    let start = now + left - minutes * 60;
    ((1..=5).contains(&minutes) && now - start < DISPLAY).then_some((start, minutes))
}

// Source-over into a premultiplied BGRA surface.
fn over(base: u32, [r, g, b]: [u8; 3], alpha: u8) -> u32 {
    let a = u32::from(alpha);
    let mix = |src: u8, shift: u32| {
        (u32::from(src) * a + ((base >> shift) & 255) * (255 - a) + 127) / 255
    };
    (mix(255, 24) << 24) | (mix(r, 16) << 16) | (mix(g, 8) << 8) | mix(b, 0)
}

#[derive(Default)]
pub struct Notice {
    layer: Option<HWND>,
    shown: Option<(i64, Bounds)>,
    last: Option<i64>,
}

impl Notice {
    pub fn refresh_capture(&self) {
        if let Some(hwnd) = self.layer {
            let _ = overlay::apply_overlay_flags(hwnd as isize, true, true);
        }
    }

    pub fn hide(&mut self) {
        if self.shown.take().is_some() {
            if let Some(hwnd) = self.layer {
                unsafe {
                    ShowWindow(hwnd, SW_HIDE);
                }
            }
        }
    }

    pub fn tick(&mut self, win: &WindowRectInfo) {
        if self.update(win, now_seconds()).is_err() {
            // An optional banner must not interrupt navigation.
            self.hide();
        }
    }

    pub(super) fn update(&mut self, win: &WindowRectInfo, now: i64) -> io::Result<()> {
        let Some((start, minutes)) =
            slot(now).filter(|_| win.can_track() && win.width >= 300 && win.height >= 100)
        else {
            self.hide();
            return Ok(());
        };
        if self.last == Some(start) && self.shown.is_none() {
            return Ok(());
        }
        let font = (win.height / 42).clamp(18, 48).min(win.width / 15);
        let (w, h) = (15 * font, 2 * font + 8);
        let b = Bounds {
            x: win.x + (win.width - w) / 2,
            y: win.y + (win.height - h) / 2,
            w,
            h,
        };
        if self.shown == Some((start, b)) {
            return Ok(());
        }
        let hwnd = match self.layer {
            Some(hwnd) => hwnd,
            None => {
                let hwnd = create_layer("Diablo IV 월드보스 알림")?;
                self.layer = Some(hwnd);
                hwnd
            }
        };
        let canvas = Self::render(w, h, font, minutes)?;
        canvas.present(hwnd, b)?;
        unsafe {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            raise(hwnd);
        }
        self.shown = Some((start, b));
        self.last = Some(start);
        Ok(())
    }

    fn render(w: i32, h: i32, font: i32, minutes: i64) -> io::Result<Canvas> {
        let mut canvas = Canvas::new(w, h)?;
        let label = wide(&format!("월드보스 출현  {minutes}분 전"));
        let accent = if minutes == 1 {
            [255, 147, 117]
        } else {
            [255, 214, 112]
        };
        let icon = image::load_from_memory_with_format(
            include_bytes!("../../icons/world-boss.png"),
            image::ImageFormat::Png,
        )
        .map_err(io::Error::other)?
        .into_rgba8();
        let side = (2 * font) as u32;
        let icon =
            image::imageops::resize(&icon, side, side, image::imageops::FilterType::Triangle);
        // Draw a coverage mask. Game pixels show through the backing, while
        // antialiased glyphs and the sprite have independent opacity.
        canvas.paint_pixels(
            |dc| unsafe {
                let brush = GetStockObject(BLACK_BRUSH);
                FillRect(
                    dc,
                    &RECT {
                        left: 0,
                        top: 0,
                        right: w,
                        bottom: h,
                    },
                    brush,
                );
                let mut rect = RECT {
                    left: 3 * font,
                    top: 0,
                    right: w - font / 2,
                    bottom: h,
                };
                let face = CreateFontW(
                    -font,
                    0,
                    0,
                    0,
                    700,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET as u32,
                    0,
                    0,
                    ANTIALIASED_QUALITY as u32,
                    0,
                    wide("Malgun Gothic").as_ptr(),
                );
                let old = SelectObject(dc, face);
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextColor(dc, 0xffffff);
                DrawTextW(
                    dc,
                    label.as_ptr(),
                    -1,
                    &mut rect,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
                SelectObject(dc, old);
                DeleteObject(face);
            },
            |pixels| {
                for (y, row) in pixels.chunks_exact_mut(w as usize).enumerate() {
                    for (x, pixel) in row.iter_mut().enumerate() {
                        let fade = x.min(w as usize - 1 - x).min(font as usize) as u32;
                        let backing = if y == 0 || y == h as usize - 1 {
                            over(0, accent, (155 * fade / font as u32) as u8)
                        } else {
                            over(0, [12, 10, 20], (145 * fade / font as u32) as u8)
                        };
                        *pixel = over(backing, accent, *pixel as u8);
                    }
                }
                for (x, y, rgba) in icon.enumerate_pixels() {
                    let i = (y as usize + 4) * w as usize + font as usize + x as usize;
                    let [r, g, b, a] = rgba.0;
                    pixels[i] = over(pixels[i], [r, g, b], (u16::from(a) * 235 / 255) as u8);
                }
            },
        )?;
        Ok(canvas)
    }
}

impl Drop for Notice {
    fn drop(&mut self) {
        if let Some(hwnd) = self.layer.take() {
            unsafe {
                DestroyWindow(hwnd);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn banner_renders_at_game_scale() {
        let _system = DrawingSystem::start().unwrap();
        let (w, h) = (1280, 720);
        let font = (h / 42i32).clamp(18, 48);
        let (bw, bh) = (15 * font, 2 * font + 8);
        for minutes in [5, 1] {
            let banner = Notice::render(bw, bh, font, minutes).unwrap();
            let pixels = banner.pixels();
            let edge = if minutes == 1 { 0xffff9375 } else { 0xffffd670 };
            assert_eq!(pixels[0], 0);
            assert_eq!(pixels[(bw * 2 + bw / 2) as usize] >> 24, 145);
            assert!(pixels
                .chunks_exact(bw as usize)
                .any(|row| row[font as usize..3 * font as usize]
                    .iter()
                    .any(|p| *p >> 24 > 220 && (*p >> 16) & 255 > 140)));
            assert!(pixels.iter().all(|p| {
                let [b, g, r, a] = p.to_le_bytes();
                r.max(g).max(b) <= a
            }));
            assert!(pixels[(2 * bw) as usize..((bh - 2) * bw) as usize].contains(&edge));
            if let Some(dir) = std::env::var_os("DIA4_BANNER_PREVIEW") {
                let atlas = Atlas::load().unwrap();
                let mut desktop = Canvas::new(w, h).unwrap();
                desktop
                    .paint_strip(|dc| {
                        Renderer::default()
                            .paint_desktop(dc, &atlas, 0, false, true, w, h)
                            .unwrap();
                        banner.preview_on(dc, (w - bw) / 2, (h - bh) / 2);
                    })
                    .unwrap();
                let frame = desktop.pixels();
                image::RgbImage::from_fn(w as u32, h as u32, |x, y| {
                    let [b, g, r, _] = frame[(y * w as u32 + x) as usize].to_le_bytes();
                    image::Rgb([r, g, b])
                })
                .save(std::path::PathBuf::from(dir).join(format!("boss-{minutes}.png")))
                .unwrap();
            }
        }
    }

    #[test]
    fn countdown_tracks_the_notice_schedule_and_rolls_over() {
        for spawn in [ANCHOR - PERIOD, ANCHOR, ANCHOR + PERIOD] {
            assert_eq!(countdown_at(spawn - 11663), "03:14:23");
            assert_eq!(countdown_at(spawn - 300), "00:05:00");
            assert_eq!(countdown_at(spawn - 1), "00:00:01");
            assert_eq!(countdown_at(spawn), "03:30:00");
            assert_eq!(countdown_at(spawn + 1), "03:29:59");
        }
    }

    #[test]
    fn alerts_are_limited_to_five_four_second_windows() {
        for spawn in [ANCHOR - PERIOD, ANCHOR, ANCHOR + PERIOD, 1_797_854_400] {
            let alerts: Vec<_> = (spawn - PERIOD..=spawn).filter_map(slot).collect();
            assert_eq!(alerts.len(), 20);
            for (i, group) in alerts.chunks_exact(4).enumerate() {
                let m = 5 - i as i64;
                assert_eq!(group, &[(spawn - m * 60, m); 4]);
            }
            assert!(slot(spawn).is_none());
        }
    }
}
