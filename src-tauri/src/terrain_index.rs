//! Search a compact pyramid of terrain features, then validate on the entire map.
use super::*;

const WIDTH: usize = 16;
const HEIGHT: usize = 8;
const VIEW: usize = 24;

struct Level {
    route: usize,
    source: TerrainSource,
    width: usize,
    cols: usize,
    start: usize,
    end: usize,
}

struct Index {
    signs: Vec<u128>,
    levels: Vec<Level>,
    #[cfg(windows)]
    ranges: Vec<[u32; 2]>,
}

fn signature(g: &Grid, x: usize, y: usize) -> u128 {
    let mut bits = 0u128;
    for row in y..y + HEIGHT {
        let start = row * g.w + x;
        for &v in &g.v[start..start + WIDTH] {
            bits = (bits << 1) | u128::from(v > 0.);
        }
    }
    bits
}

impl Index {
    fn build(widths: &[usize]) -> Self {
        // Allocate once: growing the large zoom index used to require both
        // the old and new allocations during a resize.
        let count = templates()
            .iter()
            .map(|t| {
                widths
                    .iter()
                    .map(|&w| {
                        let h = (w as f32 / t.aspect).round() as usize;
                        2 * (w - WIDTH + 1) * (h - HEIGHT + 1)
                    })
                    .sum::<usize>()
            })
            .sum();
        let mut signs = Vec::with_capacity(count);
        let mut levels = Vec::new();
        for (route, t) in templates().iter().enumerate() {
            for source in [TerrainSource::Luminance, TerrainSource::TrailContrast] {
                for &width in widths {
                    let height = (width as f32 / t.aspect).round() as usize;
                    let grid = high_pass(&resize_terrain(t, width, height, source), 2);
                    let cols = width - WIDTH + 1;
                    let start = signs.len();
                    // Roll one row of 16-bit signs into each vertical window.
                    let mut windows = vec![0u128; cols];
                    for (y, row) in grid.v.chunks_exact(width).enumerate() {
                        let mut bits = 0u16;
                        for (x, &v) in row.iter().enumerate() {
                            bits = (bits << 1) | u16::from(v > 0.);
                            if x + 1 >= WIDTH {
                                let window = &mut windows[x + 1 - WIDTH];
                                *window = (*window << WIDTH) | u128::from(bits);
                            }
                        }
                        if y + 1 >= HEIGHT {
                            signs.extend_from_slice(&windows);
                        }
                    }
                    levels.push(Level {
                        route,
                        source,
                        width,
                        cols,
                        start,
                        end: signs.len(),
                    });
                }
            }
        }
        Self {
            #[cfg(windows)]
            ranges: levels
                .iter()
                .map(|l| [l.start as u32, (l.end - l.start) as u32])
                .collect(),
            signs,
            levels,
        }
    }
}

#[cfg(windows)]
fn gpu_scores(index: &'static Index, query: u128, mask: u128, polarity: i8) -> Option<Vec<u32>> {
    unsafe extern "C" {
        fn terrain_gpu(
            data: *const u8,
            count: u32,
            ranges: *const [u32; 2],
            levels: u32,
            query: *const u8,
            out: *mut u32,
        ) -> bool;
    }
    if crate::resources::light() {
        return None;
    }
    #[cfg(debug_assertions)]
    if std::env::var_os("DIA4_TEST_SCALAR").is_some() {
        return None;
    }
    let mut scores = vec![0u32; index.levels.len()];
    let params = [
        query,
        mask,
        (polarity as i32 as u32 as u128) | ((mask.count_ones() as u128) << 32),
    ];
    // SAFETY: constant data is 3 x 16 bytes. There is one range and output
    // per level. The index lives for the process lifetime and is immutable.
    let ok = unsafe {
        terrain_gpu(
            index.signs.as_ptr().cast(),
            index.signs.len() as u32,
            index.ranges.as_ptr(),
            scores.len() as u32,
            params.as_ptr().cast(),
            scores.as_mut_ptr(),
        )
    };
    ok.then_some(scores)
}

