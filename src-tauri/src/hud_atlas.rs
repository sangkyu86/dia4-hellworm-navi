//! Multi-resolution search of the built-in D4Guides map imagery.
use super::*;

struct Map {
    full: Grid,
    detail: Detail,
    levels: [Grid; 2],
}
fn planes(id: &str) -> Option<(&'static [u8], &'static [u8])> {
    include!(concat!(env!("OUT_DIR"), "/hud_planes.rs"))
}

static CACHE: OnceLock<Vec<Option<Map>>> = OnceLock::new();
fn maps() -> &'static [Option<Map>] {
    CACHE.get_or_init(|| {
        templates()
            .iter()
            .map(|t| {
                let (raw, detail) = planes(&t.id)?;
                let full = Grid {
                    w: 300,
                    h: raw.len() / (300 * 4),
                    v: raw
                        .chunks_exact(4)
                        .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
                        .collect(),
                    m: Vec::new(),
                };
                let levels = [2, 4].map(|d| {
                    let mut g = resample(full.w, full.h, &full.v, full.w / d, full.h / d);
                    g.m = Vec::new();
                    g
                });
                let detail = Detail {
                    w: 600,
                    h: detail.len() / 600,
                    v: detail,
                };
                Some(Map {
                    full,
                    levels,
                    detail,
                })
            })
            .collect()
    })
}

// Very small footprints can reduce different rivers or roads to the same
// silhouette. Keep a byte per pixel and expand only a candidate's neighborhood.
struct Detail {
    w: usize,
    h: usize,
    v: &'static [u8],
}
impl Detail {
    fn sample(&self, p: &MiniLock) -> Option<(Grid, usize, usize)> {
        let half = (p.span_x * self.w as f32 * 0.65).ceil() as usize + 5;
        let x = (p.cx * self.w as f32).round() as usize;
        let y = (p.cy * self.h as f32).round() as usize;
        let (l, t) = (x.saturating_sub(half), y.saturating_sub(half));
        let (w, h) = (
            (x + half).min(self.w).checked_sub(l)?,
            (y + half).min(self.h).checked_sub(t)?,
        );
        let mut v = Vec::with_capacity(w * h);
        for row in t..t + h {
            v.extend(
                self.v[row * self.w + l..row * self.w + l + w]
                    .iter()
                    .map(|&u| u as f32),
            );
        }
        Some((
            Grid {
                w,
                h,
                v,
                m: Vec::new(),
            },
            l,
            t,
        ))
    }
}

fn precise<'a>(p: &MiniLock, patch_at: &impl Fn(usize) -> &'a Grid) -> Option<MiniLock> {
    let d = &maps()[p.route_idx].as_ref()?.detail;
    let (g, l, t) = d.sample(p)?;
    let seed = MiniLock {
        cx: (p.cx * d.w as f32 - l as f32) / g.w as f32,
        cy: (p.cy * d.h as f32 - t as f32) / g.h as f32,
        span_x: p.span_x * d.w as f32 / g.w as f32,
        ..p.clone()
    };
    let m = refine(&g, &seed, patch_at, 3, 5)?;
    let raw = patch_at((m.span_x * g.w as f32).round() as usize);
    let edge = edge_score(&g, raw, &m)?;
    Some(MiniLock {
        cx: (m.cx * g.w as f32 + l as f32) / d.w as f32,
        cy: (m.cy * g.h as f32 + t as f32) / d.h as f32,
        span_x: m.span_x * g.w as f32 / d.w as f32,
        score: (m.score + 2. * edge) / 3.,
        ..m
    })
}

fn search_patch(hud: &RgbaImage, size: usize) -> Grid {
    clean_hud_patch(hud, size, 0.14)
}

fn texture(g: &Grid) -> bool {
    let (mut n, mut s, mut q) = (0., 0., 0.);
    for (&v, &m) in g.v.iter().zip(&g.m) {
        if m > 0. {
            n += 1.;
            s += v;
            q += v * v;
        }
    }
    n >= 48. && q * n - s * s > n * n
}

