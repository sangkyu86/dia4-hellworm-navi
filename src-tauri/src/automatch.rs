//! Automatic terrain registration engine.
//!
//! Matches trail contrast and luminance from calibrated D4Guides tiles
//! against live screenshots of the Diablo IV
//! world map and the top-right minimap, using weighted zero-mean normalized
//! cross-correlation (ZNCC) over a multi-scale, coarse-to-fine search.
//!
//! Only screen pixels are used. Nothing touches the game process.

use image::RgbaImage;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::sync::atomic::{AtomicBool, Ordering};

#[path = "minimap_session.rs"]
pub mod session;
#[path = "tab_terrain.rs"]
pub mod tab_terrain;
#[cfg(target_arch = "x86_64")]
#[path = "correlation.rs"]
mod correlation;
#[path = "terrain_index.rs"]
pub(crate) mod terrain_index;

fn unpack_template(bytes: &[u8]) -> Vec<u8> {
    use std::io::Read;
    let mut raw = Vec::new();
    flate2::read::ZlibDecoder::new(bytes).read_to_end(&mut raw).expect("valid embedded terrain asset");
    raw
}

// ---------------------------------------------------------------------------
// Templates
// ---------------------------------------------------------------------------

pub const OVERVIEW_ID: &str = "sanctuary-overview";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
enum TerrainSource {
    TrailContrast,
    Luminance,
}

pub struct Template {
    pub id: String,
    pub w: usize,
    pub h: usize,
    pub aspect: f32,
    /// D4Guides trail contrast 0..1 (row-major, w*h)
    pub data: Vec<f32>,
    guide_luma: Vec<f32>,
    /// Route bounds width as a fraction of the whole Sanctuary map (for minimap scale sharing)
    pub sanctuary_width: f32,
    bounds: [f32; 4],
    path: Vec<(f32, f32)>,
    pub region: String,
    pub waypoint: String,
}

impl Template {
    fn samples(&self, source: TerrainSource) -> &[f32] {
        match source {
            TerrainSource::TrailContrast => &self.data,
            TerrainSource::Luminance => &self.guide_luma,
        }
    }
}

pub fn preview(id: &str) -> Option<&'static [u8]> {
    include!(concat!(env!("OUT_DIR"), "/previews.rs"))
}

static TEMPLATES: OnceLock<Vec<Template>> = OnceLock::new();

pub fn templates() -> &'static [Template] {
    TEMPLATES.get_or_init(load_templates)
}

pub fn route_index(id: &str) -> Option<usize> {
    templates().iter().position(|t| t.id == id)
}

fn load_templates() -> Vec<Template> {
    let mut meta = HashMap::new();
    let metadata = unpack_template(include_bytes!(concat!(env!("OUT_DIR"), "/sanctuaryHellworms.json.z")));
    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&metadata) {
        if let Some(routes) = v.get("routes").and_then(|r| r.as_array()) {
            for r in routes {
                let id = r.get("id").and_then(|x| x.as_str()).unwrap_or_default().to_string();
                let bounds = ["x", "y", "width", "height"].map(|key|
                    r["boundsInSanctuary"][key].as_f64().unwrap_or(0.0) as f32);
                let region = r.get("region").and_then(|x| x.as_str()).unwrap_or_default().to_string();
                let wp = r.get("waypointName").and_then(|x| x.as_str()).unwrap_or_default().to_string();
                let path = r["pathVertices"].as_array().into_iter().flatten().filter_map(|v|
                    Some((v["x"].as_f64()? as f32, v["y"].as_f64()? as f32))).collect();
                meta.insert(id, (bounds, region, wp, path));
            }
        }
    }

    // Aligned 8-bit luminance planes in terrain_masks.bin entry order.
    let guide_bytes = unpack_template(include_bytes!(concat!(env!("OUT_DIR"), "/d4guides_luma.bin.z")));
    let mut guide = guide_bytes.as_slice();
    let b = unpack_template(include_bytes!(concat!(env!("OUT_DIR"), "/terrain_masks.bin.z")));
    let rd_u16 = |o: usize| u16::from_le_bytes([b[o], b[o + 1]]) as usize;
    let rd_u32 = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]) as usize;
    let mut out = Vec::new();
    if b.len() < 8 || rd_u32(0) != 0x4434_544d {
        return out;
    }
    let count = rd_u32(4);
    let mut off = 8;
    for _ in 0..count {
        let id_len = rd_u16(off);
        off += 2;
        let id = String::from_utf8_lossy(&b[off..off + id_len]).to_string();
        off += id_len;
        let w = rd_u16(off);
        let h = rd_u16(off + 2);
        let aspect = f32::from_le_bytes([b[off + 4], b[off + 5], b[off + 6], b[off + 7]]);
        off += 8;
        let data: Vec<f32> = b[off..off + w * h].iter().map(|&v| v as f32 / 255.0).collect();
        off += w * h;
        let (bounds, region, wp, path) = meta.remove(&id).unwrap_or(([0., 0., 1., 1.], String::new(), String::new(), Vec::new()));
        let (plane, remaining) = guide.split_at(w * h);
        guide = remaining;
        out.push(Template {
            guide_luma: plane.iter().map(|&v| v as f32 / 255.0).collect(),
            id,
            w,
            h,
            aspect,
            data,
            sanctuary_width: bounds[2],
            bounds,
            path,
            region,
            waypoint: wp,
        });
    }
    assert!(guide.is_empty(), "D4Guides terrain dimensions must match");
    out
}

// ---------------------------------------------------------------------------
// Grids
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct Grid {
    pub w: usize,
    pub h: usize,
    pub v: Vec<f32>,
    /// Per-cell weight (0 = ignore: UI chrome, icons, text, outside circle ...)
    pub m: Vec<f32>,
}

impl Grid {
    pub fn valid_count(&self) -> f32 {
        self.m.iter().filter(|&&x| x > 0.0).count() as f32
    }
}

/// Area-average a screenshot into a luminance grid `gw` cells wide.
/// Cells dominated by near-black UI, saturated icons or bright text get weight 0.
pub fn image_to_grid(img: &RgbaImage, gw: usize, gh_override: Option<usize>) -> Grid {
    let iw = img.width() as usize;
    let ih = img.height() as usize;
    let gw = gw.max(4);
    let gh = gh_override
        .unwrap_or_else(|| ((gw as f32) * (ih as f32) / (iw.max(1) as f32)).round() as usize)
        .max(4);
    #[cfg(target_arch = "x86_64")]
    if let Some(g) = correlation::grid(img, gw, gh) {
        return g;
    }
    scalar_grid(img, gw, gh)
}

fn scalar_grid(img: &RgbaImage, gw: usize, gh: usize) -> Grid {
    let iw = img.width() as usize;
    let ih = img.height() as usize;
    let raw = img.as_raw();
    let mut v = vec![0.0f32; gw * gh];
    let mut m = vec![0.0f32; gw * gh];

    for gy in 0..gh {
        let y0 = gy * ih / gh;
        let y1 = ((gy + 1) * ih / gh).max(y0 + 1).min(ih);
        let sy = ((y1 - y0) / 4).max(1);
        for gx in 0..gw {
            let x0 = gx * iw / gw;
            let x1 = ((gx + 1) * iw / gw).max(x0 + 1).min(iw);
            let sx = ((x1 - x0) / 4).max(1);
            let mut sum = 0.0f32;
            let mut n = 0usize;
            let mut good = 0usize;
            let mut y = y0;
            while y < y1 {
                let mut x = x0;
                while x < x1 {
                    let i = (y * iw + x) * 4;
                    let r = raw[i] as f32;
                    let g = raw[i + 1] as f32;
                    let b = raw[i + 2] as f32;
                    let l = 0.299 * r + 0.587 * g + 0.114 * b;
                    let mx = raw[i].max(raw[i + 1]).max(raw[i + 2]) as u16;
                    let mn = raw[i].min(raw[i + 1]).min(raw[i + 2]) as u16;
                    // For 8-bit channels (max-min)/max > 0.62 iff 50*min < 19*max.
                    let saturated = 50 * mn < 19 * mx;
                    sum += l;
                    n += 1;
                    good += ((l >= 9.) & (l <= 232.) & ((l <= 70.) | !saturated)) as usize;
                    x += sx;
                }
                y += sy;
            }
            let idx = gy * gw + gx;
            v[idx] = sum / n.max(1) as f32;
            m[idx] = if good * 10 >= n * 6 { 1.0 } else { 0.0 };
        }
    }
    Grid { w: gw, h: gh, v, m }
}

/// Bilinear resample of a template into a `tw x th` grid (weights = 1).
pub fn resize_template(t: &Template, tw: usize, th: usize) -> Grid {
    resize_terrain(t, tw, th, TerrainSource::TrailContrast)
}

fn resize_terrain(t: &Template, tw: usize, th: usize, source: TerrainSource) -> Grid {
    resample(t.w, t.h, t.samples(source), tw, th)
}

fn resample(width: usize, height: usize, data: &[f32], tw: usize, th: usize) -> Grid {
    let tw = tw.max(2);
    let th = th.max(2);
    resample_window(width, height, data, tw, th, 0..tw, 0..th)
}

fn resample_window(width: usize, height: usize, data: &[f32], tw: usize, th: usize,
    xs: std::ops::Range<usize>, ys: std::ops::Range<usize>) -> Grid {
    let (w,h) = (xs.len(),ys.len());
    let mut v = Vec::with_capacity(w*h);
    for y in ys {
        if width >= tw * 2 && height >= th * 2 {
            let rows = y * height / th..(y + 1) * height / th;
            for x in xs.clone() {
                let cols = x * width / tw..(x + 1) * width / tw;
                let sum: f32 = rows.clone().map(|row| {
                    data[row*width + cols.start..row*width + cols.end].iter().sum::<f32>()
                }).sum();
                v.push(sum / (rows.len() * cols.len()) as f32);
            }
            continue;
        }
        let fy = ((y as f32 + 0.5) * height as f32 / th as f32 - 0.5).clamp(0.0, (height - 1) as f32);
        let y0 = fy.floor() as usize;
        let y1 = (y0 + 1).min(height - 1);
        let wy = fy - y0 as f32;
        for x in xs.clone() {
            let fx = ((x as f32 + 0.5) * width as f32 / tw as f32 - 0.5).clamp(0.0, (width - 1) as f32);
            let x0 = fx.floor() as usize;
            let x1 = (x0 + 1).min(width - 1);
            let wx = fx - x0 as f32;
            let a = data[y0 * width + x0] * (1.0 - wx) + data[y0 * width + x1] * wx;
            let c = data[y1 * width + x0] * (1.0 - wx) + data[y1 * width + x1] * wx;
            v.push(a * (1.0 - wy) + c * wy);
        }
    }
    Grid {
        w,
        h,
        v,
        m: vec![1.0; w * h],
    }
}

