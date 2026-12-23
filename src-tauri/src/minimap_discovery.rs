//! Global HUD acquisition. Only used on the single registration thread.
use super::*;

#[path = "hud_atlas.rs"]
mod atlas;

const MIN_SCORE: f32 = 0.73;

struct Region {
    route: usize,
    levels: [Grid; 2],
}

fn regions() -> &'static [Region] {
    static ATLAS: OnceLock<Vec<Region>> = OnceLock::new();
    ATLAS.get_or_init(|| {
        templates()
            .iter()
            .enumerate()
            .filter_map(|(route, t)| {
                if t.id == OVERVIEW_ID {
                    return None;
                }
                let g = minimap_context(route)?;
                Some(Region {
                    route,
                    levels: [2, 4].map(|d| resample(g.w, g.h, &g.v, g.w / d, g.h / d)),
                })
            })
            .collect()
    })
}

// Thin or featureless samples can correlate well with a straight road, a
// menu divider or a single large icon. Require texture across the footprint.
fn textured(p: &Grid) -> bool {
    let mut q = [(0., 0., 0.); 4];
    for (i, &m) in p.m.iter().enumerate() {
        if m == 0. {
            continue;
        }
        let v = p.v[i];
        let k = usize::from(i % p.w >= p.w / 2) + 2 * usize::from(i / p.w >= p.h / 2);
        q[k].0 += 1.;
        q[k].1 += v;
        q[k].2 += v * v;
    }
    q.iter()
        .filter(|&&(n, s, ss)| n >= 10. && ss * n - s * s >= 9. * n * n)
        .count()
        >= 3
}

// Compare against raw context as well as high-pass terrain. This preserves
// broad roads that lose contrast when reduced to 12-16 cells.
fn refine(hud: &RgbaImage, seed: &MiniLock, radius: i32, factors: &[f32]) -> Option<MiniLock> {
    let t = &templates()[seed.route_idx];
    let context = minimap_context(seed.route_idx)?;
    let polarity = seed.signed.signum() as i8;
    let detail = mini_local(hud, seed, radius, factors, polarity);
    let mut best = detail.clone();
    for &factor in factors {
        let span = seed.span_x * factor;
        let side = (span * t.w as f32).round() as usize;
        if side < 12 {
            continue;
        }
        let x = (seed.cx * t.w as f32 - side as f32 * 0.5).round() as i32 + HUD_MARGIN;
        let y = (seed.cy * t.h as f32 - side as f32 * 0.5).round() as i32 + HUD_MARGIN;
        let patch = minimap_patch(hud, side);
        if let Some((s, signed, u, v)) = slide_patch(
            context,
            &patch,
            (x - radius, x + radius),
            (y - radius, y + radius),
            1,
            polarity,
        ) {
            if s < 0.80 || best.as_ref().is_some_and(|m| m.score >= s) {
                continue;
            }
            let p = MiniLock {
                cx: ((u - HUD_MARGIN) as f32 + side as f32 * 0.5) / t.w as f32,
                cy: ((v - HUD_MARGIN) as f32 + side as f32 * 0.5) / t.h as f32,
                score: s,
                signed,
                span_x: span,
                ..seed.clone()
            };
            if detail
                .as_ref()
                .is_some_and(|m| m.score >= 0.59 && near(&p, m))
            {
                best = Some(p);
            }
        }
    }
    best
}

// A recent fix supplies a local scale. Try the adjacent sampling sizes
// when exact-scale registration failed, without loading the global atlas.
pub(super) fn recover(hud: &RgbaImage, old: &MiniLock) -> Option<MiniLock> {
    let cells = old.span_x * templates()[old.route_idx].w as f32;
    if cells < 12. {
        return None;
    }
    let delta = 1. / cells;
    refine(hud, old, 5, &[1., 1. - delta, 1. + delta])
        .filter(|p| p.score >= 0.74 && near(old, p))
        .or_else(|| atlas::recover_masked(hud, old))
}