// Only full acquisition runs these batches. Keep the registration thread
// working too, and merge in input order so ties are deterministic.
fn batches(
    n: usize,
    work: impl Fn(std::ops::Range<usize>) -> Option<Vec<MiniLock>> + Sync,
) -> Option<Vec<MiniLock>> {
    let threads = if crate::resources::light() || n < 16 {
        1
    } else {
        std::thread::available_parallelism().map_or(1, |n| (n.get() / 3).clamp(1, 4))
    };
    if threads == 1 {
        return work(0..n);
    }
    std::thread::scope(|scope| {
        let work = &work;
        let range = |i: usize| i * n / threads..(i + 1) * n / threads;
        let jobs: Vec<_> = (1..threads)
            .map(|i| {
                let part = range(i);
                std::thread::Builder::new().spawn_scoped(scope, move || work(part))
            })
            .collect();
        let mut all = work(range(0))?;
        for (i, job) in jobs.into_iter().enumerate() {
            let part = match job {
                Ok(handle) => handle.join().expect("HUD search thread"),
                Err(_) => work(range(i + 1)),
            };
            all.extend(part?);
        }
        Some(all)
    })
}

fn peaks(
    hud: &RgbaImage,
    patch: &Grid,
    cancelled: &impl Fn() -> bool,
    routes: std::ops::Range<usize>,
) -> Option<Vec<MiniLock>> {
    let mut seeds = Vec::with_capacity(2 * 19 * routes.len());
    #[cfg(target_arch = "x86_64")]
    let mut scores = Vec::new();
    let mut patches = HashMap::new();
    for route_idx in routes {
        let Some(map) = &maps()[route_idx] else {
            continue;
        };
        // Cover each zoom band on the smallest grid with sufficient support.
        const SIZES: [&[usize]; 2] = [
            &[7, 8, 9, 10, 11, 12, 13, 14, 16],
            &[9, 10, 11, 12, 14, 16, 18, 20, 23, 26],
        ];
        for (level, sizes) in map.levels.iter().zip(SIZES) {
            for &side in sizes {
                if cancelled() {
                    return None;
                }
                let mut add = |s: f32, x: usize, y: usize| {
                    let h = side as f32 * 0.5;
                    let (cx, cy) = (
                        (x as f32 + h) / level.w as f32,
                        (y as f32 + h) / level.h as f32,
                    );
                    seeds.push(MiniLock {
                        source: TerrainSource::Luminance,
                        route_idx,
                        cx,
                        cy,
                        span_x: side as f32 / level.w as f32,
                        score: s.abs(),
                        signed: s,
                    });
                };
                #[cfg(target_arch = "x86_64")]
                if correlation::hud_scores(level, patch, side, &mut scores) {
                    let cols = level.w - side + 1;
                    let mut peak = (0.46f32, 0);
                    let mut second = peak;
                    for (i, &s) in scores.iter().enumerate() {
                        if s.abs() <= second.0.abs() || s.abs() > 1.005 || !s.is_finite() {
                            continue;
                        }
                        let far = (i % cols)
                            .abs_diff(peak.1 % cols)
                            .max((i / cols).abs_diff(peak.1 / cols))
                            > side / 3;
                        if s.abs() > peak.0.abs() {
                            if far {
                                second = peak;
                            }
                            peak = (s, i);
                        } else if far {
                            second = (s, i);
                        }
                    }
                    for (s, i) in [peak, second] {
                        if s.abs() > 0.46 {
                            add(s, i % cols, i / cols);
                        }
                    }
                    continue;
                }
                let p = patches
                    .entry(side)
                    .or_insert_with(|| search_patch(hud, side));
                if let Some((score, s, x, y)) =
                    slide_patch(level, p, (0, level.w as i32), (0, level.h as i32), 1, 0)
                {
                    if score > 0.46 {
                        add(s, x as usize, y as usize);
                    }
                }
            }
        }
    }
    Some(seeds)
}