/// Subtract a weighted local box mean (radius r). Removes helltide tint / vignette / brightness drift.
pub fn high_pass(g: &Grid, r: usize) -> Grid {
    let (w, h) = (g.w, g.h);
    let mut iv = vec![0.0f64; (w + 1) * (h + 1)];
    let mut im = vec![0.0f64; (w + 1) * (h + 1)];
    for y in 0..h {
        let mut rv = 0.0f64;
        let mut rm = 0.0f64;
        for x in 0..w {
            let i = y * w + x;
            rv += (g.v[i] * g.m[i]) as f64;
            rm += g.m[i] as f64;
            iv[(y + 1) * (w + 1) + x + 1] = iv[y * (w + 1) + x + 1] + rv;
            im[(y + 1) * (w + 1) + x + 1] = im[y * (w + 1) + x + 1] + rm;
        }
    }
    let mut out = vec![0.0f32; w * h];
    for y in 0..h {
        let ya = y.saturating_sub(r);
        let yb = (y + r + 1).min(h);
        for x in 0..w {
            let i = y * w + x;
            if g.m[i] <= 0.0 {
                continue;
            }
            let xa = x.saturating_sub(r);
            let xb = (x + r + 1).min(w);
            let s = iv[yb * (w + 1) + xb] - iv[ya * (w + 1) + xb] - iv[yb * (w + 1) + xa] + iv[ya * (w + 1) + xa];
            let c = im[yb * (w + 1) + xb] - im[ya * (w + 1) + xb] - im[yb * (w + 1) + xa] + im[ya * (w + 1) + xa];
            if c > 0.0 {
                out[i] = g.v[i] - (s / c) as f32;
            }
        }
    }
    Grid {
        w,
        h,
        v: out,
        m: g.m.clone(),
    }
}

/// Weighted ZNCC of `t` placed with its top-left at (ox, oy) inside `s`.
/// Returns the signed correlation, or None if the overlap is too small.
fn zncc_at(s: &Grid, t: &Grid, ox: i32, oy: i32, min_n: f32) -> Option<f32> {
    let x0 = ox.max(0);
    let y0 = oy.max(0);
    let x1 = (ox + t.w as i32).min(s.w as i32);
    let y1 = (oy + t.h as i32).min(s.h as i32);
    if x1 - x0 < 3 || y1 - y0 < 3 {
        return None;
    }
    let width = (x1 - x0) as usize;
    let height = (y1 - y0) as usize;
    if ((width * height) as f32) < min_n {
        return None;
    }

    // World terrain templates are dense. The binary screen mask already
    // zeroes ignored luminance in high_pass. Accumulate independent lanes
    // so the compiler can vectorize without relaxing floating-point rules.
    let mut count = [0.0; 4];
    let mut screen_sum = [0.0; 4];
    let mut terrain_sum = [0.0; 4];
    let mut screen_sq = [0.0; 4];
    let mut terrain_sq = [0.0; 4];
    let mut cross = [0.0; 4];
    for y in y0..y1 {
        let si = y as usize * s.w + x0 as usize;
        let ti = (y - oy) as usize * t.w + (x0 - ox) as usize;
        let a = &s.v[si..si + width];
        let b = &t.v[ti..ti + width];
        let mask = &s.m[si..si + width];
        let mut accumulate = |k: usize, a: f32, b: f32, m: f32| {
            let (a, b, m) = (a as f64, b as f64, m as f64);
            count[k] += m;
            screen_sum[k] += a;
            terrain_sum[k] += m * b;
            screen_sq[k] += a * a;
            terrain_sq[k] += m * b * b;
            cross[k] += a * b;
        };
        let mut rows = a.chunks_exact(4).zip(b.chunks_exact(4)).zip(mask.chunks_exact(4));
        for ((a, b), m) in &mut rows {
            for k in 0..4 { accumulate(k, a[k], b[k], m[k]); }
        }
        for x in width / 4 * 4..width {
            accumulate(0, a[x], b[x], mask[x]);
        }
    }
    let [n, ss, st, sss, stt, sst] = [count, screen_sum, terrain_sum, screen_sq, terrain_sq, cross]
        .map(|v| v.iter().sum::<f64>());
    if (n as f32) < min_n {
        return None;
    }
    let va = n * sss - ss * ss;
    let vb = n * stt - st * st;
    if va <= 1e-9 || vb <= 1e-9 {
        return None;
    }
    Some(((n * sst - ss * st) / (va * vb).sqrt()) as f32)
}

/// polarity: +1 / -1 forces sign, 0 accepts either sign (absolute value).
fn apply_polarity(r: f32, polarity: i8) -> f32 {
    match polarity {
        1 => r,
        -1 => -r,
        _ => r.abs(),
    }
}

// ---------------------------------------------------------------------------
// World map registration
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct WorldLock {
    source: TerrainSource,
    pub route_idx: usize,
    /// Template width / screen width
    pub f: f32,
    /// Template top-left as a fraction of screen width / height
    pub ox: f32,
    pub oy: f32,
    pub score: f32,
    pub signed: f32,
}

impl WorldLock {
    /// Rect of the route map in normalized client-window coordinates.
    pub fn rect(&self, screen_aspect: f32) -> (f32, f32, f32, f32) {
        let t = &templates()[self.route_idx];
        let width = self.f;
        // template height / screen height = (f * sw / aspect_t) / sh = f * screen_aspect / aspect_t
        let height = self.f * screen_aspect / t.aspect.max(0.1);
        (self.ox, self.oy, width, height)
    }
}

impl WorldLock {
    /// Adjacent D4Guides context tiles can cover the same ground outside
    /// their own route bounds. Compare both viewport edges on each axis in
    /// Sanctuary space, with the resolution of the fine registration grid.
    fn same_guide_view(&self, other: &Self, grid: &Grid) -> bool {
        if self.source != TerrainSource::Luminance || other.source != self.source
            || self.signed.signum() != other.signed.signum() || other.score < WORLD_ACCEPT {
            return false;
        }
        let footprint = |p: &Self| {
            let [u,v,bw,bh] = templates()[p.route_idx].bounds;
            let (x,y,w,h) = p.rect(grid.w as f32 / grid.h as f32);
            let (sx,sy) = (bw/w,bh/h);
            [(u-x*sx,sx),(v-y*sy,sy)]
        };
        footprint(self).into_iter().zip(footprint(other)).zip([grid.w,grid.h])
            .all(|(((a,sa),(b,sb)),cells)| {
                let tolerance = 1.5 * sa.min(sb) / cells as f32;
                (a-b).abs().max((a+sa-b-sb).abs()) <= tolerance
            })
    }

    pub fn player_in_sanctuary(&self, marker: (f32, f32), aspect: f32) -> Option<(f32, f32)> {
        let (x,y,w,h) = self.rect(aspect);
        let (u,v) = ((marker.0-x)/w, (marker.1-y)/h);
        // Allow a little context around a route: the HUD can straddle its edge.
        if !(-0.15..=1.15).contains(&u) || !(-0.15..=1.15).contains(&v) { return None; }
        let [left,top,width,height] = templates()[self.route_idx].bounds;
        Some((left+u*width, top+v*height))
    }
}

const COARSE_W: usize = 48;
const FINE_W: usize = 128;

fn world_scales() -> Vec<f32> {
    // Route map width from 0.38x to 2.6x the screen width (log spaced)
    let (lo, hi, n) = (0.38f32, 2.6f32, 15usize);
    (0..n)
        .map(|i| lo * (hi / lo).powf(i as f32 / (n - 1) as f32))
        .collect()
}

fn plane_scales(source: TerrainSource) -> Vec<f32> {
    let mut levels = world_scales();
    // Luminance peaks can fall between two adjacent contrast scales.
    if source == TerrainSource::Luminance {
        let intermediate: Vec<_> = levels.windows(2).map(|p| (p[0] * p[1]).sqrt()).collect();
        levels.extend(intermediate);
    }
    levels
}

fn world_peak(
    screen: &Grid,
    terrain: &Grid,
    xs: (i32, i32),
    ys: (i32, i32),
    step: usize,
    min_n: f32,
    polarity: i8,
) -> Option<(f32, f32, i32, i32)> {
    #[cfg(target_arch = "x86_64")]
    let accelerated = correlation::available();
    #[cfg(not(target_arch = "x86_64"))]
    let accelerated = false;
    let mut peaks = [(f32::NEG_INFINITY, 0, 0); 4];
    let sparse = screen.w.min(terrain.w) * screen.h.min(terrain.h) >= 640;
    let limit = if accelerated && sparse { 4 } else { 1 };
    for y in (ys.0..=ys.1).step_by(step) {
        for x in (xs.0..=xs.1).step_by(step) {
            #[cfg(target_arch = "x86_64")]
            let r = if accelerated {
                correlation::estimate(screen, terrain, x, y, min_n, sparse)
            } else {
                zncc_at(screen, terrain, x, y, min_n)
            };
            #[cfg(not(target_arch = "x86_64"))]
            let r = zncc_at(screen, terrain, x, y, min_n);
            let Some(r) = r else { continue };
            let score = apply_polarity(r, polarity);
            if score > peaks[limit - 1].0 {
                let mut j = limit - 1;
                while j > 0 && score > peaks[j - 1].0 {
                    peaks[j] = peaks[j - 1];
                    j -= 1;
                }
                peaks[j] = (score, x, y);
            }
        }
    }
    let mut best = None;
    for &(score, x, y) in &peaks[..limit] {
        if !score.is_finite() {
            break;
        }
        if let Some(r) = zncc_at(screen, terrain, x, y, min_n) {
            let score = apply_polarity(r, polarity);
            if best.is_none_or(|(s, _, _, _)| score > s) {
                best = Some((score, r, x, y));
            }
        }
    }
    best
}

