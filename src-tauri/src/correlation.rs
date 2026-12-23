//! AVX2 screening only. Rust recalculates shortlisted peaks at full resolution.
use super::{apply_polarity, Grid};

#[repr(C)]
#[derive(Clone, Copy)]
struct Sample {
    offset: u32,
    value: f32,
}

unsafe extern "C" {
    fn rgba_grid(
        pixels: *const u8,
        w: i32,
        h: i32,
        cols: i32,
        rows: i32,
        values: *mut f32,
        valid: *mut f32,
        clean: i32,
    );
    fn world_correlation(
        screen: *const f32,
        mask: *const f32,
        terrain: *const f32,
        stride: usize,
        ref_stride: usize,
        width: usize,
        height: usize,
        row_step: usize,
        minimum: f32,
    ) -> f32;
    fn patch_scores(
        terrain: *const f32,
        stride: usize,
        samples: *const Sample,
        count: usize,
        step: i32,
        cols: usize,
        rows: usize,
        output: *mut f32,
    );
}

#[inline]
pub(super) fn available() -> bool {
    #[cfg(debug_assertions)]
    {
        static SCALAR: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *SCALAR.get_or_init(|| std::env::var_os("DIA4_TEST_SCALAR").is_some()) {
            return false;
        }
    }
    is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma")
}

pub(super) fn grid<const CLEAN: bool>(
    img: &image::RgbaImage,
    cols: usize,
    rows: usize,
) -> Option<Grid> {
    let (w, h) = img.dimensions();
    if !available()
        || cols < 8
        || rows < 1
        || w > 32768
        || h > 32768
        || cols > w as usize
        || rows > h as usize
    {
        return None;
    }
    let mut g = Grid {
        w: cols,
        h: rows,
        v: vec![0.; cols * rows],
        m: vec![0.; cols * rows],
    };
    // SAFETY: no upsampling, at least eight columns and 32-bit products fit.
    // The kernel masks lanes past each cell before reading any RGBA pixels.
    unsafe {
        rgba_grid(
            img.as_raw().as_ptr(),
            w as i32,
            h as i32,
            cols as i32,
            rows as i32,
            g.v.as_mut_ptr(),
            g.m.as_mut_ptr(),
            CLEAN as i32,
        );
    }
    Some(g)
}

pub(super) fn estimate(
    s: &Grid,
    t: &Grid,
    ox: i32,
    oy: i32,
    minimum: f32,
    sparse: bool,
) -> Option<f32> {
    let x = ox.max(0);
    let y = oy.max(0);
    let w = (ox + t.w as i32).min(s.w as i32) - x;
    let h = (oy + t.h as i32).min(s.h as i32) - y;
    if w < 3 || h < 3 || ((w * h) as f32) < minimum {
        return None;
    }
    let (w, h) = (w as usize, h as usize);
    let si = y as usize * s.w + x as usize;
    let ti = (y - oy) as usize * t.w + (x - ox) as usize;
    let budget = if s.w >= super::FINE_W { 800 } else { 320 };
    let rows = if sparse {
        (w * h / budget).clamp(1, h / 3)
    } else {
        1
    };
    let len = (h - 1) * s.w + w;
    let screen = &s.v[si..si + len];
    let mask = &s.m[si..si + len];
    let terrain = &t.v[ti..ti + (h - 1) * t.w + w];
    // SAFETY: the bounded slices cover every loaded row, including the masked tail.
    // No reference to the buffers escapes this synchronous call.
    if !available() {
        return None;
    }
    let score = unsafe {
        world_correlation(
            screen.as_ptr(),
            mask.as_ptr(),
            terrain.as_ptr(),
            s.w,
            t.w,
            w,
            h,
            rows,
            if rows > 1 { minimum * 0.85 } else { minimum },
        )
    };
    score.is_finite().then_some(score)
}