fn refine<'a>(
    g: &Grid,
    p: &MiniLock,
    patch_at: &impl Fn(usize) -> &'a Grid,
    radius: i32,
    delta: usize,
) -> Option<MiniLock> {
    let base = (p.span_x * g.w as f32).round() as usize;
    let mut best = None;
    for size in base.saturating_sub(delta).max(10)..=base + delta {
        let patch = patch_at(size);
        let h = size as f32 * 0.5;
        let x = (p.cx * g.w as f32 - h).round() as i32;
        let y = (p.cy * g.h as f32 - h).round() as i32;
        if let Some((score, signed, u, v)) = slide_patch(
            g,
            patch,
            (x - radius, x + radius),
            (y - radius, y + radius),
            1,
            p.signed.signum() as i8,
        ) {
            if best.as_ref().is_none_or(|old: &MiniLock| old.score < score) {
                best = Some(MiniLock {
                    cx: (u as f32 + h) / g.w as f32,
                    cy: (v as f32 + h) / g.h as f32,
                    span_x: size as f32 / g.w as f32,
                    score,
                    signed,
                    ..p.clone()
                });
            }
        }
    }
    best
}

fn edge_score(g: &Grid, raw: &Grid, p: &MiniLock) -> Option<f32> {
    let n = raw.w;
    let x = (p.cx * g.w as f32 - n as f32 * 0.5).round() as usize;
    let y = (p.cy * g.h as f32 - n as f32 * 0.5).round() as usize;
    let mut crop = raw.clone();
    for i in 0..n {
        crop.v[i * n..(i + 1) * n].copy_from_slice(&g.v[(y + i) * g.w + x..(y + i) * g.w + x + n]);
    }
    let r = (n / 10).clamp(2, 5);
    slide_patch(
        &high_pass(&crop, r),
        &high_pass(raw, r),
        (0, 0),
        (0, 0),
        1,
        p.signed.signum() as i8,
    )
    .map(|r| r.0)
}

pub(super) fn find(hud: &RgbaImage, cancelled: &(impl Fn() -> bool + Sync)) -> Option<MiniLock> {
    if hud.width() < 32 || hud.height() < 32 {
        return None;
    }
    let patch = search_patch(hud, 12);
    if cancelled() || !texture(&patch) {
        return None;
    }
    let mut seeds = batches(maps().len(), |range| peaks(hud, &patch, cancelled, range))?;
    seeds.sort_unstable_by(|a, b| b.score.total_cmp(&a.score));
    // Full and detail searches share each resampled HUD size, including
    // across worker threads. Each search window is bounded by the map width.
    let cache: Vec<OnceLock<Grid>> = (0..=600).map(|_| OnceLock::new()).collect();
    let patch_at = |size: usize| cache[size].get_or_init(|| search_patch(hud, size));
    // Broaden the shortlist only if weak or repeated terrain makes the
    // low-resolution ordering unreliable.
    let limit = match seeds.as_slice() {
        [a, b, ..] if a.score > 0.80 && a.score - b.score > 0.08 => 12,
        [a, ..] if a.score < 0.80 => 96,
        _ => 64,
    };
    let mut ranked = batches(limit.min(seeds.len()), |range| {
        let mut ranked = Vec::new();
        for p in &seeds[range] {
            if cancelled() {
                return None;
            }
            let g = &maps()[p.route_idx].as_ref()?.full;
            let delta = ((p.span_x * g.w as f32 * 0.08).round() as usize).clamp(2, 5);
            let Some(mut m) = refine(g, p, &patch_at, 3, delta) else {
                continue;
            };
            if m.score < 0.74 {
                continue;
            }
            let size = (m.span_x * g.w as f32).round() as usize;
            let Some(edge) = edge_score(g, patch_at(size), &m) else {
                continue;
            };
            m.score = (m.score + edge) * 0.5;
            ranked.push(m);
        }
        Some(ranked)
    })?;
    ranked.sort_by(|a, b| b.score.total_cmp(&a.score));
    if ranked.first()?.span_x < 0.11 {
        let mut checked = Vec::new();
        for p in ranked.iter().take(16) {
            if cancelled() {
                return None;
            }
            if p.span_x < 0.13 {
                if let Some(m) = precise(p, &patch_at) {
                    checked.push(m);
                }
            } else {
                checked.push(p.clone());
            }
        }
        checked.sort_by(|a, b| b.score.total_cmp(&a.score));
        ranked = checked;
    }
    let first = ranked.first()?;
    if first.score < 0.85 {
        return None;
    }
    for m in ranked
        .iter()
        .skip(1)
        .take_while(|m| m.score >= first.score - 0.04)
    {
        let (x, y, s, _) = m.view_on_route(first.route_idx);
        if ((x - first.cx) / first.span_x).hypot((y - first.cy) / first.span_y()) > 0.18
            || (s / first.span_x - 1.).abs() > 0.3
        {
            return None;
        }
    }
    Some(first.clone())
}

