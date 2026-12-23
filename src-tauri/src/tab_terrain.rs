//! Align the HUD to the last verified Tab image using the current game's terrain colors.
use super::*;

pub struct TabTerrain {
    pub route: usize,
    grid: Grid,
    detail: OnceLock<Grid>,
    #[cfg(target_arch = "x86_64")]
    pyramid: [Grid; 2],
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
            #[cfg(target_arch = "x86_64")]
            pyramid: [2, 4]
                .map(|step| resample(grid.w, grid.h, &grid.v, grid.w / step, grid.h / step)),
            grid,
            detail: OnceLock::new(),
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
        // Exclude overlapping portals, party icons and the player marker.
        let patch = clean_hud_patch(hud, size, 0.18);
        self.scan_patch(&patch, centre, exclude)
    }

    fn scan_patch(
        &self,
        patch: &Grid,
        centre: Option<((f32, f32), i32)>,
        exclude: Option<(i32, i32)>,
    ) -> Option<MiniLock> {
        let size = patch.w;
        let half = size as f32 * 0.5;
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
                patch,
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

    // On a missed correction, recheck neighboring sampling sizes and a
    // slightly wider local area before discarding a verified Tab reference.
    pub(super) fn recover_near(&self, hud: &RgbaImage, p: &MiniLock) -> Option<MiniLock> {
        if self.route != p.route_idx {
            return None;
        }
        if let Some(lock) = self.verify_tracked(hud, p) {
            return Some(lock);
        }
        let size = (p.span_x * self.rect.2).round() as usize;
        if !(12..=100).contains(&size) {
            return None;
        }
        let radius = ((size as f32 * 0.15).ceil() as i32).clamp(4, 9);
        let mut best: Option<MiniLock> = None;
        for n in [size, size - 1, size + 1, size - 2, size + 2] {
            if (n.abs_diff(size) as f32) > size as f32 * 0.09 {
                continue;
            }
            let Some(lock) = self.scan(hud, n, Some(((p.cx, p.cy), radius)), None) else {
                continue;
            };
            if lock.score < 0.78
                || ((lock.cx - p.cx) / p.span_x).hypot((lock.cy - p.cy) / p.span_y()) >= 0.15
            {
                continue;
            }
            if let Some(old) = &best {
                if (old.score - lock.score).abs() < 0.035
                    && ((lock.cx - old.cx) / p.span_x).hypot((lock.cy - old.cy) / p.span_y()) > 0.08
                {
                    return None;
                }
                if old.score >= lock.score {
                    continue;
                }
            }
            best = Some(lock);
        }
        best
    }

    // Restrict extra masking to a previously tracked location. A global
    // lookup must still pass the full unmodified ambiguity checks.
    pub(super) fn verify_tracked(&self, hud: &RgbaImage, p: &MiniLock) -> Option<MiniLock> {
        if let Some(lock) = self.verify(hud, p) {
            return Some(lock);
        }
        let size = (p.span_x * self.rect.2).round() as usize;
        if p.route_idx != self.route || size < 10 || size >= self.grid.w.min(self.grid.h) {
            return None;
        }
        let patch = icon_masked_patch(hud, size)?;
        // slide_patch additionally requires at least 30% of the whole square.
        self.scan_patch(&patch, Some(((p.cx, p.cy), 3)), None)
            .filter(|m| {
                m.score >= 0.78
                    && ((m.cx - p.cx) / p.span_x).hypot((m.cy - p.cy) / p.span_y()) < 0.15
            })
    }

    #[cfg(target_arch = "x86_64")]
    fn quick_locate(
        &self,
        hud: &RgbaImage,
        sizes: &[usize],
        prior: Option<(f32, f32)>,
    ) -> Option<MiniLock> {
        if !correlation::available() {
            return None;
        }

        let (l, t, w, h) = self.rect;
        let mut patch = clean_hud_patch(hud, 12, 0.10);
        for (i, m) in patch.m.iter_mut().enumerate() {
            if (4..8).contains(&(i % 12)) && (4..8).contains(&(i / 12)) {
                *m = 0.;
            }
        }
        let mut ranked = Vec::new();
        let mut scores = Vec::new();
        let mut hits = Vec::new();
        for &size in sizes {
            let level = if size < 32 {
                &self.pyramid[0]
            } else {
                &self.pyramid[1]
            };
            let sx = self.grid.w as f32 / level.w as f32;
            let sy = self.grid.h as f32 / level.h as f32;
            let side = (size as f32 / sx).round() as usize;
            if side < 5 || side >= level.w.min(level.h) {
                continue;
            }
            let cols = level.w - side + 1;
            if !correlation::hud_scores(level, &patch, side, &mut scores) {
                continue;
            }
            let mut peak = (0., 0., 0.);
            let mut second = (0., 0., 0.);
            correlation::hud_candidates(&scores, 0.56, &mut hits);
            for &i in &hits {
                let score = scores[i];
                if !score.is_finite() || score <= second.0 {
                    continue;
                }
                let dx = ((i % cols) as f32 + side as f32 * 0.5) * sx;
                let dy = ((i / cols) as f32 + side as f32 * 0.5) * sy;
                if prior.is_some_and(|(x, y)| {
                    (l + x * w - dx).abs().max((t + y * h - dy).abs()) > w * 0.055
                }) {
                    continue;
                }

                let far = (peak.1 - dx).abs().max((peak.2 - dy).abs()) > size as f32 * 0.30;
                if score > peak.0 {
                    if far {
                        second = peak;
                    }
                    peak = (score, dx, dy);
                } else if far {
                    second = (score, dx, dy);
                }
            }
            for (score, x, y) in [peak, second] {
                if score >= 0.56 {
                    ranked.push((score, size, (x - l) / w, (y - t) / h));
                }
            }
        }
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
        let &(score, size, cx, cy) = ranked.first()?;
        let nearby = |x: f32, y: f32| ((x - cx) * w).hypot((y - cy) * h) <= size as f32 * 0.28;
        let support = ranked
            .iter()
            .take_while(|p| p.0 >= score - 0.05)
            .filter(|p| nearby(p.2, p.3))
            .count();
        let margin = if support >= 3 && score >= 0.88 {
            0.055
        } else {
            0.09
        };
        // A straight road can match at several incompatible scales at the same point.
        let ambiguous = ranked.iter().skip(1).any(|&(s, other, x, y)| {
            let ratio = other as f32 / size as f32;
            (s >= score - margin && !nearby(x, y))
                || (s >= score - 0.06 && !(0.69..=1.45).contains(&ratio))
        });
        if score < 0.78 || ambiguous {
            return None;
        }
        let center = Some(((cx, cy), 3));
        let mut pose = self.scan(hud, size, center, None)?;
        if pose.score < 0.93 {
            let at = sizes.binary_search(&size).ok()?;
            for &neighbor in &sizes[at.saturating_sub(1)..(at + 2).min(sizes.len())] {
                if neighbor == size {
                    continue;
                }
                if let Some(other) = self.scan(hud, neighbor, center, None) {
                    if other.score > pose.score {
                        pose = other;
                    }
                }
            }
        }

        (pose.score >= 0.86).then_some(pose)
    }

    // Recheck unresolved peaks at adjacent integer scales. A high-pass
    // comparison separates lookalike silhouettes using fine terrain detail.
    fn resolve(
        &self,
        hud: &RgbaImage,
        peaks: &[MiniLock],
        rival: Option<&MiniLock>,
    ) -> Option<MiniLock> {
        let (l, t, w, h) = self.rect;
        if peaks.first()?.score < 0.60 {
            return None;
        }
        let detail = self.detail.get_or_init(|| high_pass(&self.grid, 2));
        let mut ranked = Vec::new();
        let mut patches = HashMap::new();
        for seed in peaks.iter().chain(rival).filter(|p| p.score >= 0.60) {
            let base = (seed.span_x * w).round() as usize;
            let delta = (base / 12).clamp(2, 5);
            for size in base.saturating_sub(delta).max(10)..=base + delta {
                if size >= self.grid.w.min(self.grid.h) {
                    continue;
                }
                let (raw, patch) = patches.entry(size).or_insert_with(|| {
                    let raw = clean_hud_patch(hud, size, 0.18);
                    let patch = high_pass(&raw, 2);
                    (raw, patch)
                });
                let half = size as f32 * 0.5;
                let x = (l + seed.cx * w - half).round() as i32;
                let y = (t + seed.cy * h - half).round() as i32;
                let Some((edge, _, u, v)) =
                    slide_patch(detail, patch, (x - 3, x + 3), (y - 3, y + 3), 1, 1)
                else {
                    continue;
                };
                let Some((score, signed, _, _)) =
                    slide_patch(&self.grid, raw, (u, u), (v, v), 1, 1)
                else {
                    continue;
                };
                if score >= 0.74 {
                    ranked.push((
                        (edge + score) * 0.5,
                        edge,
                        MiniLock {
                            score,
                            signed,
                            cx: (u as f32 + half - l) / w,
                            cy: (v as f32 + half - t) / h,
                            span_x: size as f32 / w,
                            ..seed.clone()
                        },
                    ));
                }
            }
        }
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
        let &(quality, edge, ref best) = ranked.first()?;
        if edge < 0.80 || best.score < 0.90 {
            return None;
        }
        let other = ranked.iter().find(|(_, _, m)| {
            (m.cx - best.cx).hypot((m.cy - best.cy) * h / w) > 0.35 * best.span_x
        });
        if other.is_some_and(|(s, _, _)| quality <= *s + 0.035) {
            return None;
        }
        // At a newly resolved scale a second copy of the same terrain can
        // have been absent from every coarse peak. Check it before locking.
        let size = (best.span_x * w).round() as usize;
        let half = size as f32 * 0.5;
        let origin = (
            (l + best.cx * w - half).round() as i32,
            (t + best.cy * h - half).round() as i32,
        );
        let (raw, patch) = patches.get(&size)?;
        if let Some(candidate) = self.scan_patch(raw, None, Some(origin)) {
            let x = (l + candidate.cx * w - half).round() as i32;
            let y = (t + candidate.cy * h - half).round() as i32;
            if let Some((e, _, u, v)) =
                slide_patch(detail, patch, (x - 2, x + 2), (y - 2, y + 2), 1, 1)
            {
                if let Some((s, _, _, _)) = slide_patch(&self.grid, raw, (u, u), (v, v), 1, 1) {
                    if (e + s) * 0.5 + 0.035 >= quality {
                        return None;
                    }
                }
            }
        }
        Some(best.clone())
    }

    pub fn locate(
        &self,
        hud: &RgbaImage,
        previous: Option<&MiniLock>,
        seed: Option<(f32, f32)>,
    ) -> Option<MiniLock> {
        if let Some(p) = previous {
            if let Some(m) = self.verify_tracked(hud, p) {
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
        #[cfg(target_arch = "x86_64")]
        if let Some(pose) = self.quick_locate(hud, &sizes, prior) {
            return Some(pose);
        }
        let scan_band = |band: &[usize]| {
            band.iter()
                .filter_map(|&sz| self.scan(hud, sz, centre, None))
                .collect::<Vec<_>>()
        };
        let mut peaks = if centre.is_none()
            && sizes.len() >= 8
            && !crate::resources::light()
            && std::thread::available_parallelism().is_ok_and(|n| n.get() >= 4)
        {
            let (small, large) = sizes.split_at(sizes.len() / 2);
            std::thread::scope(|scope| {
                let first = scope.spawn(|| scan_band(small));
                let second = scan_band(large);
                let mut results = first.join().expect("HUD scale search");
                results.extend(second);
                results
            })
        } else {
            scan_band(&sizes)
        };
        peaks.sort_by(|a, b| b.score.total_cmp(&a.score));
        // Reconsider the scale only if a distant rival would invalidate the first peak.
        let Some(mut refined) = self.verify(hud, peaks.first()?) else {
            return self.resolve(hud, &peaks, None);
        };
        let conflicts = |p: &MiniLock| {
            (p.cx - refined.cx).hypot((p.cy - refined.cy) * self.rect.3 / self.rect.2)
                > 0.35 * refined.span_x
                && p.score + 0.035 >= refined.score
        };
        if peaks.iter().skip(1).any(conflicts) {
            if let Some(p) = peaks
                .iter()
                .take(4)
                .filter_map(|p| self.verify(hud, p))
                .max_by(|a, b| a.score.total_cmp(&b.score))
                .filter(|p| p.score > refined.score + 0.035)
            {
                refined = p;
            }
        }
        if refined.score < 0.76 {
            return self.resolve(hud, &peaks, None);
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
        if ambiguous {
            self.resolve(hud, &peaks, rival.as_ref())
        } else {
            Some(refined)
        }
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
        // A global search must still consult the last verified Tab terrain
        // when the built-in guide has no match for this synthetic region.
        let service = session::Corrections::new(None);
        let mut search = session::Session::new(&service, vec![], None).with_tab_terrain(Some(
            std::sync::Arc::new(TabTerrain::capture(&terrain, &pose, route).unwrap()),
        ));
        let start = std::time::Instant::now();
        loop {
            if let Some((lock, _)) = search.locate(&hud, &service) {
                assert_eq!(lock.route_idx, route);
                assert!((lock.cx - m.cx).abs() < 0.01);
                break;
            }
            assert!(
                start.elapsed().as_secs() < 5,
                "Tab fallback after global search"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let mut off_scale = m.clone();
        off_scale.span_x += 2. / tab.rect.2;
        let recovered = tab
            .recover_near(&hud, &off_scale)
            .expect("nearby Tab sampling size");
        assert!((recovered.cx - m.cx).abs() < 0.01 && (recovered.cy - m.cy).abs() < 0.01);
        assert!(tab
            .recover_near(&RgbaImage::new(160, 160), &off_scale)
            .is_none());
        let mut marked = hud.clone();
        for (u, v, pixel) in marked.enumerate_pixels_mut() {
            for (x, y) in [(47, 47), (112, 48), (47, 111)] {
                if u.abs_diff(x).pow(2) + v.abs_diff(y).pow(2) <= 15 * 15 {
                    *pixel = image::Rgba([245, 217, 117, 255]);
                }
            }
        }
        let direct = tab
            .verify(&marked, &m)
            .expect("ignore icons during sampling");
        assert_eq!((direct.cx, direct.cy), (m.cx, m.cy));
        let size = (m.span_x * tab.rect.2).round() as usize;
        let masked = icon_masked_patch(&marked, size).expect("fallback icon mask");
        let fallback = tab
            .scan_patch(&masked, Some(((m.cx, m.cy), 3)), None)
            .unwrap();
        assert_eq!((fallback.cx, fallback.cy), (m.cx, m.cy));
        let recovered = tab
            .verify_tracked(&marked, &m)
            .expect("visible terrain around gold icons");
        assert_eq!((recovered.cx, recovered.cy), (m.cx, m.cy));
        assert!(tab
            .verify_tracked(
                &RgbaImage::from_pixel(160, 160, image::Rgba([245, 217, 117, 255])),
                &m
            )
            .is_none());
        let flat = RgbaImage::from_pixel(160, 160, image::Rgba([90; 4]));
        assert!(tab.locate(&flat, None, None).is_none());
        let mut repeated = terrain.clone();
        image::imageops::replace(&mut repeated, &patch, 504, 246);
        let repeated = TabTerrain::capture(&repeated, &pose, route).unwrap();
        assert!(repeated.locate(&hud, None, None).is_none());
    }
}

pub(super) fn icon_masked_patch(hud: &RgbaImage, size: usize) -> Option<Grid> {
    let mut patch = masked_patch(hud, size, 0.18);
    // Detect icons before averaging colors. Even one bright edge can
    // dominate a cell on dark terrain. Exclude the entire affected cell.
    let (w, h) = hud.dimensions();
    let mut changed = false;
    for (i, mask) in patch.m.iter_mut().enumerate() {
        if *mask == 0. {
            continue;
        }
        let x = i % size;
        let y = i / size;
        let col = |n: usize| (w as usize * n / size) as u32;
        let row = |n: usize| (h as usize * n / size) as u32;
        let marker = (row(y)..row(y + 1)).any(|v| {
            (col(x)..col(x + 1)).any(|u| {
                let [r, g, b, _] = hud.get_pixel(u, v).0;
                let peak = r.max(g).max(b);
                peak >= 222 || (peak >= 135 && peak - r.min(g).min(b) >= 90)
            })
        });
        if marker {
            *mask = 0.;
            changed = true;
        }
    }
    if !changed {
        return None;
    }
    Some(patch)
}