pub(super) fn shortlist(
    terrain: &Grid,
    samples: &[(usize, f64)],
    x: (i32, i32),
    y: (i32, i32),
    step: i32,
    polarity: i8,
) -> Option<Vec<(i32, i32)>> {
    if !available() || !(1..=2).contains(&step) || x.1 < x.0 || y.1 < y.0 {
        return None;
    }
    let cols = ((x.1 - x.0) / step + 1) as usize;
    let rows = ((y.1 - y.0) / step + 1) as usize;
    if cols < 16 || cols * rows < 240 || samples.len() < 96 {
        return None;
    }
    // Sample across the valid support. Uneven spacing avoids locking onto a
    // single column when the number of samples divides the patch width.
    let count = 96;
    let mut probes = Vec::with_capacity(count);
    let mut sum = 0.;
    for i in 0..count {
        let offset = (i * 37 + 17) % count;
        let index = (i * count + offset) * samples.len() / (count * count);
        let (at, value) = samples[index];
        probes.push(Sample {
            offset: u32::try_from(at).ok()?,
            value: value as f32,
        });
        sum += value;
    }
    for p in &mut probes {
        p.value -= (sum / count as f64) as f32;
    }
    let mut scores = vec![0.; cols * rows];
    let start = y.0 as usize * terrain.w + x.0 as usize;
    let last_offset = probes.iter().map(|sample| sample.offset).max()? as usize;
    let last = (y.1 as usize)
        .checked_mul(terrain.w)?
        .checked_add(x.1 as usize)?
        .checked_add(last_offset)?;
    let data = terrain.v.get(start..=last)?;
    // SAFETY: the final column of the last candidate
    // plus the largest offset fits in data. Each output row has at least 16 cells.
    unsafe {
        patch_scores(
            data.as_ptr(),
            terrain.w,
            probes.as_ptr(),
            count,
            step,
            cols,
            rows,
            scores.as_mut_ptr(),
        );
    }
    let mut best = [(f32::NEG_INFINITY, 0usize); 12];
    for (i, score) in scores.into_iter().enumerate() {
        let score = apply_polarity(score, polarity);
        if score > best[11].0 && score.is_finite() {
            let mut j = 11;
            while j > 0 && score > best[j - 1].0 {
                best[j] = best[j - 1];
                j -= 1;
            }
            best[j] = (score, i);
        }
    }
    if !best[0].0.is_finite() {
        return None;
    }
    let mut peaks: Vec<_> = best
        .iter()
        .filter(|p| p.0.is_finite())
        .map(|&(_, i)| {
            (
                x.0 + (i % cols) as i32 * step,
                y.0 + (i / cols) as i32 * step,
            )
        })
        .collect();
    peaks.sort_unstable_by_key(|&(x, y)| (y, x));
    Some(peaks)
}

// Compact promising origins in row-major order without a branch per pixel.
pub(super) fn hud_candidates(scores: &[f32], threshold: f32, hits: &mut Vec<usize>) {
    hits.clear();
    let mut groups = scores.chunks_exact(8);
    for (i, group) in groups.by_ref().enumerate() {
        // SAFETY: SSE is part of x64, and each unaligned load reads four
        // values from the eight-element chunk. NaNs compare false.
        let mut mask = unsafe {
            use std::arch::x86_64::*;
            let limit = _mm_set1_ps(threshold);
            let a = _mm_loadu_ps(group.as_ptr());
            let b = _mm_loadu_ps(group.as_ptr().add(4));
            _mm_movemask_ps(_mm_cmpge_ps(a, limit)) | (_mm_movemask_ps(_mm_cmpge_ps(b, limit)) << 4)
        };
        while mask != 0 {
            hits.push(i * 8 + mask.trailing_zeros() as usize);
            mask &= mask - 1;
        }
    }
    let tail = groups.remainder();
    for (i, &v) in tail.iter().enumerate() {
        if v >= threshold {
            hits.push(scores.len() - tail.len() + i);
        }
    }
}