fn best_world_for_route(
    screen_hp: &Grid,
    valid: f32,
    route_idx: usize,
    scales: &[f32],
    hp_r: usize,
    source: TerrainSource,
    polarity: i8,
    cancel: &AtomicBool,
) -> Option<WorldLock> {
    let t = &templates()[route_idx];
    let sw = screen_hp.w as f32;
    let sh = screen_hp.h as f32;
    let mut best: Option<WorldLock> = None;
    for &f in scales {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let tw = (f * sw).round() as usize;
        let th = ((tw as f32) / t.aspect.max(0.1)).round() as usize;
        if tw < 8 || th < 6 {
            continue;
        }
        let tg = high_pass(&resize_terrain(t, tw, th, source), hp_r);
        let min_n = 0.5 * valid.min((tw * th) as f32);
        let step = if tw * th > 2400 { 2 } else { 1 };
        let mw = (0.3 * (tw as f32).min(sw)) as i32;
        let mh = (0.3 * (th as f32).min(sh)) as i32;
        let xs = (-(tw as i32) + mw, screen_hp.w as i32 - mw);
        let ys = (-(th as i32) + mh, screen_hp.h as i32 - mh);
        if let Some((score, signed, x, y)) = world_peak(screen_hp, &tg, xs, ys, step, min_n, polarity) {
            if best.as_ref().is_none_or(|b| score > b.score) {
                best = Some(WorldLock {
                    source,
                    route_idx,
                    f,
                    ox: x as f32 / sw,
                    oy: y as f32 / sh,
                    score,
                    signed,
                });
            }
        }
    }
    best
}

fn fine_world_grid(screen_img: &RgbaImage) -> Grid {
    let aspect = screen_img.width() as f32 / screen_img.height() as f32;
    let s = image_to_grid(screen_img, FINE_W.max((80.0 * aspect).round() as usize), None);
    high_pass(&s, 5)
}

/// Local search around an existing lock at fine resolution.
fn refine_world(shp: &Grid, lock: &WorldLock, scale_span: f32, scale_steps: usize, radius: i32, polarity: i8, cancel: &AtomicBool) -> Option<WorldLock> {
    let valid = shp.valid_count();
    let t = &templates()[lock.route_idx];
    let sw = shp.w as f32;
    let sh = shp.h as f32;
    let mut best: Option<WorldLock> = None;
    for k in 0..scale_steps {
        if cancel.load(Ordering::Relaxed) { return None; }
        let fr = if scale_steps <= 1 {
            1.0
        } else {
            1.0 - scale_span + 2.0 * scale_span * (k as f32 / (scale_steps - 1) as f32)
        };
        let f = lock.f * fr;
        let tw = (f * sw).round() as usize;
        let th = ((tw as f32) / t.aspect.max(0.1)).round() as usize;
        if tw < 8 || th < 6 {
            continue;
        }
        let context = (lock.source == TerrainSource::Luminance && lock.f > 1.5)
            .then(|| minimap_context(lock.route_idx)).flatten();
        let (width, height, data, pad_x, pad_y) = if let Some(c) = context {
            let px = (HUD_MARGIN as f32 * tw as f32 / t.w as f32).round() as usize;
            let py = (HUD_MARGIN as f32 * th as f32 / t.h as f32).round() as usize;
            (c.w,c.h,c.v.as_slice(),px,py)
        } else {
            (t.w,t.h,t.samples(lock.source),0,0)
        };
        let min_n = 0.5 * valid.min((tw * th) as f32);
        // keep the template centre fixed while the scale changes
        let cx = (lock.ox + lock.f * 0.5) * sw;
        let cy_frac_h = lock.oy * sh + (lock.f * sw / t.aspect.max(0.1)) * 0.5;
        let base_ox = (cx - tw as f32 * 0.5).round() as i32;
        let base_oy = (cy_frac_h - th as f32 * 0.5).round() as i32;
        // At high zoom, a full context can be several thousand cells wide.
        // Sample the union of the search windows plus the high-pass filter's
        // halo, in the exact coordinate system of the full scaled reference.
        let visible = |origin: i32, screen: usize, full: usize| {
            let start = (-origin-radius-5).clamp(0,full as i32) as usize;
            let end = (screen as i32-origin+radius+5).clamp(0,full as i32) as usize;
            start..end
        };
        let (fw,fh) = (tw+2*pad_x, th+2*pad_y);
        let xs = visible(base_ox-pad_x as i32,shp.w,fw);
        let ys = visible(base_oy-pad_y as i32,shp.h,fh);
        if xs.is_empty() || ys.is_empty() { continue; }
        let (offset_x,offset_y) = (xs.start as i32-pad_x as i32,ys.start as i32-pad_y as i32);
        let tg = high_pass(&resample_window(width,height,data,fw,fh,xs,ys),5);
        let x = base_ox + offset_x;
        let y = base_oy + offset_y;
        if let Some((score, signed, ox, oy)) = world_peak(shp, &tg,
            (x-radius,x+radius), (y-radius,y+radius), 1, min_n, polarity) {
            if best.as_ref().is_none_or(|b| score > b.score) {
                best = Some(WorldLock { source: lock.source, route_idx: lock.route_idx, f,
                    ox: (ox-offset_x) as f32/sw, oy: (oy-offset_y) as f32/sh, score, signed });
            }
        }
    }
    best
}

/// Overlapping route maps can both correlate strongly on shared terrain.
/// Discount candidates supported by only a fragment of the available view.
fn score_world_coverage(mut lock: WorldLock, screen: &Grid) -> WorldLock {
    let (x, y, width, height) = lock.rect(screen.w as f32 / screen.h as f32);
    let visible_width = ((x + width).min(1.0) - x.max(0.0)).max(0.0);
    let visible_height = ((y + height).min(1.0) - y.max(0.0)).max(0.0);
    // Normalize each axis so fully visible small routes and zoomed-in
    // templates spanning the screen can both receive full credit.
    let coverage = visible_width * visible_height / (width.min(1.0) * height.min(1.0));
    lock.score *= 0.8 + 0.2 * coverage.clamp(0.0, 1.0);
    lock
}

pub struct WorldSearchResult {
    pub best: WorldLock,
    /// Best score among *other* routes (ambiguity check)
    pub runner_up: f32,
}

// Bound CPU fan-out while the game and the capture loop share the machine.
// Collect results in input order so scores tied across threads remain deterministic.
fn world_jobs<T: Sync, R: Send>(items: &[T], cancel: &AtomicBool,
    work: impl Fn(&T) -> Option<R> + Sync) -> Vec<R> {
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get().div_ceil(2).min(8)).min(items.len());
    let threads = if crate::resources::light() { threads.min(2) } else { threads };
    if threads <= 1 {
        return items.iter().take_while(|_| !cancel.load(Ordering::Relaxed)).filter_map(work).collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let run = || {
            let mut out = Vec::new();
            while !cancel.load(Ordering::Relaxed) {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(item) = items.get(i) else { break };
                if let Some(r) = work(item) { out.push((i,r)); }
            }
            out
        };
        let jobs: Vec<_> = (1..threads).map(|_| scope.spawn(run)).collect();
        let mut out = run();
        for job in jobs { out.extend(job.join().expect("terrain search worker")); }
        out.sort_unstable_by_key(|(i,_)| *i);
        out.into_iter().map(|(_,r)| r).collect()
    })
}

// A recent HUD fix narrows only the first indexed lookup. Require strong
// screen evidence before skipping the multi-region comparison.
pub(crate) fn world_from_hud(frame: &RgbaImage, route: usize, cancel: &AtomicBool) -> Option<WorldSearchResult> {
    if cancel.load(Ordering::Relaxed) || templates()[route].id == OVERVIEW_ID { return None; }
    terrain_index::locate(frame, &fine_world_grid(frame), &[route], 0, cancel)
        .filter(|r| r.best.score >= 0.70 && r.best.score - r.runner_up >= 0.10)
}

/// Exhaustive multi-scale search over the candidate routes, then fine refinement.
pub fn search_world(screen_img: &RgbaImage, candidates: &[usize], polarity: i8) -> Option<WorldSearchResult> {
    search_world_cancellable(screen_img, candidates, polarity, &AtomicBool::new(false))
}

