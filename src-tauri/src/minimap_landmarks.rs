use super::*;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const WIDTH: usize = 32;
const LIMIT: usize = 96;

#[derive(Serialize, Deserialize)]
struct Landmark {
    cx: f32,
    cy: f32,
    span: f32,
    // Zero denotes masked HUD cells. Only quantized terrain contrast is persisted.
    terrain: Vec<u8>,
}

fn descriptor(frame: &RgbaImage) -> Vec<u8> {
    let grid = high_pass(&minimap_patch(frame, WIDTH), 3);
    grid.v
        .iter()
        .zip(&grid.m)
        .map(|(&v, &m)| {
            if m == 0.0 {
                0
            } else {
                (128.0 + v).round().clamp(1.0, 255.0) as u8
            }
        })
        .collect()
}

fn similarity(a: &[u8], b: &[u8], dx: i32, dy: i32) -> f32 {
    // A descriptor has 1024 cells. All six sums fit exactly in i32, so
    // masked rows can be vectorized without changing correlation ordering.
    let (mut n, mut a1, mut b1, mut a2, mut b2, mut ab) = (0i32, 0, 0, 0, 0, 0);
    let row_len = WIDTH - dx.unsigned_abs() as usize;
    let rows = WIDTH - dy.unsigned_abs() as usize;
    let left = (-dx).max(0) as usize + (-dy).max(0) as usize * WIDTH;
    let right = dx.max(0) as usize + dy.max(0) as usize * WIDTH;
    for row in 0..rows {
        let i = row * WIDTH;
        for (&x, &y) in a[left + i..left + i + row_len]
            .iter()
            .zip(&b[right + i..right + i + row_len])
        {
            let valid = i32::from((x != 0) & (y != 0));
            let (x, y) = ((i32::from(x) - 128) * valid, (i32::from(y) - 128) * valid);
            n += valid;
            a1 += x;
            b1 += y;
            a2 += x * x;
            b2 += y * y;
            ab += x * y;
        }
    }
    let [n, a1, b1, a2, b2, ab] = [n, a1, b1, a2, b2, ab].map(|s| s as f32);
    let (va, vb) = (n * a2 - a1 * a1, n * b2 - b1 * b1);
    if n < 350. || va < n * n * 4. || vb < n * n * 4. {
        return 0.;
    }
    (n * ab - a1 * b1) / (va * vb).sqrt()
}

pub(super) struct Landmarks {
    dir: Option<PathBuf>,
    route: usize,
    samples: Vec<Landmark>,
}

impl Landmarks {
    pub(super) fn load(root: &Option<PathBuf>, route: usize) -> Self {
        let dir = root.as_ref().map(|p| p.join(&templates()[route].id));
        let mut samples = Vec::new();
        if let Some(entries) = dir.as_ref().and_then(|dir| std::fs::read_dir(dir).ok()) {
            let mut slots = Vec::new();
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(slot) = name.to_str().and_then(|n| n.strip_suffix(".json"))
                    .and_then(|n| n.parse::<usize>().ok()).filter(|&n| n < LIMIT) else { continue };
                if name.to_str() == Some(&format!("{slot}.json")) {
                    slots.push((slot, entry));
                }
            }
            slots.sort_unstable_by_key(|(slot, _)| *slot);
            for (_, entry) in slots {
                if !entry.metadata().is_ok_and(|m| m.is_file() && m.len() < 8192) {
                    continue;
                }
                let Some(s) = std::fs::read(entry.path())
                    .ok()
                    .and_then(|b| serde_json::from_slice::<Landmark>(&b).ok())
                else {
                    continue;
                };
                if s.terrain.len() == WIDTH * WIDTH
                    && (-0.15..=1.15).contains(&s.cx)
                    && (-0.15..=1.15).contains(&s.cy)
                    && (0.04..0.5).contains(&s.span)
                {
                    samples.push(s);
                }
            }
        }
        Self {
            dir,
            route,
            samples,
        }
    }

    pub(super) fn recall(&self, frame: &RgbaImage) -> Option<MiniLock> {
        if self.samples.is_empty() {
            return None;
        }
        let terrain = descriptor(frame);
        let mut scores: Vec<_> = self
            .samples
            .iter()
            .map(|s| {
                let mut best = 0.0f32;
                for dy in -2..=2 {
                    for dx in -2..=2 {
                        best = best.max(similarity(&s.terrain, &terrain, dx, dy));
                    }
                }
                (best, s)
            })
            .collect();
        scores.sort_by(|a, b| b.0.total_cmp(&a.0));
        let (score, sample) = scores[0];
        let different_place = |s: &Landmark| {
            let t = &templates()[self.route];
            (s.cx - sample.cx).hypot((s.cy - sample.cy) * t.h as f32 / t.w as f32)
                > sample.span * 0.25
        };
        if score < 0.80
            || scores
                .iter()
                .skip(1)
                .any(|(r, s)| score - r < 0.07 && different_place(s))
        {
            return None;
        }
        let pose = MiniLock {
            route_idx: self.route,
            cx: sample.cx,
            cy: sample.cy,
            span_x: sample.span,
            signed: 0.,
            score,
            source: TerrainSource::Luminance,
        };
        let radius =
            (sample.span * templates()[self.route].w as f32 * 2. / WIDTH as f32).ceil() as i32 + 2;
        mini_local(frame, &pose, radius, &[0.97, 1., 1.03], 0).filter(|m| m.score >= 0.60)
    }

    pub(super) fn remember(&mut self, frame: &RgbaImage, pose: &MiniLock) {
        let Some(dir) = &self.dir else { return };
        if self.samples.len() >= LIMIT {
            return;
        }
        let terrain = descriptor(frame);
        let distance =
            |s: &Landmark| ((s.cx - pose.cx) / pose.span_x).hypot((s.cy - pose.cy) / pose.span_y());
        let nearby: Vec<_> = self
            .samples
            .iter()
            .filter(|s| distance(s) < 0.12 && (s.span / pose.span_x - 1.).abs() < 0.08)
            .collect();
        if nearby.len() >= 3
            || nearby
                .iter()
                .any(|s| distance(s) < 0.035 || similarity(&terrain, &s.terrain, 0, 0) > 0.84)
            || similarity(&terrain, &terrain, 0, 0) < 0.98
        {
            return;
        }
        let sample = Landmark {
            cx: pose.cx,
            cy: pose.cy,
            span: pose.span_x,
            terrain,
        };
        if std::fs::create_dir_all(dir).is_err() {
            return;
        }
        let Some(slot) = (0..LIMIT).find(|n| !dir.join(format!("{n}.json")).exists()) else {
            return;
        };
        let tmp = dir.join(format!("{slot}-{}.tmp", std::process::id()));
        let bytes = serde_json::to_vec(&sample).expect("finite landmark");
        if std::fs::write(&tmp, bytes)
            .and_then(|_| std::fs::rename(&tmp, dir.join(format!("{slot}.json"))))
            .is_ok()
        {
            self.samples.push(sample);
        } else {
            let _ = std::fs::remove_file(tmp);
        }
    }
}