// Only revisit a known position. Never warm up the atlas on the tracking thread.
pub(super) fn recover_masked(hud: &RgbaImage, p: &MiniLock) -> Option<MiniLock> {
    let g = &CACHE.get()?.get(p.route_idx)?.as_ref()?.full;
    let size = (p.span_x * g.w as f32).round() as usize;
    if !(12..=85).contains(&size) {
        return None;
    }
    let patch = tab_terrain::icon_masked_patch(hud, size)?;
    if !texture(&patch) {
        return None;
    }
    let m = refine(g, p, &|_| &patch, 5, 0)?;
    if m.score < 0.82 || !near(&m, p) || edge_score(g, &patch, &m)? < 0.68 {
        return None;
    }
    Some(MiniLock {
        source: TerrainSource::Luminance,
        ..m
    })
}

#[test]
fn masked_recovery_needs_real_terrain_beneath_icons() {
    let route_idx = route_index("skovos-east").unwrap();
    let g = &maps()[route_idx].as_ref().unwrap().full;
    let p = MiniLock {
        route_idx,
        source: TerrainSource::Luminance,
        cx: 146. / g.w as f32,
        cy: 86. / g.h as f32,
        span_x: 32. / g.w as f32,
        score: 1.,
        signed: 1.,
    };
    let sample = |terrain: bool| {
        RgbaImage::from_fn(160, 160, |x, y| {
            let v = if terrain {
                g.v[(70 + y as usize / 5) * g.w + 130 + x as usize / 5] as u8
            } else {
                50
            };
            if (x.abs_diff(35) < 9 || x.abs_diff(125) < 9) && y.abs_diff(80) < 9 {
                image::Rgba([255, 135, 0, 255])
            } else {
                image::Rgba([v, v, v, 255])
            }
        })
    };
    let lock = recover_masked(&sample(true), &p).unwrap();
    assert!((lock.cx - p.cx).abs() < 0.001 && (lock.cy - p.cy).abs() < 0.001);
    assert!(recover_masked(&sample(false), &p).is_none());
}

pub(super) fn confirm(hud: &RgbaImage, p: &MiniLock) -> Option<MiniLock> {
    let g = &maps()[p.route_idx].as_ref()?.full;
    let size = (p.span_x * g.w as f32).round() as usize;
    if !(10..=g.w.min(g.h)).contains(&size) {
        return None;
    }
    let patch = search_patch(hud, size);
    let m = refine(g, p, &|_| &patch, 5, 0)?;
    if !near(&m, p) || m.score < 0.80 {
        return None;
    }
    let edge = edge_score(g, &patch, &m)?;
    (edge >= 0.68).then_some(m)
}