pub(crate) fn search_world_cancellable(screen_img: &RgbaImage, candidates: &[usize], polarity: i8, cancel: &AtomicBool) -> Option<WorldSearchResult> {
    if cancel.load(Ordering::Relaxed) { return None; }
    let (width, height) = screen_img.dimensions();
    if width as f32 > 2.0 * height as f32 {
        // Side panels, sea and unrelated regions can dominate a coarse fit on
        // ultrawide monitors. Start with the map around the centre of the view.
        let tile_width = (height as f32 * 1.6).round() as u32;
        let left = (width - tile_width) / 2;
        let tile = image::imageops::crop_imm(screen_img, left, 0, tile_width, height).to_image();
        if let Some(mut result) = search_world_view(&tile, candidates, polarity, cancel, &mut Vec::new()) {
            if result.best.score >= WORLD_ACCEPT && result.best.score - result.runner_up >= WORLD_MARGIN {
                let fraction = tile_width as f32 / width as f32;
                result.best.ox = left as f32 / width as f32 + result.best.ox * fraction;
                result.best.f *= fraction;
                return Some(result);
            }
        }
    }
    let mut scale_peaks = Vec::new();
    let normal = search_world_view(screen_img, candidates, polarity, cancel, &mut scale_peaks);
    if cancel.load(Ordering::Relaxed) { return None; }
    if normal.as_ref().is_some_and(|r| r.best.score >= WORLD_ACCEPT && r.best.score - r.runner_up >= WORLD_MARGIN) {
        return normal;
    }
    // At high zoom, the visible terrain is a patch inside the route template.
    // Seed registration from the unobstructed centre, then verify the pose
    // against the entire screenshot before it can be published to the HUD.
    let left = width / 8;
    let top = height / 5;
    let patch = image::imageops::crop_imm(screen_img, left, top, width - 2*left, height - 2*top).to_image();
    let routes: Vec<_> = candidates.iter().copied().filter(|&i| templates()[i].id != OVERVIEW_ID).collect();
    // The regional templates share a width. Each requested patch scale
    // can be sampled and filtered once for all references of that width.
    let mut patches = HashMap::new();
    for &i in &routes {
        let tw = templates()[i].w;
        if patches.contains_key(&tw) { continue; }
        let mut scales = Vec::new();
        for scale in 0..15 {
            if cancel.load(Ordering::Relaxed) { return None; }
            let zoom = 1.8 * 1.12_f32.powi(scale);
            let pw = (patch.width() as f32 / width as f32 * tw as f32 / zoom).round() as usize;
            let grid = image_to_grid(&patch, pw, None);
            let radius = (pw/10).max(2);
            let hp = high_pass(&grid,radius);
            if hp.valid_count() >= (hp.w*hp.h) as f32 * 0.45 {
                scales.push((grid,hp,radius));
            }
        }
        patches.insert(tw,scales);
    }
    let mut seeds = world_jobs(&routes,cancel,|&i| {
        let t = &templates()[i];
        let mut best: Option<WorldLock> = None;
        for (grid,g,radius) in &patches[&t.w] {
            if cancel.load(Ordering::Relaxed) { return None; }
            let (pw,radius) = (grid.w,*radius);
            let found = with_template_hp(i, radius, TerrainSource::TrailContrast, |reference| {
                slide_patch(reference, g, (0,t.w as i32), (0,t.h as i32), 2, polarity)
            });
            let guide = minimap_context(i).and_then(|c|
                slide_patch(c,grid,(0,c.w as i32),(0,c.h as i32),2,polarity))
                .map(|(s,r,x,y)| (s,r,x-HUD_MARGIN,y-HUD_MARGIN,TerrainSource::Luminance));
            let found = found.map(|(s,r,x,y)| (s,r,x,y,TerrainSource::TrailContrast))
                .into_iter().chain(guide).max_by(|a,b| a.0.total_cmp(&b.0));
            if let Some((score,signed,x,y,source)) = found {
                if best.as_ref().is_none_or(|prev| score > prev.score) {
                    let f = patch.width() as f32 * t.w as f32 / (width as f32 * pw as f32);
                    let map_height = f * width as f32 / height as f32 / t.aspect;
                    best = Some(WorldLock {
                        source, route_idx: i, f, score, signed,
                        ox: left as f32 / width as f32 - x as f32 / t.w as f32 * f,
                        oy: top as f32 / height as f32 - y as f32 / t.h as f32 * map_height,
                    });
                }
            }
        }
        best
    });
    if cancel.load(Ordering::Relaxed) { return None; }
    seeds.sort_by(|a,b| b.score.total_cmp(&a.score));
    let fine = fine_world_grid(screen_img);
    let mut poses = Vec::new();
    for lock in seeds.into_iter().take(4) {
        if let Some(pose) = refine_world(&fine, &lock, 0.08, 9, 5, polarity, cancel) {
            poses.push(score_world_coverage(pose, &fine));
        }
    }
    if cancel.load(Ordering::Relaxed) { return None; }
    if let Some(r) = normal.as_ref() { poses.push(r.best.clone()); }
    let rank = |poses: &mut [WorldLock]| {
        poses.sort_by(|a,b| b.score.total_cmp(&a.score));
        let best = poses.first()?.clone();
        let runner_up = poses.iter().find(|p| p.route_idx != best.route_idx && !best.same_guide_view(p, &fine))
            .map_or(0.0, |p| p.score).max(normal.as_ref().map_or(0.0, |r| r.runner_up));
        Some(WorldSearchResult { best, runner_up })
    };
    let result = rank(&mut poses);
    if result.as_ref().is_some_and(|r| r.best.score >= WORLD_ACCEPT && r.best.score-r.runner_up >= WORLD_MARGIN) {
        return result;
    }
    // Neighbouring context tiles can see the same shoreline at slightly
    // different sampled zoom levels. Resolve close, credible poses at a
    // finer zoom interval before comparing their Sanctuary footprints.
    if let Some(r) = result.as_ref().filter(|r| r.best.score >= WORLD_ACCEPT && r.runner_up >= WORLD_ACCEPT) {
        for pose in poses.iter_mut().take_while(|p| p.score >= r.best.score - WORLD_MARGIN) {
            if let Some(refined) = refine_world(&fine, pose, 0.016, 9, 3, polarity, cancel) {
                let refined = score_world_coverage(refined, &fine);
                if refined.score >= pose.score { *pose = refined; }
            }
        }
        if cancel.load(Ordering::Relaxed) { return None; }
        let precise = rank(&mut poses);
        if precise.as_ref().is_some_and(|r| r.best.score - r.runner_up >= WORLD_MARGIN) {
            return precise;
        }
    }
    // A small coastline fragment can outrank the correct route at coarse
    // resolution. Revisit each scale band's strongest alignment only after
    // both the ordinary and the high-zoom searches have been inconclusive.
    poses.extend(world_jobs(&scale_peaks, cancel, |lock|
        refine_world(&fine, lock, 0.09, 11, 5, polarity, cancel).map(|p| score_world_coverage(p, &fine))));
    if cancel.load(Ordering::Relaxed) { return None; }
    rank(&mut poses)
}

pub const WORLD_ACCEPT: f32 = 0.42;
pub const WORLD_MARGIN: f32 = 0.035;

fn search_world_view(
    screen_img: &RgbaImage,
    candidates: &[usize],
    polarity: i8,
    cancel: &AtomicBool,
    scale_peaks: &mut Vec<WorldLock>,
) -> Option<WorldSearchResult> {
    let aspect = screen_img.width() as f32 / screen_img.height() as f32;
    let s = image_to_grid(screen_img, COARSE_W.max((30.0 * aspect).round() as usize), None);
    let coarse = high_pass(&s, 2);
    if coarse.valid_count() < (coarse.w * coarse.h) as f32 * 0.25 {
        return None;
    }
    if cancel.load(Ordering::Relaxed) || candidates.is_empty() { return None; }
    let fine = fine_world_grid(screen_img);
    if let Some(result) = terrain_index::locate(screen_img, &fine, candidates, polarity, cancel) {
        return Some(result);
    }
    let viewport = viewport_candidates(&coarse, aspect, candidates, polarity, cancel);
    if let Some(result) = match_viewport(&fine, &viewport, polarity, cancel) {
        return Some(result);
    }
    let search = |source, peaks: &mut Vec<WorldLock>| {
        search_world_plane(
            &coarse, &fine, aspect, candidates, polarity, source, cancel, peaks, &viewport,
        )
    };
    let contrast = search(TerrainSource::TrailContrast, scale_peaks);
    if contrast
        .as_ref()
        .is_some_and(|r| r.best.score >= 0.60 && r.best.score - r.runner_up >= WORLD_MARGIN)
    {
        return contrast;
    }
    let guide = search(TerrainSource::Luminance, scale_peaks);
    match (contrast, guide) {
        (Some(a), Some(b)) => {
            let (mut winner, other) = if a.best.score >= b.best.score {
                (a, b)
            } else {
                (b, a)
            };
            let rival = if winner.best.route_idx == other.best.route_idx {
                other.runner_up
            } else {
                other.best.score
            };
            winner.runner_up = winner.runner_up.max(rival);
            Some(winner)
        }
        (a, b) => a.or(b),
    }
}

// At ordinary zoom, the visible map often occupies most of the client.
// Check every route at these scales first. Require a strong, distinct match
// across the full frame before skipping the wider search.
const VIEWPORT_SCALES: std::ops::RangeInclusive<f32> = 0.65..=1.55;

fn viewport_candidates(
    coarse: &Grid,
    aspect: f32,
    candidates: &[usize],
    polarity: i8,
    cancel: &AtomicBool,
) -> Vec<WorldLock> {
    let scales: Vec<_> = plane_scales(TerrainSource::Luminance)
        .into_iter()
        .filter(|f| VIEWPORT_SCALES.contains(f))
        .map(|scale| scale * (1.6 / aspect).min(1.0))
        .collect();
    let valid = coarse.valid_count();
    let mut coarse_poses = world_jobs(candidates, cancel, |&route| {
        best_world_for_route(
            coarse,
            valid,
            route,
            &scales,
            2,
            TerrainSource::Luminance,
            polarity,
            cancel,
        )
    });
    coarse_poses.sort_by(|a, b| b.score.total_cmp(&a.score));
    coarse_poses
}

fn match_viewport(
    fine: &Grid,
    poses: &[WorldLock],
    polarity: i8,
    cancel: &AtomicBool,
) -> Option<WorldSearchResult> {
    let mut verified = world_jobs(&poses[..poses.len().min(4)], cancel, |lock| {
        refine_world(fine, lock, 0.09, 11, 6, polarity, cancel).map(|p| score_world_coverage(p, fine))
    });
    verified.sort_by(|a, b| b.score.total_cmp(&a.score));
    let runner_up = verified.get(1).map_or(0., |p| p.score);
    let best = verified.into_iter().next()?;
    if best.score >= 0.80 && best.score - runner_up >= 0.10 && !cancel.load(Ordering::Relaxed) {
        Some(WorldSearchResult { best, runner_up })
    } else {
        None
    }
}

fn search_world_plane(
    shp: &Grid,
    fine: &Grid,
    aspect: f32,
    candidates: &[usize],
    polarity: i8,
    source: TerrainSource,
    cancel: &AtomicBool,
    scale_peaks: &mut Vec<WorldLock>,
    viewport: &[WorldLock],
) -> Option<WorldSearchResult> {
    if candidates.is_empty() || cancel.load(Ordering::Relaxed) {
        return None;
    }
    let valid = shp.valid_count();
    let levels = plane_scales(source);
    let factor = (1.6 / aspect).min(1.0);
    let scales: Vec<_> = levels.iter().map(|scale| scale * factor).collect();
    // Only the overview needs the individual viewport peaks again. Regional
    // searches can merge their best viewport fit with the outer scales.
    let outer_scales: Vec<_> = levels
        .into_iter()
        .filter(|level| !VIEWPORT_SCALES.contains(level))
        .map(|level| level * factor)
        .collect();
    let mut tasks = Vec::new();
    for &ri in candidates {
        let overview = templates()[ri].id == OVERVIEW_ID;
        let levels = if !overview && source == TerrainSource::Luminance {
            &outer_scales
        } else {
            &scales
        };
        tasks.extend(levels.chunks(if overview { 1 } else { 5 }).map(|band| (ri, band)));
    }
    let mut poses = world_jobs(&tasks, cancel, |&(ri, band)| {
        let lock = best_world_for_route(shp, valid, ri, band, 2, source, polarity, cancel)?;
        if templates()[ri].id == OVERVIEW_ID {
            refine_world(fine, &lock, 0.09, 11, 5, polarity, cancel)
        } else {
            Some(lock)
        }
    });
    let regional = |p: &&WorldLock| templates()[p.route_idx].id != OVERVIEW_ID;
    if source == TerrainSource::TrailContrast {
        scale_peaks.extend(poses.iter().filter(regional).cloned());
    } else {
        poses.extend(viewport.iter().filter(regional).cloned());
    }
    let mut sorted: Vec<_> = candidates
        .iter()
        .filter_map(|&ri| {
            poses
                .iter()
                .filter(|p| p.route_idx == ri)
                .max_by(|a, b| a.score.total_cmp(&b.score))
                .cloned()
        })
        .collect();
    sorted.sort_by(|a, b| b.score.total_cmp(&a.score));
    let leader = sorted.first().map_or(0., |p| p.score);
    let count = 2 + sorted
        .iter()
        .skip(2)
        .take(2)
        .take_while(|lock| leader - lock.score <= WORLD_MARGIN)
        .count();
    let overview = sorted
        .iter()
        .skip(count)
        .find(|lock| templates()[lock.route_idx].id == OVERVIEW_ID);
    let finalists: Vec<_> = sorted.iter().take(count).chain(overview).collect();
    let mut refined = world_jobs(&finalists, cancel, |lock| {
        refine_world(fine, lock, 0.09, 11, 6, polarity, cancel)
            .map(|pose| score_world_coverage(pose, fine))
    });
    refined.sort_by(|a, b| b.score.total_cmp(&a.score));
    let runner_up = refined.get(1).map_or(0.0, |lock| lock.score);
    Some(WorldSearchResult {
        best: refined.into_iter().next()?,
        runner_up,
    })
}