pub(super) fn find(hud: &RgbaImage, cancelled: impl Fn() -> bool + Sync) -> Option<MiniLock> {
    // The larger context covers HUD patches crossing a regional map edge.
    if let Some(m) = atlas::find(hud, &cancelled) {
        return Some(m);
    }
    if cancelled() {
        return None;
    }
    let patch = minimap_patch(hud, 12);
    if !textured(&patch) || patch.valid_count() < 48. {
        return None;
    }
    let mut coarse = Vec::new();
    #[cfg(target_arch = "x86_64")]
    let mut scores = Vec::new();
    for region in regions() {
        let route = region.route;
        let t = &templates()[route];
        for &span in MINI_SPANS {
            if cancelled() {
                return None;
            }
            let width = span * t.w as f32;
            let g = minimap_context(route)?;
            let level = &region.levels[usize::from(width >= 34.)];
            let dx = g.w as f32 / level.w as f32;
            let dy = g.h as f32 / level.h as f32;
            let side = (width / dx).round() as usize;
            let mut add = |score: f32, x: usize, y: usize| {
                let cx = ((x as f32 + side as f32 * 0.5) * dx - HUD_MARGIN as f32) / t.w as f32;
                let cy = ((y as f32 + side as f32 * 0.5) * dy - HUD_MARGIN as f32) / t.h as f32;
                if (-0.08..=1.08).contains(&cx) && (-0.08..=1.08).contains(&cy) {
                    coarse.push(MiniLock {
                        source: TerrainSource::Luminance,
                        route_idx: route,
                        cx,
                        cy,
                        span_x: span,
                        score: score.abs(),
                        signed: score,
                    });
                }
            };
            #[cfg(target_arch = "x86_64")]
            if correlation::hud_scores(level, &patch, side, &mut scores) {
                let cols = level.w - side + 1;
                let mut peak = (0f32, 0);
                for (i, &s) in scores.iter().enumerate() {
                    if s.abs() > peak.0.abs() && s.is_finite() {
                        let x = ((i % cols) as f32 + side as f32 * 0.5) * dx - HUD_MARGIN as f32;
                        let y = ((i / cols) as f32 + side as f32 * 0.5) * dy - HUD_MARGIN as f32;
                        if (-0.08..=1.08).contains(&(x / t.w as f32))
                            && (-0.08..=1.08).contains(&(y / t.h as f32))
                        {
                            peak = (s, i);
                        }
                    }
                }
                if peak.0.abs() >= 0.46 {
                    add(peak.0, peak.1 % cols, peak.1 / cols);
                }
                continue;
            }
            let p = minimap_patch(hud, side);
            if let Some((score, s, x, y)) =
                slide_patch(level, &p, (0, level.w as i32), (0, level.h as i32), 1, 0)
            {
                if score >= 0.46 {
                    add(s, x as usize, y as usize);
                }
            }
        }
    }
    coarse.sort_unstable_by(|a, b| b.score.total_cmp(&a.score));
    let mut fine = Vec::new();
    for seed in coarse.into_iter().take(32) {
        if cancelled() {
            return None;
        }
        if let Some(p) = refine(hud, &seed, 3, &[0.94, 1., 1.06]) {
            if p.score >= MIN_SCORE - 0.07 {
                fine.push(p);
            }
        }
    }
    // Multiple zoom levels of one route must not count as rival regions.
    fine.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut unique: Vec<MiniLock> = Vec::new();
    for p in fine {
        if let Some(other) = unique.iter().find(|m| m.route_idx == p.route_idx) {
            if p.score >= unique[0].score - 0.07 && !near(other, &p) {
                return None;
            }
        } else {
            unique.push(p);
        }
    }
    // Two overlapping crops may describe the same landmark. Only break
    // a path-distance tie for a near-exact match on the circuit itself,
    // with consistent geography and scale across every competing crop.
    let first = unique.first()?;
    let shared_landmark = first.score >= 0.98
        && route_distance(first) < 0.05
        && unique
            .iter()
            .skip(1)
            .take_while(|m| m.score >= first.score - 0.07)
            .all(|m| {
                let (x, y, s, _) = m.view_on_route(first.route_idx);
                (first.score - m.score) >= 0.03
                    && ((x - first.cx) / first.span_x).hypot((y - first.cy) / first.span_y()) < 0.08
                    && (s / first.span_x - 1.).abs() < 0.1
            });
    let best = if shared_landmark {
        first.clone()
    } else {
        choose(unique).filter(|p| p.score >= MIN_SCORE)?
    };
    if cancelled() {
        return None;
    }
    // Check for another plausible position in the winning region, including
    // peaks suppressed by the per-scale shortlist.
    let rival = mini_search_route(hud, best.route_idx, MINI_SPANS, 0, best.source, Some(&best));
    if rival.is_some_and(|m| m.score >= best.score - 0.07 && !near(&best, &m)) {
        return None;
    }
    Some(best)
}

fn near(a: &MiniLock, b: &MiniLock) -> bool {
    ((a.cx - b.cx) / a.span_x).hypot((a.cy - b.cy) / a.span_y()) < 0.25
        && (0.72..=1.4).contains(&(a.span_x / b.span_x))
}

pub(super) fn confirm(hud: &RgbaImage, p: &MiniLock) -> Option<MiniLock> {
    atlas::confirm(hud, p)
        .or_else(|| refine(hud, p, 5, &[1.]).filter(|m| m.score >= 0.68 && near(p, m)))
}
