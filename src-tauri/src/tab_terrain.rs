//! Align the HUD to the last verified Tab image using the current game's terrain colors.
use super::*;

pub struct TabTerrain {
    pub route: usize,
    grid: Grid,
    map_view: (usize, f32, f32, f32),
    // Rectangle of the selected route, in the coordinates of the captured grid.
    rect: (f32, f32, f32, f32),
}

impl TabTerrain {
    pub fn capture(frame: &RgbaImage, pose: &WorldLock, route: usize) -> Option<Self> {
        let (w, h) = frame.dimensions();
        let (x, y, rw, rh) = pose.rect(w as f32 / h as f32);
        let [a, b, c, d] = templates()[pose.route_idx].bounds;
        let [u, v, s, t] = templates()[route].bounds;
        let (left, top, width, height) = (
            x + (u - a) * rw / c,
            y + (v - b) * rh / d,
            rw * s / c,
            rh * t / d,
        );
        // Keep the visible geographic area, excluding the map navigation and footer.
        let x0 = ((left - 0.10 * width).max(0.02) * w as f32) as u32;
        let y0 = ((top - 0.10 * height).max(0.13) * h as f32) as u32;
        let x1 = ((left + 1.10 * width).min(0.97) * w as f32) as u32;
        let y1 = ((top + 1.10 * height).min(0.94) * h as f32) as u32;
        let cw = x1.checked_sub(x0)?;
        let ch = y1.checked_sub(y0)?;
        if cw < 80 || ch < 80 {
            return None;
        }
        let ratio = (300.0 / (width * w as f32))
            .clamp(0.10, 0.60)
            .min(400.0 / cw.max(ch) as f32);
        let crop = image::imageops::crop_imm(frame, x0, y0, cw, ch).to_image();
        let grid = image_to_grid(&crop, (cw as f32 * ratio).round() as usize, None);
        let (sx, sy) = (grid.w as f32 / cw as f32, grid.h as f32 / ch as f32);
        Some(Self {
            route,
            map_view: (pose.route_idx, pose.f, pose.ox, pose.oy),
            rect: (
                (left * w as f32 - x0 as f32) * sx,
                (top * h as f32 - y0 as f32) * sy,
                width * w as f32 * sx,
                height * h as f32 * sy,
            ),
            grid,
        })
    }

    pub fn same_view(&self, pose: &WorldLock, route: usize) -> bool {
        self.route == route && self.map_view == (pose.route_idx, pose.f, pose.ox, pose.oy)
    }

    fn scan(
        &self,
        hud: &RgbaImage,
        size: usize,
        centre: Option<((f32, f32), i32)>,
        exclude: Option<(i32, i32)>,
    ) -> Option<MiniLock> {
        if size < 10 || size >= self.grid.w.min(self.grid.h) {
            return None;
        }
        let mut patch = minimap_patch(hud, size);
        let half = size as f32 * 0.5;
        // Portals, party icons and the player arrow can overlap at the HUD centre.
        for y in 0..size {
            for x in 0..size {
                if (x as f32 + 0.5 - half).hypot(y as f32 + 0.5 - half) < size as f32 * 0.18 {
                    patch.m[y * size + x] = 0.;
                }
            }
        }
        let (l, t, w, h) = self.rect;
        let (xmin, xmax, ymin, ymax, step) = if let Some(((cx, cy), r)) = centre {
            let (x, y) = (
                (l + cx * w - half).round() as i32,
                (t + cy * h - half).round() as i32,
            );
            (x - r, x + r, y - r, y + r, 1)
        } else {
            (0, self.grid.w as i32, 0, self.grid.h as i32, 2)
        };
        let scan = |x0: i32, x1: i32, y0: i32, y1: i32| {
            slide_patch(
                &self.grid,
                &patch,
                (x0.max(xmin), x1.min(xmax)),
                (y0.max(ymin), y1.min(ymax)),
                step,
                1,
            )
        };
        let (score, signed, x, y) = if let Some((x, y)) = exclude {
            let r = (half * 0.75).ceil() as i32;
            [
                scan(xmin, x - r, ymin, ymax),
                scan(x + r, xmax, ymin, ymax),
                scan(x - r + 1, x + r - 1, ymin, y - r),
                scan(x - r + 1, x + r - 1, y + r, ymax),
            ]
            .into_iter()
            .flatten()
            .max_by(|a, b| a.0.total_cmp(&b.0))
        } else {
            scan(xmin, xmax, ymin, ymax)
        }?;
        Some(MiniLock {
            route_idx: self.route,
            cx: (x as f32 + half - l) / w,
            cy: (y as f32 + half - t) / h,
            span_x: size as f32 / w,
            score,
            signed,
            source: TerrainSource::Luminance,
        })
    }