// Cache only verified positions. Re-sample live pixels on every lookup and
// periodically force a full registration even when the samples are identical.
struct VerifiedView {
    frame: (u32, u32),
    sample: [u32; 80 * 48],
    pose: WorldLock,
    time: std::time::Instant,
}

impl VerifiedView {
    fn pixels(img: &RgbaImage) -> [u32; 80 * 48] {
        std::array::from_fn(|i| {
            let x = (i % 80 * 2 + 1) as u32 * img.width() / 160;
            let y = (i / 80 * 2 + 1) as u32 * img.height() / 96;
            u32::from_le_bytes(img.get_pixel(x, y).0)
        })
    }
}

thread_local! {
    static LAST_VIEW: std::cell::RefCell<Option<Box<VerifiedView>>> = const { std::cell::RefCell::new(None) };
}

pub fn track_world(screen_img: &RgbaImage, lock: &WorldLock, polarity: i8) -> Option<WorldLock> {
    track_predicted(screen_img, lock, polarity, None)
}

pub(crate) fn track_predicted(
    screen_img: &RgbaImage,
    lock: &WorldLock,
    polarity: i8,
    velocity: Option<(f32, f32)>,
) -> Option<WorldLock> {
    if screen_img.width() == 0 || screen_img.height() == 0 {
        return None;
    }
    let sample = VerifiedView::pixels(screen_img);
    let cached = LAST_VIEW.with_borrow(|last| {
        let entry = last.as_ref()?;
        let p = &entry.pose;
        (entry.frame == screen_img.dimensions()
            && p.route_idx == lock.route_idx
            && p.source == lock.source
            && (p.ox, p.oy, p.f) == (lock.ox, lock.oy, lock.f)
            && apply_polarity(p.signed, polarity) >= WORLD_ACCEPT
            && entry.time.elapsed() < std::time::Duration::from_millis(250)
            && entry.sample == sample)
            .then(|| p.clone())
    });
    if cached.is_some() {
        return cached;
    }
    let pose = track_live(screen_img, lock, polarity, velocity)?;
    if pose.score >= WORLD_ACCEPT {
        LAST_VIEW.with_borrow_mut(|last| {
            let entry = VerifiedView {
                frame: screen_img.dimensions(),
                sample,
                pose: pose.clone(),
                time: std::time::Instant::now(),
            };
            if let Some(previous) = last {
                **previous = entry;
            } else {
                *last = Some(Box::new(entry));
            }
        });
    }
    Some(pose)
}

/// Track small motions locally; a wheel step can scale around any point in the viewport.
fn track_live(
    screen_img: &RgbaImage,
    lock: &WorldLock,
    polarity: i8,
    velocity: Option<(f32, f32)>,
) -> Option<WorldLock> {
    let fine = fine_world_grid(screen_img);
    let cancel = AtomicBool::new(false);
    // Recheck the existing transform before searching neighbouring scales.
    // A strong, stationary fit needs no pan or zoom sweep.
    if let Some(pose) = refine_world(&fine, lock, 0., 1, 0, polarity, &cancel)
        .filter(|p| p.score >= 0.88 && p.score >= lock.score * 0.99)
    {
        return Some(pose);
    }
    if let Some((dx, dy)) = velocity {
        let predicted = WorldLock {
            ox: lock.ox + dx,
            oy: lock.oy + dy,
            ..lock.clone()
        };
        if let Some(pose) = refine_world(&fine, &predicted, 0., 1, 2, polarity, &cancel)
            .filter(|p| p.score >= 0.80 && p.score >= lock.score * 0.95)
        {
            return Some(pose);
        }
    }
    let local = refine_world(&fine, lock, 0.035, 5, 5, polarity, &cancel);
    if local.as_ref().is_some_and(|p| {
        p.score >= WORLD_ACCEPT.max(lock.score * 0.8) && (p.f / lock.f - 1.0).abs() < 0.032
    }) {
        return local;
    }
    let coarse = high_pass(&image_to_grid(screen_img, COARSE_W, None), 5);
    if !coarse.v.iter().any(|v| v.abs() > 2.0) {
        return local;
    }
    let mut best = local;
    // Check ordinary wheel steps first. A large jump only pays for the outer scales.
    for (first, last) in [(0i32, 4i32), (5, 9)] {
        let seed = (-last..=last).filter(|step| step.abs() >= first).filter_map(|step| {
            let ratio = 2.0_f32.powf(step as f32 / 8.0);
            let seed = WorldLock {
                f: lock.f * ratio,
                ox: 0.5 + (lock.ox - 0.5) * ratio,
                oy: 0.5 + (lock.oy - 0.5) * ratio,
                ..lock.clone()
            };
            // A pivot at the viewport edge can shift its centre by half the zoom delta.
            let radius = (0.5 * (ratio - 1.0).abs() * coarse.w.max(coarse.h) as f32).ceil() as i32 + 2;
            refine_world(&coarse, &seed, 0.0, 1, radius, polarity, &cancel)
        }).max_by(|a, b| a.score.total_cmp(&b.score));
        let zoom = seed.and_then(|s| refine_world(&fine, &s, 0.055, 9, 6, polarity, &cancel))
            .filter(|p| p.score >= WORLD_ACCEPT);
        best = best.into_iter().chain(zoom).max_by(|a, b| a.score.total_cmp(&b.score));
        if best.as_ref().is_some_and(|p| p.score >= 0.65) {
            break;
        }
    }
    best
}

// ---------------------------------------------------------------------------
// Minimap registration
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct MiniLock {
    source: TerrainSource,
    pub route_idx: usize,
    /// Minimap width as a fraction of the route template width
    pub span_x: f32,
    /// Player (= minimap centre) in normalized route-map coordinates
    pub cx: f32,
    pub cy: f32,
    pub score: f32,
    pub signed: f32,
}

impl MiniLock {
    pub fn span_y(&self) -> f32 {
        let t = &templates()[self.route_idx];
        // Minimap is square in pixels: covers span_x*W cells horizontally = same cell count vertically
        self.span_x * t.w as f32 / t.h as f32
    }
    /// Express the same player and square HUD footprint in another route's coordinates.
    pub fn view_on_route(&self, target: usize) -> (f32, f32, f32, f32) {
        if target == self.route_idx {
            return (self.cx, self.cy, self.span_x, self.span_y());
        }
        let [x, y, w, h] = templates()[self.route_idx].bounds;
        let [tx, ty, tw, th] = templates()[target].bounds;
        ((x - tx + self.cx * w) / tw, (y - ty + self.cy * h) / th,
            self.span_x * w / tw, self.span_y() * h / th)
    }
    /// Minimap width expressed as a fraction of the whole Sanctuary width (shared across routes)
    pub fn sanctuary_span(&self) -> f32 {
        self.span_x * templates()[self.route_idx].sanctuary_width
    }
}

/// Build a circular-weighted patch (pw x pw) from the minimap capture.
fn minimap_patch(mm_img: &RgbaImage, pw: usize) -> Grid {
    masked_patch(mm_img, pw, 0.10)
}

fn masked_patch(mm_img: &RgbaImage, pw: usize, inner: f32) -> Grid {
    let mut g = image_to_grid(mm_img, pw, Some(pw));
    let c = pw as f32 * 0.5;
    let r_out = pw as f32 * 0.44;
    let r_in = (pw as f32 * inner).max(1.5);
    for y in 0..pw {
        for x in 0..pw {
            let d2 = (x as f32 + 0.5 - c).powi(2) + (y as f32 + 0.5 - c).powi(2);
            if d2 > r_out * r_out || d2 < r_in * r_in {
                g.m[y * pw + x] = 0.0;
            }
        }
    }
    g
}

struct TemplateHpCache {
    cache: HashMap<(usize, usize, TerrainSource), Arc<Grid>>,
    recent: std::collections::VecDeque<(usize, usize, TerrainSource)>,
}

impl TemplateHpCache {
    fn get(&mut self, route_idx: usize, r: usize, source: TerrainSource) -> Arc<Grid> {
        let key = (route_idx, r, source);
        if crate::resources::light() {
            // Cache only the active working set. A lookup in another thread
            // holds its own Arc and survives eviction.
            if self.cache.len() > self.recent.len() {
                self.cache.clear();
                self.recent.clear();
            }
            self.recent.retain(|item| *item != key);
            self.recent.push_back(key);
            if self.recent.len() > 24 {
                if let Some(old) = self.recent.pop_front() {self.cache.remove(&old);}
            }
        }
        self.cache.entry(key).or_insert_with(|| {
            let t = &templates()[route_idx];
            Arc::new(high_pass(
                &Grid {
                    w: t.w,
                    h: t.h,
                    v: t.samples(source).to_vec(),
                    m: vec![1.0; t.w * t.h],
                },
                r,
            ))
        }).clone()
    }
}

static HP_CACHE: OnceLock<std::sync::Mutex<TemplateHpCache>> = OnceLock::new();

fn with_template_hp<R>(route_idx: usize, r: usize, source: TerrainSource, f: impl FnOnce(&Grid) -> R) -> R {
    let m = HP_CACHE.get_or_init(|| {
        std::sync::Mutex::new(TemplateHpCache {
            cache: HashMap::new(),
            recent: Default::default(),
        })
    });
    let mut guard = m.lock().unwrap_or_else(|e| e.into_inner());
    let g = guard.get(route_idx, r, source);
    drop(guard);
    f(&g)
}