pub(crate) fn warm_up() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        // Hardware device creation can take hundreds of milliseconds. The
        // registration worker can process ordinary maps during this time.
        let _ = std::thread::Builder::new()
            .name("d4-terrain-index".into())
            .spawn(|| {
                let _ = index(false);
                let deep = index(true);
                #[cfg(windows)]
                let _ = gpu_scores(deep, 0, u128::MAX, 0);
            });
    });
}

fn index(zoom: bool) -> &'static Index {
    static NORMAL: OnceLock<Index> = OnceLock::new();
    static ZOOM: OnceLock<Index> = OnceLock::new();
    if zoom {
        ZOOM.get_or_init(|| Index::build(&[44, 48, 53, 58, 64, 71, 78, 86, 96, 106, 117, 129, 142]))
    } else {
        NORMAL.get_or_init(|| Index::build(&[16, 18, 20, 22, 24, 26, 28, 31, 34, 37, 40]))
    }
}

#[cfg_attr(target_arch = "x86_64", target_feature(enable = "popcnt"))]
unsafe fn nearest(values: &[u128], query: u128, valid: u128, polarity: i8) -> (u32, usize) {
    let total = valid.count_ones();
    let mut best = (u32::MAX, 0);
    for (i, &bits) in values.iter().enumerate() {
        let dist = ((bits ^ query) & valid).count_ones();
        let error = match polarity {
            1 => dist,
            -1 => total - dist,
            _ => dist.min(total - dist),
        };
        if error < best.0 {
            best = (error, i);
        }
    }
    best
}

#[cfg(all(test, windows, target_arch = "x86_64"))]
#[test]
fn gpu_and_cpu_choose_the_same_position_with_partial_masks() {
    if !is_x86_feature_detected!("popcnt") {
        return;
    }
    let start = std::time::Instant::now();
    let bank = index(true);
    eprintln!(
        "index {:?}, {} bytes",
        start.elapsed(),
        bank.signs.len() * 16
    );
    for polarity in [-1, 0, 1] {
        let query = bank.signs[bank.signs.len() / 3];
        let mask = 0xff3ff7ffbffffeffffbfff7ffeffffefu128;
        let start = std::time::Instant::now();
        let Some(scores) = gpu_scores(bank, query, mask, polarity) else {
            eprintln!("Hardware compute unavailable, using CPU");
            return;
        };
        let gpu = start.elapsed();
        let start = std::time::Instant::now();
        for (i, l) in bank.levels.iter().enumerate() {
            // SAFETY: CPU capability checked above.
            let (error, pos) =
                unsafe { nearest(&bank.signs[l.start..l.end], query, mask, polarity) };
            assert_eq!(scores[i], (error << 24) | pos as u32);
        }
        eprintln!(
            "{} levels GPU {:?}, CPU {:?}",
            scores.len(),
            gpu,
            start.elapsed()
        );
    }
}