    pub fn verify(&self, hud: &RgbaImage, p: &MiniLock) -> Option<MiniLock> {
        if p.route_idx != self.route {
            return None;
        }
        let size = (p.span_x * self.rect.2).round() as usize;
        self.scan(hud, size, Some(((p.cx, p.cy), 3)), None)
            .filter(|m| m.score >= 0.74)
    }

    pub fn locate(
        &self,
        hud: &RgbaImage,
        previous: Option<&MiniLock>,
        seed: Option<(f32, f32)>,
    ) -> Option<MiniLock> {
        if let Some(p) = previous {
            if let Some(m) = self.verify(hud, p) {
                return Some(m);
            }
        }
        let [x, y, w, h] = templates()[self.route].bounds;
        let prior = previous
            .filter(|p| p.route_idx == self.route)
            .map(|p| (p.cx, p.cy))
            .or_else(|| seed.map(|(u, v)| ((u - x) / w, (v - y) / h)));
        let centre = prior.map(|point| (point, (self.rect.2 * 0.055).ceil() as i32));
        let min = (self.rect.2 * 0.045).round().max(10.) as usize;
        let max = (self.rect.2 * 0.38).min(100.).round() as usize;
        let mut sizes = Vec::new();
        let mut size = min;
        while size <= max {
            sizes.push(size);
            size = ((size as f32 * 1.12).round() as usize).max(size + 1);
        }
        let mut peaks: Vec<_> = sizes
            .into_iter()
            .filter_map(|sz| self.scan(hud, sz, centre, None))
            .collect();
        peaks.sort_by(|a, b| b.score.total_cmp(&a.score));
        let best = peaks.first()?;
        let refined = self.verify(hud, best)?;
        if refined.score < 0.76 {
            return None;
        }
        let (l, t, w, h) = self.rect;
        let sz = (refined.span_x * w).round() as usize;
        let origin = (
            (l + refined.cx * w - sz as f32 * 0.5).round() as i32,
            (t + refined.cy * h - sz as f32 * 0.5).round() as i32,
        );
        let rival = self.scan(hud, sz, centre, Some(origin));
        let ambiguous = peaks.iter().chain(rival.iter()).any(|p| {
            (p.cx - refined.cx).hypot((p.cy - refined.cy) * h / w) > 0.35 * refined.span_x
                && self
                    .verify(hud, p)
                    .is_some_and(|other| other.score + 0.035 >= refined.score)
        });
        (!ambiguous).then_some(refined)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hud_matches_visible_tab_terrain_without_a_marker_and_rejects_ambiguous_ground() {
        let route = route_index("skovos-east").unwrap();
        let pose = WorldLock {
            route_idx: route,
            f: 1.6,
            ox: -0.25,
            oy: -0.28,
            score: 0.8,
            signed: 0.8,
            source: TerrainSource::Luminance,
        };
        // A zoomed Tab viewport with a repeatable irregular terrain pattern.
        let terrain = RgbaImage::from_fn(800, 480, |x, y| {
            let n = (x / 7).wrapping_mul(0x9e3779b9) ^ (y / 9).wrapping_mul(0x85ebca6b);
            let shade = (35 + (n ^ (n >> 13)).wrapping_mul(0x27d4eb2d) % 165) as u8;
            image::Rgba([shade, shade, shade, 255])
        });
        let tab = TabTerrain::capture(&terrain, &pose, route).unwrap();
        let patch = image::imageops::crop_imm(&terrain, 296, 158, 80, 80).to_image();
        let mut hud =
            image::imageops::resize(&patch, 160, 160, image::imageops::FilterType::Triangle);
        for (x, y, pixel) in hud.enumerate_pixels_mut() {
            if (x as f32 - 80.).hypot(y as f32 - 80.) < 18. {
                *pixel = image::Rgba([255; 4]);
            }
        }
        let m = tab.locate(&hud, None, None).expect("Tab terrain match");
        let (x, y, w, h) = pose.rect(800. / 480.);
        assert!((m.cx - (336. / 800. - x) / w).abs() < 0.007);
        assert!((m.cy - (198. / 480. - y) / h).abs() < 0.012);
        assert!((m.span_x - 80. / (800. * w)).abs() < 0.008);
        assert!(tab.verify(&hud, &m).is_some());
        let flat = RgbaImage::from_pixel(160, 160, image::Rgba([90; 4]));
        assert!(tab.locate(&flat, None, None).is_none());
        let mut repeated = terrain.clone();
        image::imageops::replace(&mut repeated, &patch, 504, 246);
        let repeated = TabTerrain::capture(&repeated, &pose, route).unwrap();
        assert!(repeated.locate(&hud, None, None).is_none());
    }
}