/// Slide a patch inside a template (patch fully inside). Returns (score, signed, ox, oy).
fn slide_patch(t_hp: &Grid, patch_hp: &Grid, x_range: (i32, i32), y_range: (i32, i32), step: i32, polarity: i8) -> Option<(f32, f32, i32, i32)> {
    // image_to_grid and minimap_patch produce binary masks. Store only
    // unmasked samples, retaining their original row-major order.
    let mut samples = Vec::new();
    let (mut sum, mut squares) = (0.0, 0.0);
    for (i, &mask) in patch_hp.m.iter().enumerate() {
        if mask == 0.0 { continue; }
        debug_assert_eq!(mask, 1.0);
        let v = f64::from(patch_hp.v[i]);
        samples.push((i / patch_hp.w * t_hp.w + i % patch_hp.w, v));
        sum += v;
        squares += v*v;
    }
    let n = samples.len() as f64;
    let variance = n*squares - sum*sum;
    if n < (patch_hp.w * patch_hp.h) as f64 * 0.3 || variance <= 1e-9 {
        return None;
    }
    // Keep adjacent hypotheses in independent accumulators. Processing four
    // at once lets the compiler vectorize without reassociating a dot product.
    fn moments<const LANES: usize, const STEP: usize>(terrain: &[f32], samples: &[(usize, f64)])
        -> ([f64; LANES], [f64; LANES], [f64; LANES]) {
        let (mut totals, mut squares, mut crosses) = ([0.; LANES], [0.; LANES], [0.; LANES]);
        for &(offset, patch) in samples {
            let cells = &terrain[offset..=offset+(LANES-1)*STEP];
            for i in 0..LANES {
                let v = f64::from(cells[i*STEP]);
                totals[i] += v;
                squares[i] += v*v;
                crosses[i] += patch*v;
            }
        }
        (totals, squares, crosses)
    }
    let mut best: Option<(f32, f32, i32, i32)> = None;
    let x_end = x_range.1.min(t_hp.w as i32 - patch_hp.w as i32);
    let y_end = y_range.1.min(t_hp.h as i32 - patch_hp.h as i32);
    let mut record = |ox, oy, total: f64, total_sq: f64, cross: f64| {
        let terrain_variance = n * total_sq - total * total;
        if terrain_variance > 1e-9 {
            let r = ((n * cross - sum * total) / (variance * terrain_variance).sqrt()) as f32;
            let sc = apply_polarity(r, polarity);
            if best.is_none_or(|b| sc > b.0) {
                best = Some((sc, r, ox, oy));
            }
        }
    };
    #[cfg(target_arch = "x86_64")]
    if let Some(peaks) = correlation::shortlist(
        t_hp,
        &samples,
        (x_range.0.max(0), x_end),
        (y_range.0.max(0), y_end),
        step,
        polarity,
    ) {
        for (x, y) in peaks {
            let base = y as usize * t_hp.w + x as usize;
            let ([total], [sq], [cross]) = moments::<1, 1>(&t_hp.v[base..], &samples);
            record(x, y, total, sq, cross);
        }
        return best;
    }
    for oy in (y_range.0.max(0)..=y_end).step_by(step as usize) {
        let mut record = |x, total, sq, cross| record(x, oy, total, sq, cross);
        let row = oy as usize * t_hp.w;
        let mut x = x_range.0.max(0);
        while x+3*step <= x_end && (step == 1 || step == 2) {
            let terrain = &t_hp.v[row+x as usize..];
            let (a,b,c) = if step == 1 { moments::<4,1>(terrain,&samples) }
                else { moments::<4,2>(terrain,&samples) };
            for i in 0..4 { record(x+i as i32*step,a[i],b[i],c[i]); }
            x += 4*step;
        }
        while x <= x_end {
            let (a,b,c) = moments::<1,1>(&t_hp.v[row+x as usize..],&samples);
            record(x,a[0],b[0],c[0]);
            x += step;
        }
    }
    best
}

const MINI_SPANS: &[f32] = &[0.05, 0.055, 0.065, 0.08, 0.10, 0.125, 0.155, 0.19, 0.235, 0.29, 0.36];

fn mini_search_route(mm_img: &RgbaImage, route_idx: usize, spans: &[f32], polarity: i8, source: TerrainSource, exclude: Option<&MiniLock>) -> Option<MiniLock> {
    let t = &templates()[route_idx];
    let mut best: Option<MiniLock> = None;
    for &span in spans {
        let pw = (span * t.w as f32).round() as usize;
        if pw < 12 || pw + 2 >= t.h {
            continue;
        }
        let r = (pw / 10).max(2);
        let patch = minimap_patch(mm_img, pw);
        if patch.valid_count() < (pw * pw) as f32 * 0.3 {
            continue;
        }
        let scan = |terrain: &Grid, patch: &Grid, pad: i32| {
            let step = if pw <= 16 { 1 } else { 2 };
            let (w,h) = (t.w as i32,t.h as i32);
            let slide = |(x0,x1): (i32,i32), (y0,y1): (i32,i32)| {
                slide_patch(terrain, patch, (x0+pad,x1+pad), (y0+pad,y1+pad), step, polarity)
                    .map(|(s,r,x,y)| (s,r,x-pad,y-pad))
            };
            // A HUD patch can straddle the crop even with its centre inside.
            let half = pw as i32 / 2;
            let x0 = -half - w*8/100;
            let y0 = -half - h*8/100;
            let x1 = w - half + w*8/100;
            let y1 = h - half + h*8/100;
            if let Some(first) = exclude {
                let x = (first.cx*t.w as f32) as i32 - pw as i32/2;
                let y = (first.cy*t.h as f32) as i32 - pw as i32/2;
                let r = (0.30*first.span_x*t.w as f32).max(6.0) as i32;
                [((x0,x-r),(y0,y1)), ((x+r,x1),(y0,y1)),
                 ((x-r+1,x+r-1),(y0,y-r)), ((x-r+1,x+r-1),(y+r,y1))]
                    .into_iter().filter_map(|(xs,ys)| slide(xs,ys))
                    .max_by(|a,b| a.0.total_cmp(&b.0))
            } else {
                slide((x0,x1),(y0,y1))
            }
        };
        let res = if source == TerrainSource::Luminance && t.id != OVERVIEW_ID {
            minimap_context(route_idx).and_then(|terrain| scan(terrain, &patch, HUD_MARGIN))
        } else {
            let patch = high_pass(&patch, r);
            with_template_hp(route_idx, r, source, |terrain| scan(terrain, &patch, 0))
        };
        if let Some((score, signed, ox, oy)) = res {
            let mut candidate = MiniLock {
                source, route_idx, span_x: span, score, signed,
                cx: (ox as f32 + pw as f32 * 0.5) / t.w as f32,
                cy: (oy as f32 + pw as f32 * 0.5) / t.h as f32,
            };
            // Fine texture can shift the peak between cells of the coarse scan.
            if source == TerrainSource::Luminance {
                if let Some(local) = mini_local(mm_img, &candidate, 2, &[0.97, 1.0, 1.03], polarity) {
                    candidate = local;
                }
            }
            if best.as_ref().is_none_or(|b| candidate.score > b.score) {
                best = Some(candidate);
            }
        }
    }
    best
}

const HUD_MARGIN: i32 = 40;

fn minimap_context(route: usize) -> Option<&'static Grid> {
    static CONTEXT: OnceLock<Vec<Option<Grid>>> = OnceLock::new();
    CONTEXT.get_or_init(|| {
        let atlas = image::load_from_memory(include_bytes!("../resources/d4guides_minimap_context.png"))
            .expect("embedded minimap context").into_luma8();
        let mut rows = atlas.as_raw().as_slice();
        templates().iter().map(|t| {
            if t.id == OVERVIEW_ID { return None; }
            let (w,h) = (t.w + 2*HUD_MARGIN as usize,t.h + 2*HUD_MARGIN as usize);
            assert_eq!(w,atlas.width() as usize);
            let (plane,rest) = rows.split_at(w*h);
            rows = rest;
            Some(Grid { w,h,v:plane.iter().map(|&v| v as f32).collect(),m:vec![1.;w*h] })
        }).collect()
    })[route].as_ref()
}

fn mini_local(mm_img: &RgbaImage, lock: &MiniLock, radius: i32, span_factors: &[f32], polarity: i8) -> Option<MiniLock> {
    let t = &templates()[lock.route_idx];
    let mut best: Option<MiniLock> = None;
    for &sf in span_factors {
        let span = lock.span_x * sf;
        let pw = (span * t.w as f32).round() as usize;
        if pw < 12 || pw + 2 >= t.h {
            continue;
        }
        let r = (pw / 10).max(2);
        let patch = minimap_patch(mm_img, pw);
        let cx = (lock.cx * t.w as f32 - pw as f32 * 0.5).round() as i32;
        let cy = (lock.cy * t.h as f32 - pw as f32 * 0.5).round() as i32;
        let near_edge = cx-radius < 0 || cy-radius < 0 ||
            cx+radius+pw as i32 > t.w as i32 || cy+radius+pw as i32 > t.h as i32;
        let res = if near_edge && lock.source == TerrainSource::Luminance {
            // A HUD centred just outside a route still contains matchable terrain.
            let pad = HUD_MARGIN;
            minimap_context(lock.route_idx).and_then(|context|
                slide_patch(context, &patch, (cx-radius+pad,cx+radius+pad),
                    (cy-radius+pad,cy+radius+pad),1,polarity))
                .map(|(s,r,x,y)| (s,r,x-pad,y-pad))
        } else {
            let patch = high_pass(&patch, r);
            with_template_hp(lock.route_idx, r, lock.source, |thp|
                slide_patch(thp, &patch, (cx-radius,cx+radius), (cy-radius,cy+radius),1,polarity))
        };
        if let Some((sc, signed, ox, oy)) = res {
            if best.as_ref().map(|b| sc > b.score).unwrap_or(true) {
                best = Some(MiniLock {
                    source: lock.source,
                    route_idx: lock.route_idx,
                    span_x: span,
                    cx: (ox as f32 + pw as f32 * 0.5) / t.w as f32,
                    cy: (oy as f32 + pw as f32 * 0.5) / t.h as f32,
                    score: sc,
                    signed,
                });
            }
        }
    }
    best
}