pub(super) fn locate(
    frame: &RgbaImage,
    fine: &Grid,
    candidates: &[usize],
    polarity: i8,
    cancel: &AtomicBool,
) -> Option<WorldSearchResult> {
    #[cfg(target_arch = "x86_64")]
    if !is_x86_feature_detected!("popcnt") {
        return None;
    }
    let aspect = frame.width() as f32 / frame.height() as f32;
    let grid = high_pass(&image_to_grid(frame, VIEW, None), 2);
    if grid.h < HEIGHT {
        return None;
    }
    let left = (VIEW - WIDTH) / 2;
    let top = (grid.h - HEIGHT) / 2;
    let query = signature(&grid, left, top);
    let mut mask = 0u128;
    for y in top..top + HEIGHT {
        for x in left..left + WIDTH {
            mask = (mask << 1) | u128::from(grid.m[y * VIEW + x] > 0.);
        }
    }
    if mask.count_ones() < 96 {
        return None;
    }
    for zoom in [false, true] {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let index = index(zoom);
        let mut ranked = Vec::new();
        #[cfg(windows)]
        let gpu = if zoom && candidates.len() >= 8 {
            gpu_scores(index, query, mask, polarity)
        } else {
            None
        };
        #[cfg(not(windows))]
        let gpu: Option<Vec<u32>> = None;
        for (number, level) in index.levels.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            if !candidates.contains(&level.route) {
                continue;
            }
            // SAFETY: POPCNT was checked at entry on x64.
            let (err, i) = if let Some(scores) = &gpu {
                let packed = scores[number];
                let offset = (packed & 0xffffff) as usize;
                if offset >= level.end - level.start {
                    return None;
                }
                (packed >> 24, offset)
            } else {
                unsafe { nearest(&index.signs[level.start..level.end], query, mask, polarity) }
            };
            let f = level.width as f32 / VIEW as f32;
            let x = (left as f32 - (i % level.cols) as f32) / VIEW as f32;
            let y = top as f32 / grid.h as f32 - (i / level.cols) as f32 * aspect / VIEW as f32;
            let lock = WorldLock {
                route_idx: level.route,
                source: level.source,
                f,
                ox: x,
                oy: y,
                score: 0.,
                signed: 0.,
            };
            ranked.push((err, lock));
        }
        ranked.sort_by_key(|p| p.0);

        let Some(&(err, _)) = ranked.first() else {
            return None;
        };
        if err * 100 > mask.count_ones() * 28 {
            continue;
        }
        let mut poses = Vec::new();
        for (n, (error, seed)) in ranked.iter().take(5).enumerate() {
            if n > 0 && *error > err + 8 {
                break;
            }
            if poses
                .iter()
                .any(|p: &WorldLock| p.route_idx == seed.route_idx && p.score >= 0.80)
            {
                continue;
            }
            let Some(mut pose) = refine_world(fine, seed, 0., 1, 4, polarity, cancel) else {
                continue;
            };
            if pose.score < 0.70 && (!zoom || pose.score < 0.50) {
                if let Some(other) = refine_world(fine, seed, 0.06, 7, 5, polarity, cancel) {
                    if other.score > pose.score {
                        pose = other;
                    }
                }
            }
            poses.push(score_world_coverage(pose, fine));
        }
        poses.sort_by(|a, b| b.score.total_cmp(&a.score));
        let Some(best) = poses.first() else {
            continue;
        };
        let runner_up = poses
            .iter()
            .find(|p| p.route_idx != best.route_idx)
            .map_or(0., |p| p.score);

        let corroborated = zoom
            && err * 6 <= mask.count_ones()
            && best.score >= 0.50
            && poses.iter().any(|p| {
                p.route_idx == best.route_idx
                    && p.source != best.source
                    && p.score >= WORLD_ACCEPT
                    && (p.f - best.f).abs() < 0.02
                    && (p.ox - best.ox).abs() < 0.02
                    && (p.oy - best.oy).abs() < 0.03
            });
        let consistent = best.score >= 0.70
            && poses.iter().skip(1).any(|p| {
                p.route_idx == best.route_idx
                    && p.score >= 0.60
                    && (p.f - best.f).abs() < 0.06
                    && (p.ox - best.ox).abs() < 0.05
                    && (p.oy - best.oy).abs() < 0.05
            });
        if (best.score >= 0.80 || corroborated || consistent) && best.score - runner_up >= 0.1 {
            return Some(WorldSearchResult {
                best: best.clone(),
                runner_up,
            });
        }
        if best.score >= 0.55 && best.score - runner_up >= 0.10 {
            let precise = refine_world(fine, best, 0.014, 5, 2, polarity, cancel)?;
            let precise = score_world_coverage(precise, fine);
            if precise.score >= 0.80 && precise.score - runner_up >= 0.10 {
                return Some(WorldSearchResult {
                    best: precise,
                    runner_up,
                });
            }
        }
    }
    None
}