pub(super) fn hud_scores(level: &Grid, patch: &Grid, side: usize, scores: &mut Vec<f32>) -> bool {
    if side == 0 || side > level.w.min(level.h) || (patch.w, patch.h) != (12, 12) {
        return false;
    }
    let cols = level.w - side + 1;
    let rows = level.h - side + 1;
    if cols < 16 {
        return false;
    }
    let mut samples = [Sample {
        offset: 0,
        value: 0.,
    }; 144];
    let mut count = 0;
    let mut sum = 0.;
    for (i, &m) in patch.m.iter().enumerate() {
        if m == 0. {
            continue;
        }
        let x = (2 * (i % patch.w) + 1) * side / (2 * patch.w);
        let y = (2 * (i / patch.w) + 1) * side / (2 * patch.h);
        samples[count] = Sample {
            offset: (y * level.w + x) as u32,
            value: patch.v[i],
        };
        sum += patch.v[i];
        count += 1;
    }
    if count < 48 {
        return false;
    }
    let mean = sum / count as f32;
    let mut norm = 0.;
    for p in &mut samples[..count] {
        p.value -= mean;
        norm += p.value * p.value;
    }
    if norm < 1. {
        return false;
    }
    let factor = norm.sqrt().recip();
    for p in &mut samples[..count] {
        p.value *= factor;
    }
    scores.resize(rows * cols, 0.);
    assert_eq!(patch.m.len(), 144);
    assert_eq!(level.v.len(), level.w * level.h);
    if !available() {
        // Keep the same sample origins on CPUs without AVX2. Independent
        // accumulators let LLVM use baseline x64 vector instructions.
        for (row, out) in scores.chunks_exact_mut(cols).enumerate() {
            for col in (0..cols).step_by(8) {
                let start = col.min(cols - 8);
                let base = row * level.w + start;
                let (mut sums, mut sq, mut cross) = ([0f32; 8], [0f32; 8], [0f32; 8]);
                for sample in &samples[..count] {
                    let offset = base + sample.offset as usize;
                    let block = &level.v[offset..offset + 8];
                    for i in 0..8 {
                        let v = block[i];
                        sums[i] += v;
                        sq[i] += v * v;
                        cross[i] += sample.value * v;
                    }
                }
                for i in 0..8 {
                    let variance = sq[i] - sums[i] * sums[i] / count as f32;
                    out[start + i] = if variance > 0. {
                        cross[i] / variance.sqrt()
                    } else {
                        0.
                    };
                }
            }
        }
        return true;
    }
    // SAFETY: projected patch offsets are inside side x side. Both dimensions
    // include the entire final patch, with at least sixteen origins per row.
    unsafe {
        patch_scores(
            level.v.as_ptr(),
            level.w,
            samples.as_ptr(),
            count,
            1,
            cols,
            rows,
            scores.as_mut_ptr(),
        );
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automatch::{slide_patch, zncc_at};

    #[test]
    fn candidate_filter_preserves_order_and_tail() {
        let scores: Vec<_> = [0.56, 0.3, f32::NAN, 0.75, -1., 0.57, 0.55]
            .into_iter()
            .cycle()
            .take(35)
            .collect();
        let mut hits = Vec::new();
        for len in 0..=scores.len() {
            hud_candidates(&scores[..len], 0.56, &mut hits);
            let expected: Vec<_> = (0..len).filter(|&i| scores[i] >= 0.56).collect();
            assert_eq!(hits, expected);
        }
    }

    #[test]
    fn mixed_width_cell_averages_preserve_ui_masks() {
        if !available() {
            return;
        }
        let img = image::RgbaImage::from_fn(379, 217, |x, y| {
            let word = (x + y * 379).wrapping_mul(2654435761);
            image::Rgba(word.to_le_bytes())
        });
        for (cols, rows) in [(8, 4), (48, 27), (129, 73), (177, 182), (379, 217)] {
            let clean = grid::<true>(&img, cols, rows).unwrap();
            let (v, m) = crate::automatch::grid_samples::sample::<true>(&img, cols, rows);
            assert_eq!(clean.m, m);
            assert!(clean.v.iter().zip(v).all(|(a, b)| (a - b).abs() < 0.001));
            let fast = grid::<false>(&img, cols, rows).unwrap();
            let slow = crate::automatch::scalar_grid(&img, cols, rows);
            assert_eq!(fast.m, slow.m);
            assert!(fast
                .v
                .iter()
                .zip(slow.v)
                .all(|(a, b)| (a - b).abs() < 0.0001));
        }
    }

    fn texture(w: usize, h: usize) -> Grid {
        let mut state = 0x7ff0f23au32;
        let v = (0..w * h)
            .map(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                (state >> 24) as f32 - 128.
            })
            .collect();
        Grid {
            w,
            h,
            v,
            m: vec![1.; w * h],
        }
    }

    #[test]
    fn clipped_vector_rows_match_the_scalar_score_with_masks() {
        if !available() {
            return;
        }
        let mut screen = texture(53, 31);
        let reference = texture(47, 38);
        for i in (0..screen.v.len()).step_by(7) {
            screen.m[i] = 0.;
            screen.v[i] = 0.;
        }
        for x in -17..27 {
            for y in [-14, 0, 11] {
                let baseline = zncc_at(&screen, &reference, x, y, 12.).unwrap();
                let accelerated = estimate(&screen, &reference, x, y, 12., false).unwrap();
                assert!((baseline - accelerated).abs() < 0.00001);
            }
        }
    }

    #[test]
    fn patch_candidates_cover_both_strides_and_last_unaligned_block() {
        let terrain = texture(90, 53);
        for step in [1, 2] {
            for col in 0..=35 {
                let x = 1 + col * step;
                let y = 36;
                let mut patch = texture(19, 17);
                for i in 0..patch.v.len() {
                    let index = (y as usize + i / patch.w) * terrain.w + x as usize + i % patch.w;
                    patch.v[i] = -terrain.v[index];
                    if i % 7 == 0 {
                        patch.m[i] = 0.;
                    }
                }
                let (score, signed, px, py) =
                    slide_patch(&terrain, &patch, (1, 71), (0, 36), step, -1).unwrap();
                assert_eq!((px, py), (x, y));
                assert!(score > 0.9999 && signed < -0.9999);
            }
        }
    }
}