/// Full minimap search. If `sanctuary_span` is known (learned earlier) only that scale is tried per route.
pub fn search_minimap(mm_img: &RgbaImage, candidates: &[usize], sanctuary_span: Option<f32>, polarity: i8) -> Option<MiniLock> {
    let contrast = search_minimap_plane(mm_img, candidates, sanctuary_span, polarity, TerrainSource::TrailContrast);
    if contrast.as_ref().is_some_and(|m| m.score >= 0.80) {
        return contrast;
    }
    let guide = search_minimap_plane(mm_img, candidates, sanctuary_span, polarity, TerrainSource::Luminance);
    // Extra texture can correlate by chance in small HUD patches. Require
    // stronger evidence before replacing the silhouette position on acquisition.
    match guide {
        Some(m) if m.score >= 0.68 && contrast.as_ref().is_none_or(|a| m.score > a.score + 0.035) => Some(m),
        _ => contrast,
    }
}

fn search_minimap_plane(mm_img: &RgbaImage, candidates: &[usize], sanctuary_span: Option<f32>, polarity: i8, source: TerrainSource) -> Option<MiniLock> {
    let search = |ri: usize| match sanctuary_span {
        Some(k) => {
            let base = k / templates()[ri].sanctuary_width.max(0.01);
            mini_search_route(mm_img, ri, &[base * 0.94, base, base * 1.06], polarity, source, None)
        }
        None => mini_search_route(mm_img, ri, MINI_SPANS, polarity, source, None),
    };
    let refine = |lock: MiniLock| mini_local(mm_img, &lock, 3, &[0.95, 0.975, 1.0, 1.025, 1.05], polarity);
    if let &[ri] = candidates {
        return search(ri).and_then(refine);
    }
    let results: Vec<MiniLock> = std::thread::scope(|scope| {
        let handles: Vec<_> = candidates.iter()
            .map(|&ri| scope.spawn(move || search(ri)))
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok().flatten()).collect()
    });
    let mut results = results;
    results.sort_by(|a, b| b.score.total_cmp(&a.score));
    results.into_iter().take(3).filter_map(refine).max_by(|a, b| a.score.total_cmp(&b.score))
}

pub fn track_minimap(mm_img: &RgbaImage, lock: &MiniLock, polarity: i8) -> Option<MiniLock> {
    mini_local(mm_img, lock, 7, &[1.0], polarity)
}

// Compare four disjoint terrain patches. Ignore the player icon, HUD edges,
// and saturated UI cells. A second distinct peak rules out repetitive terrain.
const MOTION_GRID: usize = 48;
// A character can travel beyond the ordinary motion window during a covered
// frame. Verify the proposed absolute displacement against overlapping HUD
// terrain, including alternative alignments, before moving the displayed pose.
fn confirms_large_shift(previous: &Grid, current: &Grid, dx: f32, dy: f32) -> bool {
    if dx.hypot(dy) > 0.5 { return false; }
    let size = MOTION_GRID as i32;
    let (x,y) = ((-dx*size as f32).round() as i32, (-dy*size as f32).round() as i32);
    let score = |dx: i32, dy: i32, half_x: bool, half_y: bool| {
        let mut sums = [0.0f64; 6];
        let right = usize::from(half_x);
        let down = usize::from(half_y) * MOTION_GRID;
        for row in ((-dy).max(0)..size.min(size-dy-i32::from(half_y))).step_by(2) {
            for col in ((-dx).max(0)..size.min(size-dx-i32::from(half_x))).step_by(2) {
                let i = (row*size+col) as usize;
                let j = ((row+dy)*size+col+dx) as usize;
                if previous.m[i] == 0. || current.m[j] == 0. { continue; }
                let a = previous.v[i] as f64;
                let b = if half_x || half_y {
                    let cells = [j, j+right, j+down, j+right+down];
                    if cells.iter().any(|&p| current.m[p] == 0.) { continue; }
                    cells.iter().map(|&p| current.v[p] as f64).sum::<f64>() * 0.25
                } else {
                    current.v[j] as f64
                };
                sums[0] += 1.; sums[1] += a; sums[2] += b;
                sums[3] += a*a; sums[4] += b*b; sums[5] += a*b;
            }
        }
        let [n,a,b,aa,bb,ab] = sums;
        let (va,vb) = (n*aa-a*a,n*bb-b*b);
        if n >= 80. && va > n*n*4. && vb > n*n*4. {
            (n*ab-a*b)/(va*vb).sqrt()
        } else { 0. }
    };
    let mut peak = 0.0f64;
    for v in y-1..=y+1 { for u in x-1..=x+1 { peak = peak.max(score(u,v,false,false)); } }
    // Resampling the HUD can put the predicted motion between grid cells.
    // Check half-cell shifts only when the integer peak is close to acceptance.
    if (0.75..0.85).contains(&peak) {
        for v in 2*y-2..=2*y+2 {
            for u in 2*x-2..=2*x+2 {
                let (half_x, half_y) = (u % 2 != 0, v % 2 != 0);
                if half_x || half_y {
                    peak = peak.max(score(u.div_euclid(2), v.div_euclid(2), half_x, half_y));
                }
            }
        }
    }
    peak >= 0.85 && [(0,0),(x-4,y),(x+4,y),(x,y-4),(x,y+4)].into_iter()
        .all(|(u,v)| peak-score(u,v,false,false) >= 0.08)
}

fn terrain_motion(previous: &Grid, current: &Grid) -> Option<(i32, i32)> {
    let mut votes = Vec::with_capacity(4);
    for (left, top) in [(10,10), (28,10), (10,28), (28,28)] {
        let mut scores = Vec::with_capacity(169);
        for dy in -6i32..=6 {
            for dx in -6i32..=6 {
                let (mut n, mut a, mut b, mut aa, mut bb, mut ab) = (0., 0., 0., 0., 0., 0.);
                for y in top..top+10 {
                    for x in left..left+10 {
                        let i = (y * MOTION_GRID as i32 + x) as usize;
                        let j = ((y + dy) * MOTION_GRID as i32 + x + dx) as usize;
                        if previous.m[i] * current.m[j] == 0.0 { continue; }
                        let (u, v) = (previous.v[i], current.v[j]);
                        n += 1.; a += u; b += v; aa += u*u; bb += v*v; ab += u*v;
                    }
                }
                let (va, vb) = (n*aa-a*a, n*bb-b*b);
                if n >= 60. && va > n*n*4. && vb > n*n*4. {
                    scores.push(((n*ab-a*b)/(va*vb).sqrt(), dx, dy));
                }
            }
        }
        if let Some(&(best, x, y)) = scores.iter().max_by(|a,b| a.0.total_cmp(&b.0)) {
            if best >= 0.78 && scores.iter().all(|&(v, dx, dy)|
                (x.abs_diff(dx) <= 1 && y.abs_diff(dy) <= 1) || best-v >= 0.08) {
                votes.push((x,y));
            }
        }
    }
    votes.iter().copied().find(|shift| votes.iter().filter(|v| *v == shift).count() >= 3)
}

pub enum MiniSource { Absolute, Motion, Held }

pub struct PinnedMinimapTracker {
    route: usize,
    seed: Option<((f32,f32), std::time::Instant)>,
    pending: Option<(Vec<MiniLock>, Grid, std::time::Instant)>,
    // last stores the most recent usable pose and time of its absolute anchor.
    last: Option<(MiniLock, std::time::Instant)>,
    reference: Option<(Grid, std::time::Instant)>,
    scanned: Option<std::time::Instant>,
}

impl PinnedMinimapTracker {
    pub fn new(route: usize) -> Self {
        Self { route, seed: None, pending: None, last: None, reference: None, scanned: None }
    }

    pub fn seed_from_tab(&mut self, point: (f32, f32)) {
        let [x,y,w,h] = templates()[self.route].bounds;
        let local = ((point.0-x)/w, (point.1-y)/h);
        if (-0.15..=1.15).contains(&local.0) && (-0.15..=1.15).contains(&local.1) {
            self.seed = Some((local, std::time::Instant::now()));
        }
    }

    fn near_seed(&self, frame: &RgbaImage, (cx,cy): (f32,f32)) -> Option<MiniLock> {
        let mut best = None;
        for source in [TerrainSource::TrailContrast, TerrainSource::Luminance] {
            for &span_x in MINI_SPANS {
                let seed = MiniLock { route_idx: self.route, source, cx, cy, span_x, score: 0., signed: 0. };
                let Some(candidate) = mini_local(frame, &seed, 4, &[1.0], 0) else { continue };
                if best.as_ref().is_none_or(|p: &MiniLock| candidate.score > p.score) { best = Some(candidate); }
            }
        }
        best.and_then(|m| mini_local(frame, &m, 2, &[0.95,1.0,1.05], m.signed.signum() as i8))
            .filter(|m| m.score >= 0.60)
    }

    pub fn locate(&mut self, frame: &RgbaImage) -> Option<(MiniLock, MiniSource)> {
        use std::time::{Duration, Instant};
        let now = Instant::now();
        let mut found = None;
        if let Some((lock, _)) = self.last.as_ref().filter(|(_, time)| time.elapsed() < Duration::from_secs(2)) {
            let polarity = lock.signed.signum() as i8;
            found = track_minimap(frame, lock, polarity).filter(|m| m.score >= 0.45);
            if found.as_ref().is_none_or(|m| m.score < 0.60) {
                if let Some(wide) = mini_local(frame, lock, 22, &[0.94, 1.0, 1.06], polarity)
                    .filter(|m| m.score >= 0.55 && found.as_ref().is_none_or(|old| m.score > old.score)) {
                    found = Some(wide);
                }
            }
        }

        let grid = high_pass(&minimap_patch(frame, MOTION_GRID), 4);
        // A sharp change of pose needs support from the observed HUD motion.
        if let (Some(candidate), Some((old,_)), Some((previous,time))) = (&found, &self.last, &self.reference) {
            let dx = (candidate.cx-old.cx)/old.span_x;
            let dy = (candidate.cy-old.cy)/old.span_y();
            if time.elapsed() < Duration::from_millis(180) && dx.hypot(dy) > 0.18 {
                let agrees = terrain_motion(previous,&grid).is_some_and(|(x,y)|
                    (dx+x as f32/MOTION_GRID as f32).hypot(dy+y as f32/MOTION_GRID as f32) < 0.08);
                if !(agrees || candidate.score >= 0.80 && (candidate.span_x/old.span_x-1.).abs() < 0.08
                    && confirms_large_shift(previous,&grid,dx,dy)) { found = None; }
            }
        }
        if found.is_none() {
            if let Some((candidates, previous, started)) = self.pending.take() {
                if started.elapsed() < Duration::from_millis(650) {
                    let shift = terrain_motion(&previous, &grid);
                    let mut verified = Vec::new();
                    for mut pose in candidates {
                        if let Some((dx,dy)) = shift {
                            pose.cx -= dx as f32 * pose.span_x / MOTION_GRID as f32;
                            pose.cy -= dy as f32 * pose.span_y() / MOTION_GRID as f32;
                        }
                        if let Some(next) = mini_local(frame,&pose,if shift.is_some() { 2 } else { 5 },
                            &[1.0],pose.signed.signum() as i8).filter(|p| p.score >= 0.55) {
                            verified.push(next);
                        }
                    }
                    verified.sort_by(|a,b| b.score.total_cmp(&a.score));
                    if verified.len() == 1 || (verified.len() >= 2 && verified[0].score-verified[1].score >= 0.07) {
                        found = verified.into_iter().next();
                    } else if !verified.is_empty() {
                        self.pending = Some((verified,grid,started));
                        return None;
                    }
                }
            }
        }
        if found.is_none() {
            if let (Some((lock, anchor)), Some((previous, observed))) =
                (&mut self.last, &mut self.reference) {
                if anchor.elapsed() < Duration::from_millis(900) && observed.elapsed() < Duration::from_millis(180) {
                    if let Some((dx, dy)) = terrain_motion(previous, &grid) {
                        // Terrain moves opposite to the player's map position.
                        let cx = lock.cx - dx as f32 * lock.span_x / MOTION_GRID as f32;
                        let cy = lock.cy - dy as f32 * lock.span_y() / MOTION_GRID as f32;
                        if (-0.15..=1.15).contains(&cx) && (-0.15..=1.15).contains(&cy) {
                            lock.cx = cx;
                            lock.cy = cy;
                            // Keep the keyframe for zero shifts to accumulate sub-cell motion.
                            if (dx, dy) != (0, 0) { *previous = grid; }
                            *observed = now;
                            return Some((lock.clone(), MiniSource::Motion));
                        }
                    } else if observed.elapsed() < Duration::from_millis(150) {
                        return Some((lock.clone(), MiniSource::Held));
                    }
                }
            }
            if self.scanned.is_none_or(|t| t.elapsed() >= Duration::from_millis(900)) {
                if let Some((point,_)) = self.seed.filter(|(_,t)| t.elapsed() < Duration::from_secs(2)) {
                    found = self.near_seed(frame,point);
                } else {
                    found = search_minimap(frame, &[self.route], None, 0).filter(|m| m.score >= 0.55);
                    if let Some(first) = found.as_ref().filter(|m| m.score < 0.78) {
                        let rival = mini_search_route(frame,self.route,MINI_SPANS,0,first.source,Some(first))
                            .and_then(|m| mini_local(frame,&m,3,&[0.95,1.0,1.05],m.signed.signum() as i8));
                        if let Some(other) = rival.filter(|m| m.score >= 0.53 && m.score >= first.score-0.07 &&
                            ((m.cx-first.cx)/first.span_x).hypot((m.cy-first.cy)/first.span_y()) > 0.25) {
                            self.pending = Some((vec![first.clone(),other],grid,now));
                            self.scanned = Some(now);
                            return None;
                        }
                    }
                }
                self.scanned = Some(Instant::now());
            }
        }
        let lock = found?;
        self.seed = None;
        self.pending = None;
        self.last = Some((lock.clone(), now));
        self.reference = Some((grid, now));
        Some((lock, MiniSource::Absolute))
    }
}

#[cfg(test)]
mod continuity_tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn same_sanctuary_view_requires_agreement_at_both_edges() {
        let grid = Grid { w: 144, h: 80, v: Vec::new(), m: Vec::new() };
        let pose = |id: &str| {
            let route_idx = route_index(id).unwrap();
            let t = &templates()[route_idx];
            let [u,v,bw,bh] = t.bounds;
            let f = bw/0.043;
            let sy = bh / (f*1.8/t.aspect);
            WorldLock { source: TerrainSource::Luminance, route_idx, f,
                ox: (u-0.48)/0.043, oy: (v-0.61)/sy, signed: 0.6, score: 0.6 }
        };
        let a = pose("nahantu-kurast");
        let mut b = pose("kehjistan-geakul");
        assert!(a.same_guide_view(&b, &grid));
        b.ox += 0.04;
        assert!(!a.same_guide_view(&b, &grid));
        let mut b = pose("kehjistan-geakul");
        // Zoom about the screen centre leaves the centre itself in agreement.
        b.ox = (b.ox-0.5)*1.12 + 0.5;
        b.oy = (b.oy-0.5)*1.12 + 0.5;
        b.f *= 1.12;
        assert!(!a.same_guide_view(&b, &grid));
    }

    fn texture(dx: i32, dy: i32) -> RgbaImage {
        RgbaImage::from_fn(96, 96, |x, y| {
            let x = (x as i32 / 2 - dx + 100) as u32;
            let y = (y as i32 / 2 - dy + 100) as u32;
            let mut hash = x.wrapping_mul(2654435761) ^ y.wrapping_mul(2246822519);
            hash = (hash ^ (hash >> 16)).wrapping_mul(3266489917);
            let v = 40 + (hash >> 24) as u8 % 140;
            image::Rgba([v, v, v, 255])
        })
    }

    #[test]
    fn guide_match_keeps_route_and_reference_when_tracking() {
        let route = route_index("skovos-east").unwrap();
        let t = &templates()[route];
        let frame = RgbaImage::from_fn(480, 281, |x, y| {
            let col = x as usize * t.w / 480;
            let row = y as usize * t.h / 281;
            let v = (t.guide_luma[row * t.w + col] * 180.0 + 25.0) as u8;
            image::Rgba([v, v, v, 255])
        });
        let candidates = [route, route_index("skovos-west").unwrap()];
        let result = search_world(&frame, &candidates, 0).unwrap();
        assert_eq!(result.best.route_idx, route);
        assert_eq!(result.best.source, TerrainSource::Luminance);
        assert!(result.best.score - result.runner_up >= WORLD_MARGIN);
        let next = track_world(&frame, &result.best, 1).unwrap();
        assert_eq!(next.source, TerrainSource::Luminance);
        assert!(next.ox.abs() < 0.04 && next.oy.abs() < 0.04 && next.score >= WORLD_ACCEPT);
    }

    #[test]
    fn tab_seed_at_route_edge_recovers_the_actual_hud_scale() {
        let ri = route_index("nahantu-kurast").unwrap();
        let t = &templates()[ri];
        let (cx, cy) = (0.38, -0.017);
        let [x,y,w,h] = t.bounds;
        let mut tracker = PinnedMinimapTracker::new(ri);
        tracker.seed_from_tab((x+w*cx,y+h*cy));
        let atlas = minimap_context(ri).unwrap();
        let side = 24;
        let frame = RgbaImage::from_fn(120,120, |x,y| {
            let col = (cx*t.w as f32).round() as i32 + HUD_MARGIN - side/2 + x as i32*side/120;
            let row = (cy*t.h as f32).round() as i32 + HUD_MARGIN - side/2 + y as i32*side/120;
            let v = atlas.v[row as usize*atlas.w + col as usize] as u8;
            image::Rgba([v,v,v,255])
        });
        let (lock,source) = tracker.locate(&frame).unwrap();
        assert!(matches!(source,MiniSource::Absolute));
        assert!((lock.cx-cx).abs()<0.02 && (lock.cy-cy).abs()<0.02);
        assert!((lock.span_x-side as f32/t.w as f32).abs()<0.02);
    }

    #[test]
    fn competing_positions_need_a_second_frame() {
        let route = route_index("nahantu-kurast").unwrap();
        let t = &templates()[route];
        let pose = MiniLock { source: TerrainSource::Luminance, route_idx: route,
            cx: 0.4, cy: 0.4, span_x: 0.155, signed: 0.8, score: 0.8 };
        let side = (pose.span_x*t.w as f32).round() as usize;
        let frame = RgbaImage::from_fn(128,128,|x,y| {
            let xx = (pose.cx*t.w as f32) as usize-side/2+x as usize*side/128;
            let yy = (pose.cy*t.h as f32) as usize-side/2+y as usize*side/128;
            let v = (t.guide_luma[yy*t.w+xx]*255.) as u8;
            image::Rgba([v,v,v,255])
        });
        let mut tracker = PinnedMinimapTracker::new(route);
        tracker.pending = Some((vec![MiniLock { cx:0.7,cy:0.7,..pose.clone() },pose.clone()],
            high_pass(&minimap_patch(&frame,MOTION_GRID),4),Instant::now()));
        let (verified,_) = tracker.locate(&frame).unwrap();
        assert!((verified.cx-pose.cx).abs()<0.02 && (verified.cy-pose.cy).abs()<0.02);
        assert!(tracker.pending.is_none());
    }

    #[test]
    fn relative_motion_bridges_a_miss_and_expires() {
        let frame = texture(0, 0);
        let route = route_index("kehjistan-north-desert").unwrap();
        let anchor = MiniLock { source: TerrainSource::TrailContrast, route_idx: route, span_x: 0.3, cx: 0.5, cy: 0.5, score: 0.8, signed: 0.8 };
        let now = Instant::now();
        let mut tracker = PinnedMinimapTracker::new(route);
        tracker.last = Some((anchor.clone(), now));
        tracker.reference = Some((high_pass(&minimap_patch(&frame, MOTION_GRID), 4), now));
        tracker.scanned = Some(now);

        let moved = texture(3, -2);
        let (pose, source) = tracker.locate(&moved).unwrap();
        assert!(matches!(source, MiniSource::Motion));
        assert!((pose.cx - (0.5 - 3.0 * anchor.span_x / 48.0)).abs() < 1e-5);
        assert!((pose.cy - (0.5 + 2.0 * anchor.span_y() / 48.0)).abs() < 1e-5);
        let (stopped, _) = tracker.locate(&moved).unwrap();
        assert_eq!((stopped.cx, stopped.cy), (pose.cx, pose.cy));

        let covered = RgbaImage::new(96, 96);
        assert!(matches!(tracker.locate(&covered), Some((_, MiniSource::Held))));
        tracker.reference.as_mut().unwrap().1 = now - Duration::from_millis(200);
        assert!(tracker.locate(&covered).is_none());
        tracker.reference.as_mut().unwrap().1 = Instant::now();
        tracker.last.as_mut().unwrap().1 = now - Duration::from_secs(1);
        assert!(tracker.locate(&moved).is_none());
        assert!(PinnedMinimapTracker::new(route).locate(&covered).is_none());
    }
}
