use super::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::time::{Duration, Instant};

#[path = "minimap_discovery.rs"]
mod discovery;
#[path = "minimap_landmarks.rs"]
mod landmarks;
use landmarks::Landmarks;

pub fn routes_at((x, y): (f32, f32)) -> Vec<usize> {
    let mut routes: Vec<_> = templates()
        .iter()
        .enumerate()
        .filter_map(|(i, t)| {
            let [left, top, w, h] = t.bounds;
            // The HUD footprint can overlap a route just beyond the map crop.
            (t.id != OVERVIEW_ID
                && (-0.08..=1.08).contains(&((x - left) / w))
                && (-0.08..=1.08).contains(&((y - top) / h)))
            .then_some(i)
        })
        .collect();
    // When the overview does not select a specific overlapping region, use the
    // nearest circuit to the Tab marker as the first reference for HUD matching.
    let distance = |i: usize| {
        let t = &templates()[i];
        let [u, v, w, h] = t.bounds;
        path_distance(i, ((x - u) / w, (y - v) / h, 1. / w, t.aspect / w))
    };
    routes.sort_by(|a, b| distance(*a).total_cmp(&distance(*b)));
    routes
}

fn route_distance(pose: &MiniLock) -> f32 {
    path_distance(pose.route_idx, pose.view_on_route(pose.route_idx))
}

fn path_distance(route: usize, (cx, cy, sx, sy): (f32, f32, f32, f32)) -> f32 {
    let path = &templates()[route].path;
    path.iter()
        .zip(path.iter().cycle().skip(1))
        .map(|(a, b)| {
            let (x, y) = ((cx - a.0) / sx, (cy - a.1) / sy);
            let (dx, dy) = ((b.0 - a.0) / sx, (b.1 - a.1) / sy);
            let t = ((x * dx + y * dy) / (dx * dx + dy * dy).max(1e-10)).clamp(0., 1.);
            (x - t * dx).hypot(y - t * dy)
        })
        .fold(f32::INFINITY, f32::min)
}

fn choose(mut matches: Vec<MiniLock>) -> Option<MiniLock> {
    matches.sort_by(|a, b| b.score.total_cmp(&a.score));
    let best = matches.first()?;
    if matches.get(1).is_none_or(|b| best.score - b.score >= 0.07) {
        return Some(best.clone());
    }
    let cutoff = best.score - 0.07;
    let global = |p: &MiniLock| {
        let [x, y, w, h] = templates()[p.route_idx].bounds;
        (x + w * p.cx, y + h * p.cy)
    };
    let (x, y) = global(best);
    let span = best.sanctuary_span();
    matches.retain(|m| m.score >= cutoff);
    // Only use distance to the farming path when both maps agree on the geography.
    if matches.iter().any(|m| {
        let (u, v) = global(m);
        (u - x).hypot(v - y) > 0.20 * span
    }) {
        return None;
    }
    matches.sort_by(|a, b| route_distance(a).total_cmp(&route_distance(b)));
    (route_distance(&matches[1]) - route_distance(&matches[0]) > 0.08).then(|| matches[0].clone())
}

struct Request {
    generation: u64,
    routes: Vec<usize>,
    seed: Option<(f32, f32)>,
    predicted: Option<MiniLock>,
    frame: RgbaImage,
    captured: Instant,
    tab: Option<Arc<tab_terrain::TabTerrain>>,
    reply: Sender<Option<(MiniLock, Instant, bool)>>,
}

struct Candidate {
    tracker: PinnedMinimapTracker,
    landmarks: Landmarks,
    trusted: u8,
    trusted_pose: Option<MiniLock>,
}

impl Candidate {
    fn measure(&mut self, job: &Request) -> Option<MiniLock> {
        let frame = &job.frame;
        let predicted = job
            .predicted
            .as_ref()
            .filter(|p| p.route_idx == self.tracker.route);
        let local = predicted
            .and_then(|p| track_minimap(frame, p, p.signed.signum() as i8))
            .filter(|p| p.score >= 0.60);
        let near_position = |p: &MiniLock, radius: f32| {
            let [x, y, w, h] = templates()[p.route_idx].bounds;
            let near = |cx: f32, cy: f32| {
                ((p.cx - cx) / p.span_x).hypot((p.cy - cy) / p.span_y()) < radius
            };
            predicted.map_or_else(
                || {
                    job.seed
                        .is_some_and(|(u, v)| near((u - x) / w, (v - y) / h))
                },
                |old| near(old.cx, old.cy),
            )
        };
        let recalled = || {
            self.landmarks
                .recall(frame)
                .filter(|p| (predicted.is_none() && job.seed.is_none()) || near_position(p, 0.35))
        };
        local.or_else(recalled).or_else(|| {
            // A cold atlas match alone can select a distant Helltide lookalike.
            // With a Tab reference, require agreement with a known position.
            if job.tab.is_some() && predicted.is_none() && job.seed.is_none() {
                return None;
            }
            self.tracker.locate(frame).and_then(|(p, source)| {
                (matches!(source, MiniSource::Absolute)
                    && (job.tab.is_none() || near_position(&p, 0.45)))
                .then_some(p)
            })
        })
    }

    fn learn(&mut self, job: &Request, pose: &MiniLock) {
        let [x, y, w, h] = templates()[pose.route_idx].bounds;
        let near_tab = job.seed.is_some_and(|(u, v)| {
            (((u - x) / w - pose.cx) / pose.span_x).hypot(((v - y) / h - pose.cy) / pose.span_y())
                <= 0.24
        });
        let agrees = |p: &MiniLock| {
            p.route_idx == pose.route_idx
                && ((p.cx - pose.cx) / pose.span_x).hypot((p.cy - pose.cy) / pose.span_y()) < 0.22
        };
        let continued = self.trusted > 0
            && self.trusted_pose.as_ref().is_some_and(agrees)
            && job.predicted.as_ref().is_some_and(agrees);
        if !(near_tab || continued) || pose.score < 0.63 {
            self.trusted = 0;
            return;
        }
        let guide = MiniLock {
            source: TerrainSource::Luminance,
            ..pose.clone()
        };
        if let Some(verified) =
            mini_local(&job.frame, &guide, 2, &[1.], 0).filter(|m| m.score >= 0.63 && agrees(m))
        {
            self.trusted = if continued {
                self.trusted.saturating_add(1)
            } else {
                1
            };
            self.trusted_pose = Some(verified.clone());
            if self.trusted >= 3 {
                self.landmarks.remember(&job.frame, &verified);
            }
        } else {
            self.trusted = 0;
        }
    }
}

pub struct Corrections {
    send: SyncSender<Request>,
    generation: Arc<AtomicU64>,
}

impl Corrections {
    pub fn new(cache: Option<PathBuf>) -> Self {
        let (send, recv) = mpsc::sync_channel::<Request>(1);
        let generation = Arc::new(AtomicU64::new(0));
        let current = generation.clone();
        let owner = std::thread::current();
        std::thread::Builder::new()
            .name("d4-minimap-registration".into())
            .spawn(move || {
                let mut candidates = Vec::<Candidate>::new();
                let mut route_landmarks = HashMap::new();
                let mut active = 0;
                while let Ok(job) = recv.recv() {
                    if job.generation != current.load(Ordering::Acquire) {
                        continue;
                    }
                    // Empty route sets are explicit discovery jobs. Never seed
                    // landmarks or the route tracker from an unconfirmed guess.
                    if job.routes.is_empty() {
                        let stale = || current.load(Ordering::Acquire) != job.generation;
                        let pose = discovery::find(&job.frame, stale)
                            .map(|p| (p, job.captured, false))
                            .or_else(|| {
                                if stale() {
                                    return None;
                                }
                                job.tab
                                    .as_ref()?
                                    .locate(&job.frame, None, None)
                                    .map(|p| (p, job.captured, true))
                            });
                        if !stale() {
                            // Recheck a successful acquisition on the very next
                            // frame instead of sleeping out the 80 ms polling cycle.
                            let found = pose.is_some();
                            if job.reply.send(pose).is_ok() && found {
                                owner.unpark();
                            }
                        }
                        continue;
                    }
                    if active != job.generation {
                        for previous in candidates.drain(..) {
                            route_landmarks.insert(previous.tracker.route, previous.landmarks);
                        }
                        candidates = job
                            .routes
                            .iter()
                            .map(|&route| {
                                let mut tracker = PinnedMinimapTracker::new(route);
                                if let Some(seed) = job.seed {
                                    tracker.seed_from_tab(seed);
                                }
                                Candidate {
                                    tracker,
                                    landmarks: route_landmarks
                                        .remove(&route)
                                        .unwrap_or_else(|| Landmarks::load(&cache, route)),
                                    trusted: 0,
                                    trusted_pose: None,
                                }
                            })
                            .collect();
                        active = job.generation;
                    }
                    if let Some(tab) = &job.tab {
                        if job.routes.contains(&tab.route) {
                            let matched = tab.locate(&job.frame, job.predicted.as_ref(), job.seed);
                            if let Some(p) = matched {
                                let _ = job.reply.send(Some((p, job.captured, true)));
                                continue;
                            }
                        }
                    }
                    let mut matches = Vec::new();
                    for c in &mut candidates {
                        if job.generation != current.load(Ordering::Acquire) {
                            break;
                        }
                        if job.routes.contains(&c.tracker.route) {
                            if let Some(p) = c.measure(&job) {
                                matches.push(p);
                            }
                        }
                    }
                    let pose = choose(matches);
                    if current.load(Ordering::Acquire) != active {
                        continue;
                    }
                    if job
                        .reply
                        .send(pose.clone().map(|p| (p, job.captured, false)))
                        .is_err()
                    {
                        continue;
                    }
                    if let Some(p) =
                        pose.filter(|_| job.captured.elapsed() < Duration::from_millis(180))
                    {
                        if let Some(c) = candidates
                            .iter_mut()
                            .find(|c| c.tracker.route == p.route_idx)
                        {
                            c.learn(&job, &p);
                        }
                    } else {
                        for c in &mut candidates {
                            c.trusted = 0;
                        }
                    }
                }
            })
            .expect("start minimap registration");
        Self { send, generation }
    }
}

// Sample terrain away from the player marker and the HUD border. Keep the
// signature of a confirmed keyframe so small movements accumulate against it.
fn terrain_signature(frame: &RgbaImage, dx: i32, dy: i32) -> [u8; 100] {
    let mut samples = [0; 100];
    for (i, value) in samples.iter_mut().enumerate() {
        let x = 2 + i % 10;
        let y = 2 + i / 10;
        if (6..=7).contains(&x) && (6..=7).contains(&y) {
            continue;
        }
        let col = (frame.width() * x as u32 / 14) as i32 + dx;
        let row = (frame.height() * y as u32 / 14) as i32 + dy;
        let pixel = frame.get_pixel(col as u32, row as u32);
        *value = ((u16::from(pixel[0]) + 2 * u16::from(pixel[1]) + u16::from(pixel[2])) / 4) as u8;
    }
    samples
}

// Resolve one-pixel scrolling before falling back to the coarser 48-cell
// displacement search. Require an unambiguous match across the sampled terrain.
fn fine_motion(frame: &RgbaImage, previous: &[u8; 100], center: &[u8; 100]) -> Option<(i32, i32)> {
    if frame.width() < 14 || frame.height() < 14 {
        return None;
    }
    let difference = |s: &[u8; 100]| {
        previous
            .iter()
            .zip(s)
            .map(|(a, b)| u32::from(a.abs_diff(*b).min(32)))
            .sum::<u32>()
    };
    let mut best = (difference(center), 0, 0);
    let mut second = u32::MAX;
    for dy in -1..=1 {
        for dx in -1..=1 {
            if (dx, dy) == (0, 0) {
                continue;
            }
            let score = difference(&terrain_signature(frame, dx, dy));
            if score < best.0 {
                second = best.0;
                best = (score, dx, dy);
            } else {
                second = second.min(score);
            }
        }
    }
    (best.0 <= 144 && second - best.0 >= 96 && (best.1, best.2) != (0, 0))
        .then_some((best.1, best.2))
}

// Icons can replace a cluster of samples entirely. Count agreements instead
// of charging the full brightness difference of each new icon. Require
// textured evidence spread over the HUD, not just a patch of dark background.
fn visible_terrain(a: &[u8; 100], b: &[u8; 100]) -> Option<u32> {
    let mut regions = [(0u32, 0u32, 0u32); 4];
    let mut support = 0;
    let mut error = 0;
    for (i, (&old, &current)) in a.iter().zip(b).enumerate() {
        if matches!(i, 44 | 45 | 54 | 55) {
            continue;
        }
        let d = old.abs_diff(current);
        if d > 3 {
            continue;
        }
        let value = u32::from(old);
        let (count, sum, squares) = &mut regions[2 * (i / 50) + (i % 10) / 5];
        *count += 1;
        *sum += value;
        *squares += value * value;
        support += 1;
        error += u32::from(d);
    }
    // Allow a larger icon cluster only if the remaining samples agree
    // almost exactly across three textured quadrants. The displacement
    // must still beat every alternative by 16 points.
    let partial = support < 70;
    if support < 52 || error > support * 2 || (partial && error > support) {
        return None;
    }
    let textured = regions
        .into_iter()
        .filter(|&(n, sum, sq)| {
            n >= (if partial { 9 } else { 12 }) && n * sq - sum * sum >= 25 * n * n
        })
        .count();
    (textured >= 3).then_some(4 * support - error)
}

// Retry only failed fine matches. Differentiate an icon change from actual
// scrolling, including shifts finer than the 48-cell displacement grid.
fn marker_motion(
    frame: &RgbaImage,
    previous: &[u8; 100],
    center: &[u8; 100],
    radius: i32,
) -> Option<(i32, i32)> {
    if frame.width().min(frame.height()) < 28 {
        return None;
    }
    let mut best = (0, 0, 0);
    let mut second = 0;
    let radius = radius.min((frame.width().min(frame.height()) / 7) as i32);
    for dy in -radius..=radius {
        for dx in -radius..=radius {
            let score = if (dx, dy) == (0, 0) {
                visible_terrain(previous, center)
            } else {
                visible_terrain(previous, &terrain_signature(frame, dx, dy))
            };
            if let Some(s) = score {
                if s > best.0 {
                    second = best.0;
                    best = (s, dx, dy);
                } else {
                    second = second.max(s);
                }
            }
        }
    }
    (best.0 >= second + 16).then_some((best.1, best.2))
}

fn same_terrain(a: &[u8; 100], b: &[u8; 100]) -> bool {
    let mut changed = 0;
    let mut total = 0u32;
    for (a, b) in a.iter().zip(b) {
        let d = a.abs_diff(*b);
        total += u32::from(d);
        changed += usize::from(d > 5);
        if changed > 3 || total > 110 {
            return false;
        }
    }
    true
}

#[derive(PartialEq)]
enum ScanRetry {
    Available,
    Due,
    Used,
}

pub struct Session {
    generation: Arc<AtomicU64>,
    id: u64,
    routes: Vec<usize>,
    seed: Option<((f32, f32), Instant)>,
    tab: Option<Arc<tab_terrain::TabTerrain>>,
    pending: Option<Receiver<Option<(MiniLock, Instant, bool)>>>,
    submitted: Option<Instant>,
    pose: Option<(MiniLock, Instant)>,
    reference: Option<(Grid, Instant)>,
    signature: Option<[u8; 100]>,
    last_change: Instant,
    scan_signature: Option<[u8; 100]>,
    scan_retry: ScanRetry,
    last_fix: Instant,
    // A search hint only. Never display it without a fresh absolute match.
    recovery: Option<(MiniLock, Instant, [u8; 100])>,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.generation.compare_exchange(
            self.id,
            self.id + 1,
            Ordering::AcqRel,
            Ordering::Relaxed,
        );
    }
}

impl Session {
    pub fn new(
        service: &Corrections,
        routes: Vec<usize>,
        seed: Option<((f32, f32), Instant)>,
    ) -> Self {
        Self {
            generation: service.generation.clone(),
            id: service.generation.fetch_add(1, Ordering::AcqRel) + 1,
            routes,
            seed,
            tab: None,
            pending: None,
            submitted: None,
            pose: None,
            reference: None,
            signature: None,
            last_change: Instant::now(),
            scan_signature: None,
            scan_retry: ScanRetry::Available,
            last_fix: Instant::now(),
            recovery: None,
        }
    }

    pub fn with_tab_terrain(mut self, terrain: Option<Arc<tab_terrain::TabTerrain>>) -> Self {
        self.tab = terrain;
        self
    }

    pub fn before_tab(&self) -> Option<(MiniLock, Instant)> {
        let (_, seen) = self.reference.as_ref()?;
        let (pose, anchor) = self.pose.as_ref()?;
        (seen.elapsed() < Duration::from_millis(300)
            && anchor.elapsed() < Duration::from_millis(1500))
        .then(|| (pose.clone(), *seen))
    }

    fn verify_near(&self, frame: &RgbaImage, old: &MiniLock) -> Option<MiniLock> {
        self.tab
            .as_ref()
            .and_then(|tab| tab.recover_near(frame, old))
            .or_else(|| discovery::recover(frame, old))
            .filter(|p| {
                p.score >= 0.74
                    && ((p.cx - old.cx) / old.span_x).hypot((p.cy - old.cy) / old.span_y()) < 0.15
            })
    }

    // Never publish a pre-Tab position. Use it once to verify the new frame.
    pub fn resume(
        &mut self,
        frame: &RgbaImage,
        hint: Option<(MiniLock, Instant)>,
    ) -> Option<(MiniLock, MiniSource)> {
        let (old, seen) = hint?;
        if seen.elapsed() > Duration::from_secs(8) || !self.routes.contains(&old.route_idx) {
            return None;
        }
        let lock = self.verify_near(frame, &old)?;
        let now = Instant::now();
        self.routes = vec![lock.route_idx];
        self.reference = Some((high_pass(&minimap_patch(frame, MOTION_GRID), 4), now));
        self.signature = Some(terrain_signature(frame, 0, 0));
        self.last_fix = now;
        self.last_change = now;
        self.pose = Some((lock.clone(), now));
        Some((lock, MiniSource::Absolute))
    }

    pub fn discovering(&self) -> bool {
        self.routes.is_empty()
    }

    pub fn needs_reacquisition(&self, unconfirmed_tab: bool) -> bool {
        // After a loss or a Tab view without a player fix, try locally but
        // do not spend the entire cold-start budget in one region. A reply
        // already in flight gets a chance before switching generations.
        let elapsed = self.last_fix.elapsed();
        !self.discovering()
            && self.pose.is_none()
            && (elapsed >= Duration::from_millis(1800)
                || ((self.recovery.is_some()
                    || (unconfirmed_tab && self.seed.is_none() && self.submitted.is_some()))
                    && !crate::resources::light()
                    && (self.pending.is_none() || elapsed >= Duration::from_millis(800))
                    && elapsed >= Duration::from_millis(600)))
    }

    fn discover(
        &mut self,
        frame: &RgbaImage,
        service: &Corrections,
    ) -> Option<(MiniLock, MiniSource)> {
        if let Some(receiver) = &self.pending {
            let reply = receiver.try_recv();
            if matches!(reply, Err(mpsc::TryRecvError::Empty)) {
                return None;
            }
            self.pending = None;
            if let Ok(Some((candidate, when, from_tab))) = reply {
                if when.elapsed() < Duration::from_secs(2) {
                    // This is a fresh capture, not another pass on the job frame.
                    let confirmed = if from_tab {
                        self.tab
                            .as_ref()
                            .and_then(|t| t.verify(frame, &candidate))
                            .filter(|p| {
                                ((p.cx - candidate.cx) / candidate.span_x)
                                    .hypot((p.cy - candidate.cy) / candidate.span_y())
                                    < 0.15
                            })
                    } else {
                        discovery::confirm(frame, &candidate)
                    };
                    if let Some(lock) = confirmed {
                        if self.tab.as_ref().is_some_and(|t| t.route != lock.route_idx) {
                            self.tab = None;
                        }
                        let now = Instant::now();
                        self.routes.push(lock.route_idx);
                        self.signature = Some(terrain_signature(frame, 0, 0));
                        self.reference =
                            Some((high_pass(&minimap_patch(frame, MOTION_GRID), 4), now));
                        self.last_fix = now;
                        self.last_change = now;
                        self.submitted = None;
                        self.pose = Some((lock.clone(), now));
                        return Some((lock, MiniSource::Absolute));
                    }
                }
                // A plausible result expired or failed fresh validation. Give
                // this view one more attempt at the normal scan interval.
                if self.scan_retry == ScanRetry::Available {
                    self.scan_retry = ScanRetry::Due;
                }
            }
        }
        if self.last_fix.elapsed() >= Duration::from_secs(12) {
            self.tab = None;
        }
        let interval = if crate::resources::light() { 1500 } else { 450 };
        if self
            .submitted
            .is_some_and(|t| t.elapsed() < Duration::from_millis(interval))
        {
            return None;
        }
        let sig = terrain_signature(frame, 0, 0);
        let repeated = self
            .scan_signature
            .as_ref()
            .is_some_and(|old| same_terrain(old, &sig))
            && self
                .submitted
                .is_some_and(|t| t.elapsed() < Duration::from_secs(6));
        if repeated && self.scan_retry != ScanRetry::Due {
            return None;
        }
        let (reply, receiver) = mpsc::channel();
        let now = Instant::now();
        let job = Request {
            generation: self.id,
            routes: Vec::new(),
            seed: None,
            predicted: None,
            tab: self.tab.clone(),
            frame: frame.clone(),
            captured: now,
            reply,
        };
        if service.send.try_send(job).is_ok() {
            self.pending = Some(receiver);
            self.scan_signature = Some(sig);
            self.scan_retry = if repeated {
                ScanRetry::Used
            } else {
                ScanRetry::Available
            };
            self.submitted = Some(now);
        }
        None
    }

    pub fn stationary(&self) -> bool {
        self.pose.is_some()
            && self.signature.is_some()
            && self.last_change.elapsed() >= Duration::from_millis(120)
    }

    pub fn locate(
        &mut self,
        frame: &RgbaImage,
        service: &Corrections,
    ) -> Option<(MiniLock, MiniSource)> {
        if self.discovering() {
            return self.discover(frame, service);
        }
        let now = Instant::now();
        let signature = terrain_signature(frame, 0, 0);
        let same = self
            .signature
            .as_ref()
            .is_some_and(|s| same_terrain(s, &signature));
        let shift_px = self.signature.as_ref().filter(|_| !same).and_then(|s| {
            fine_motion(frame, s, &signature).or_else(|| {
                // A few held frames can put the same terrain outside the usual
                // 3px range. Expand only near expiry, never past the motion budget.
                let wide = self
                    .reference
                    .as_ref()
                    .is_some_and(|(_, t)| (90..180).contains(&t.elapsed().as_millis()))
                    && self
                        .pose
                        .as_ref()
                        .is_some_and(|(_, t)| t.elapsed() < Duration::from_millis(900));
                let radius = if wide { 10 } else { 3 };
                let shift = marker_motion(frame, s, &signature, radius);
                #[cfg(debug_assertions)]
                if wide
                    && shift.is_some_and(|(x, y)| x.abs().max(y.abs()) > 3)
                    && std::env::var_os("DIA4_TRACE_HUD").is_some()
                {
                    println!("HUD wide shift {:?}", shift);
                }
                shift
            })
        });
        let unchanged = same || shift_px == Some((0, 0));
        if unchanged {
            if let (Some((pose, anchor)), Some((_, observed))) = (&self.pose, &mut self.reference) {
                if self.pending.is_none()
                    && anchor.elapsed() < Duration::from_millis(350)
                    && observed.elapsed() < Duration::from_millis(180)
                {
                    *observed = now;
                    return Some((pose.clone(), MiniSource::Motion));
                }
            }
        } else {
            self.last_change = now;
        }
        let grid = high_pass(&minimap_patch(frame, MOTION_GRID), 4);
        let mut source = None;
        if let (Some((pose, anchor)), Some((prev, observed))) =
            (&mut self.pose, &mut self.reference)
        {
            // A matching keyframe provides direct evidence of zero movement.
            // Do not expire a stationary HUD while waiting for registration.
            // Only renew the motion budget when the signature still belongs
            // to the last absolute fix. A motion-derived reference cannot
            // repeatedly extend its own lifetime by stopping between steps.
            if unchanged && observed.elapsed() < Duration::from_millis(180) {
                if self.last_change <= *anchor {
                    *anchor = now;
                }
                *observed = now;
                source = Some(MiniSource::Motion);
            } else if observed.elapsed() < Duration::from_millis(180)
                && anchor.elapsed() < Duration::from_millis(1500)
            {
                let shift = shift_px
                    .map(|(dx, dy)| {
                        (
                            dx as f32 / frame.width() as f32,
                            dy as f32 / frame.height() as f32,
                        )
                    })
                    .or_else(|| {
                        let (x, y) = terrain_motion(prev, &grid)?;
                        let dx = x as f32 / MOTION_GRID as f32;
                        let dy = y as f32 / MOTION_GRID as f32;
                        // Fast travel can exceed the +/-3 pixel signature search.
                        // After 900ms require both patch votes and the full
                        // overlapping terrain to agree. Do not refresh the anchor.
                        (anchor.elapsed() < Duration::from_millis(900)
                            || confirms_large_shift(prev, &grid, -dx, -dy))
                        .then_some((dx, dy))
                    });
                if let Some((dx, dy)) = shift {
                    pose.cx -= dx * pose.span_x;
                    pose.cy -= dy * pose.span_y();
                    if (dx, dy) != (0., 0.) {
                        *prev = grid.clone();
                        self.signature = Some(signature);
                        self.last_change = now;
                    }
                    *observed = now;
                    source = Some(MiniSource::Motion);
                    if !(-0.15..=1.15).contains(&pose.cx) || !(-0.15..=1.15).contains(&pose.cy) {
                        source = None;
                    }
                } else if anchor.elapsed() < Duration::from_millis(900)
                    && observed.elapsed() < Duration::from_millis(150)
                {
                    // Retain the last trustworthy samples through brief occlusion.
                    // The observation timestamp still expires during a full cover.
                    source = Some(MiniSource::Held);
                }
            }
        }
        // Re-register against current pixels after an intermittent cover or
        // capture stall. A gap invalidates motion, seeds and queued results.
        let continuous = self
            .reference
            .as_ref()
            .is_some_and(|(_, t)| t.elapsed() < Duration::from_millis(180));
        if source.is_none() {
            if !continuous && self.pose.is_some() {
                self.pending = None;
                self.seed = None;
            }
            let nearby = |when: &Instant, s: &[u8; 100]| {
                when.elapsed() < Duration::from_millis(700)
                    && (same_terrain(s, &signature) || visible_terrain(s, &signature).is_some())
            };
            // An icon or scrolling can change the sparse samples just as
            // the motion reference expires. A short gap can still supply
            // a search centre, never a display position or queued result.
            let hint = self
                .pose
                .as_ref()
                .and_then(|(p, _)| {
                    if continuous {
                        return Some((p, false));
                    }
                    let (_, seen) = self.reference.as_ref()?;
                    let sig = self.signature.as_ref()?;
                    if nearby(seen, sig) {
                        return Some((p, false));
                    }
                    (seen.elapsed() < Duration::from_millis(350)).then_some((p, true))
                })
                .or_else(|| {
                    self.recovery
                        .as_ref()
                        .filter(|(_, t, s)| nearby(t, s))
                        .map(|(p, _, _)| (p, false))
                });
            if let Some((old, changed)) = hint {
                let recovered = self
                    .verify_near(frame, old)
                    .filter(|p| !changed || p.score >= 0.82);
                if let Some(lock) = recovered {
                    #[cfg(debug_assertions)]
                    if changed && std::env::var_os("DIA4_TRACE_HUD").is_some() {
                        println!(
                            "HUD gap recovered route={} score={:.2}",
                            templates()[lock.route_idx].id,
                            lock.score
                        );
                    }
                    self.last_fix = now;
                    self.recovery = None;
                    self.pose = Some((lock, now));
                    self.reference = Some((grid.clone(), now));
                    self.signature = Some(signature);
                    source = Some(MiniSource::Absolute);
                }
            }
        }
        if let Some(received) = self.pending.as_ref().map(|r| r.try_recv()) {
            if !matches!(received, Err(mpsc::TryRecvError::Empty)) {
                self.pending = None;
            }
            if let Ok(Some((candidate, captured, from_tab))) = received {
                // Project the asynchronous measurement onto this exact HUD frame.
                // A capture from before a teleport must also pass fresh terrain verification.
                let hint = self.pose.as_ref().map(|(p, _)| p).filter(|p| {
                    p.route_idx == candidate.route_idx
                        && ((p.cx - candidate.cx) / candidate.span_x)
                            .hypot((p.cy - candidate.cy) / candidate.span_y())
                            < 0.22
                });
                let center = MiniLock {
                    cx: hint.map_or(candidate.cx, |p| p.cx),
                    cy: hint.map_or(candidate.cy, |p| p.cy),
                    ..candidate
                };
                if captured.elapsed() < Duration::from_secs(2) {
                    let measured = if from_tab {
                        self.tab.as_ref().and_then(|tab| {
                            if hint.is_some() {
                                tab.verify_tracked(frame, &center)
                            } else {
                                tab.verify(frame, &center)
                            }
                        })
                    } else {
                        mini_local(frame, &center, 4, &[1.], center.signed.signum() as i8)
                    };
                    if let Some(lock) = measured.filter(|p| {
                        p.score >= 0.55
                            && (!matches!(source, Some(MiniSource::Motion | MiniSource::Absolute))
                                || self.pose.as_ref().is_none_or(|(old, _)| {
                                    ((p.cx - old.cx) / old.span_x)
                                        .hypot((p.cy - old.cy) / old.span_y())
                                        < 0.20
                                }))
                    }) {
                        // A correction can quantize to the same map cell for several
                        // frames. Keep the motion keyframe so a slow departure from
                        // that cell continues to accumulate displacement.
                        let keep_reference = matches!(source, Some(MiniSource::Motion))
                            && self.pose.as_ref().is_some_and(|(p, _)| {
                                (p.cx, p.cy, p.span_x) == (lock.cx, lock.cy, lock.span_x)
                            });
                        self.last_fix = now;
                        self.recovery = None;
                        self.routes = vec![lock.route_idx];
                        self.pose = Some((lock, now));
                        if !keep_reference {
                            self.reference = Some((grid, now));
                            self.signature = Some(signature);
                        }
                        source = Some(MiniSource::Absolute);
                    }
                }
            }
        }
        // Consume an already delivered correction first: it was verified on
        // this frame and can prevent an unnecessary full-region restart.
        if source.is_none() && self.pose.is_some() {
            #[cfg(debug_assertions)]
            if std::env::var_os("DIA4_TRACE_HUD").is_some() {
                if let (Some((p, anchor)), Some((_, seen))) = (&self.pose, &self.reference) {
                    println!("HUD loss route={} anchor_ms={} observed_ms={} tab={} shift={:?} score={:.2} span={:.3} edge={} pending={}",
                        templates()[p.route_idx].id, anchor.elapsed().as_millis(), seen.elapsed().as_millis(),
                        self.tab.is_some(), shift_px, p.score, p.span_x,
                        !(0.0..=1.0).contains(&p.cx) || !(0.0..=1.0).contains(&p.cy), self.pending.is_some());
                }
            }
            let recovery = self
                .pose
                .take()
                .zip(self.reference.take())
                .zip(self.signature)
                .map(|(((p, _), (_, observed)), s)| (p, observed, s));
            let tab = self.tab.take();
            *self = Self::new(service, self.routes.clone(), None);
            self.tab = tab;
            self.recovery = recovery;
        }
        // While terrain motion is uncertain, give the correction worker
        // another chance before the 150ms display grace expires.
        let urgent = !crate::resources::light()
            && (matches!(source, Some(MiniSource::Held))
                || self
                    .pose
                    .as_ref()
                    .is_some_and(|(_, t)| !unchanged && t.elapsed() >= Duration::from_millis(700)));
        let interval = Duration::from_millis(match (&self.pose, &self.tab) {
            (Some(_), _) if urgent => 50,
            (Some(_), _) => 100,
            (None, Some(_))
                if !crate::resources::light()
                    && self.last_fix.elapsed() < Duration::from_millis(450) =>
            {
                90
            }
            (None, Some(_)) => 250,
            (None, None) => 45,
        });
        if self.pending.is_none() && self.submitted.is_none_or(|t| t.elapsed() >= interval) {
            let (reply, receiver) = mpsc::channel();
            let job = Request {
                generation: self.id,
                routes: self.routes.clone(),
                tab: self.tab.clone(),
                seed: self
                    .seed
                    .filter(|(_, t)| t.elapsed() < Duration::from_secs(3))
                    .map(|(p, _)| p),
                predicted: self.pose.as_ref().map(|(p, _)| p.clone()).or_else(|| {
                    // A search prior only. A new generation still needs both
                    // a measured candidate and confirmation on fresh pixels.
                    self.recovery
                        .as_ref()
                        .filter(|(_, t, _)| t.elapsed() < Duration::from_millis(900))
                        .map(|(p, _, _)| p.clone())
                }),
                frame: frame.clone(),
                captured: now,
                reply,
            };
            if service.send.try_send(job).is_ok() {
                self.pending = Some(receiver);
                self.submitted = Some(now);
            }
        }
        Some((self.pose.as_ref()?.0.clone(), source?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> (MiniLock, RgbaImage, (f32, f32)) {
        let idx = route_index("nahantu-kurast").unwrap();
        sample_at(idx, 0.38, -0.017)
    }

    fn sample_at(idx: usize, cx: f32, cy: f32) -> (MiniLock, RgbaImage, (f32, f32)) {
        let t = &templates()[idx];
        let p = MiniLock {
            route_idx: idx,
            cx,
            cy,
            span_x: 24. / t.w as f32,
            score: 1.,
            signed: 1.,
            source: TerrainSource::Luminance,
        };
        let atlas = minimap_context(idx).unwrap();
        let im = RgbaImage::from_fn(120, 120, |x, y| {
            let col = (p.cx * t.w as f32).round() as i32 + HUD_MARGIN - 12 + (x / 5) as i32;
            let row = (p.cy * t.h as f32).round() as i32 + HUD_MARGIN - 12 + (y / 5) as i32;
            let v = atlas.v[row as usize * atlas.w + col as usize] as u8;
            image::Rgba([v, v, v, 255])
        });
        let [x, y, w, h] = t.bounds;
        let global = (x + p.cx * w, y + p.cy * h);
        (p, im, global)
    }

    #[test]
    #[ignore = "full 255-view global HUD acquisition sweep"]
    fn global_sweep() {
        let mut hits = 0;
        let mut wrong = 0;
        let mut by_size = [0; 5];
        let mut times = Vec::new();
        for (idx, t) in templates()
            .iter()
            .enumerate()
            .filter(|(_, t)| t.id != OVERVIEW_ID)
        {
            let map = image::open(format!(
                "{}/resources/previews/{}.webp",
                env!("CARGO_MANIFEST_DIR"),
                t.id
            ))
            .unwrap()
            .into_rgba8();
            for (x, y) in [(0.3, 0.45), (0.48, 0.58), (0.7, 0.4)] {
                for frac in [0.056, 0.078, 0.13, 0.19, 0.24] {
                    let size = (map.width() as f32 * frac) as u32;
                    let crop = image::imageops::crop_imm(
                        &map,
                        (x * map.width() as f32) as u32 - size / 2,
                        (y * map.height() as f32) as u32 - size / 2,
                        size,
                        size,
                    );
                    let mut hud = image::imageops::resize(
                        &*crop,
                        144,
                        144,
                        image::imageops::FilterType::Triangle,
                    );
                    for (u, v, p) in hud.enumerate_pixels_mut() {
                        if (u as f32 - 72.).hypot(v as f32 - 72.) < 11. {
                            *p = image::Rgba([254; 4]);
                        }
                    }
                    let start = Instant::now();
                    let result =
                        discovery::find(&hud, || false).and_then(|m| discovery::confirm(&hud, &m));
                    times.push(start.elapsed().as_secs_f32() * 1000.);
                    if result.is_none() {
                        eprintln!("miss {idx} {x} {y} {frac}");
                    }
                    if let Some(m) = result {
                        let (u, v, s, _) = m.view_on_route(idx);
                        if (u - x).hypot((v - y) / t.aspect) / frac < 0.15
                            && (s / frac - 1.).abs() < 0.2
                        {
                            by_size[(times.len() - 1) % 5] += 1;
                            hits += 1;
                        } else {
                            wrong += 1;
                            eprintln!("wrong {} {} {} {} {:?}", t.id, x, y, frac, m);
                        }
                    }
                }
            }
        }
        eprintln!("first search {} ms", times[0]);
        times.sort_by(f32::total_cmp);
        eprintln!(
            "global hits {hits}/{} wrong {wrong} median {} ms p90 {} ms",
            times.len(),
            times[times.len() / 2],
            times[times.len() * 9 / 10]
        );
        eprintln!("by size {by_size:?}");
        assert_eq!(wrong, 0);
        assert_eq!(times.len(), 255);
        assert_eq!(hits, times.len());
    }

    #[test]
    #[ignore = "additional HUD positions, brightness, occlusion and decoys"]
    fn global_variants() {
        variants(false);
    }

    #[test]
    #[ignore = "crowded HUD acquisition with mixed-color icons"]
    fn global_crowded() {
        variants(true);
    }

    fn variants(crowded: bool) {
        let mut assisted = 0;
        let mut hits = 0;
        let mut total = 0;
        for (idx, t) in templates()
            .iter()
            .enumerate()
            .filter(|(_, t)| t.id != OVERVIEW_ID)
        {
            let map = image::load_from_memory(preview(&t.id).unwrap())
                .unwrap()
                .into_rgba8();
            let tab = tab_terrain::TabTerrain::capture(
                &map,
                &WorldLock {
                    route_idx: idx,
                    source: TerrainSource::Luminance,
                    f: 1.,
                    ox: 0.,
                    oy: 0.,
                    score: 1.,
                    signed: 1.,
                },
                idx,
            )
            .unwrap();
            for (x, y, frac) in [
                (0.34, 0.32, 0.072),
                (0.56, 0.69, 0.157),
                (0.68, 0.54, 0.214),
            ] {
                let size = (map.width() as f32 * frac) as u32;
                let crop = image::imageops::crop_imm(
                    &map,
                    (map.width() as f32 * x) as u32 - size / 2,
                    (map.height() as f32 * y) as u32 - size / 2,
                    size,
                    size,
                );
                let mut hud = image::imageops::resize(
                    &*crop,
                    180,
                    180,
                    image::imageops::FilterType::Triangle,
                );
                for (u, v, p) in hud.enumerate_pixels_mut() {
                    for channel in &mut p.0[..3] {
                        *channel = (*channel as f32 * 0.78 + 14.) as u8;
                    }
                    if (u as f32 - 90.).hypot(v as f32 - 90.) < 13.
                        || (u as f32 - 58.).hypot(v as f32 - 54.) < 6.
                    {
                        *p = image::Rgba([255, 210, 38, 255]);
                    }
                }
                if crowded {
                    for (u, v, p) in hud.enumerate_pixels_mut() {
                        for (x, y, r, color) in [
                            (48, 84, 10, [252, 242, 232]),
                            (114, 45, 9, [246, 164, 35]),
                            (123, 127, 12, [240, 65, 35]),
                            (79, 143, 8, [58, 175, 255]),
                            (150, 83, 9, [253, 250, 242]),
                        ] {
                            if u.abs_diff(x).pow(2) + v.abs_diff(y).pow(2) < r * r {
                                *p = image::Rgba([color[0], color[1], color[2], 255]);
                            }
                        }
                    }
                }
                total += 1;
                if let Some(m) = tab.locate(&hud, None, None) {
                    let (u, v, s, _) = m.view_on_route(idx);
                    assert!(
                        (u - x).hypot((v - y) / t.aspect) / frac < 0.15
                            && (s / frac - 1.).abs() < 0.2,
                        "wrong Tab {} {m:?}",
                        t.id
                    );
                    assisted += 1;
                }
                if let Some(m) =
                    discovery::find(&hud, || false).and_then(|p| discovery::confirm(&hud, &p))
                {
                    let (u, v, s, _) = m.view_on_route(idx);
                    assert!(
                        (u - x).hypot((v - y) / t.aspect) / frac < 0.15
                            && (s / frac - 1.).abs() < 0.2,
                        "wrong {} {x} {y} {m:?}",
                        t.id
                    );
                    hits += 1;
                }
            }
        }
        eprintln!("variants crowded={crowded} {hits}/{total} tab={assisted}/{total}");
        assert_eq!(hits, total);
        assert_eq!(assisted, total);
    }

    #[test]
    fn unrelated_images_are_not_regions() {
        for kind in 0..4 {
            let hud = RgbaImage::from_fn(144, 144, |x, y| {
                let shade = match kind {
                    0 => 30 + x,
                    1 => {
                        if (x / 12 + y / 12) % 2 == 0 {
                            40
                        } else {
                            100
                        }
                    }
                    2 => {
                        if x.abs_diff(y) < 9 {
                            180
                        } else {
                            40
                        }
                    }
                    _ => (x + y * 144).wrapping_mul(2654435761) >> 24,
                } as u8;
                image::Rgba([shade, shade, shade, 255])
            });
            assert!(discovery::find(&hud, || false).is_none(), "decoy {kind}");
            let mut marked = hud;
            add_markers(&mut marked);
            assert!(
                discovery::find(&marked, || false).is_none(),
                "marked decoy {kind}"
            );
        }
    }

    #[test]
    fn global_hud_without_tab() {
        let mut hits = 0;
        for (idx, t) in templates()
            .iter()
            .enumerate()
            .filter(|(_, t)| t.id != OVERVIEW_ID)
        {
            let (cx, cy) = t.path[0];
            let (p, frame, _) = sample_at(idx, cx, cy);
            let frame =
                image::imageops::resize(&frame, 144, 144, image::imageops::FilterType::Triangle);
            let start = Instant::now();
            let got = discovery::find(&frame, || false);
            eprintln!(
                "{} {:?} {:?}",
                t.id,
                start.elapsed(),
                got.as_ref().map(|m| (m.route_idx, m.score))
            );
            if let Some(m) = got {
                let (x, y, _, _) = m.view_on_route(idx);
                assert!(
                    ((x - cx) / p.span_x).hypot((y - cy) / p.span_y()) < 0.15,
                    "{}",
                    t.id
                );
                assert!(discovery::confirm(&frame, &m).is_some());
                hits += 1;
            }
        }
        assert_eq!(hits, 17);
    }

    #[test]
    fn discovery_rejects_menu_and_stale_jobs_and_locks_one_route() {
        let service = Corrections::new(None);
        let mut s = Session::new(&service, vec![], None);
        let blank = RgbaImage::from_pixel(144, 144, image::Rgba([46, 46, 46, 255]));
        let idx = route_index("nahantu-kurast").unwrap();
        let (x, y) = templates()[idx].path[0];
        let (pose, frame, _) = sample_at(idx, x, y);
        assert!(discovery::find(&blank, || false).is_none());
        assert!(discovery::find(&frame, || true).is_none());
        assert!(discovery::confirm(&blank, &pose).is_none());
        assert!(s.locate(&frame, &service).is_none());
        let start = Instant::now();
        loop {
            if let Some((lock, _)) = s.locate(&frame, &service) {
                assert_eq!(lock.route_idx, idx);
                assert_eq!(s.routes, vec![idx]);
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(4));
            std::thread::sleep(Duration::from_millis(10));
        }
        s.pose = None;
        s.last_fix = Instant::now() - Duration::from_secs(3);
        assert!(s.needs_reacquisition(false));
    }

    #[test]
    fn failed_confirmation_retries_once_without_publishing_or_spinning() {
        let (pose, _, _) = sample();
        let blank = RgbaImage::new(120, 120);
        let service = Corrections::new(None);
        let mut s = Session::new(&service, vec![], None);
        // Real discovery has decoded the atlas before sending a candidate.
        // Exclude first-use decoding from the retry interval under test.
        assert!(discovery::confirm(&blank, &pose).is_none());
        s.scan_signature = Some(terrain_signature(&blank, 0, 0));
        for retry in [true, false] {
            let (tx, rx) = mpsc::channel();
            tx.send(Some((pose.clone(), Instant::now(), false)))
                .unwrap();
            s.pending = Some(rx);
            s.submitted = Some(Instant::now());
            assert!(s.locate(&blank, &service).is_none());
            assert!(s.pending.is_none());
            s.submitted = Some(Instant::now() - Duration::from_secs(2));
            assert!(s.locate(&blank, &service).is_none());
            assert_eq!(s.pending.is_some(), retry);
            assert!(s.discovering());
        }
    }

    #[test]
    fn early_search_requires_loss_or_unconfirmed_tab_and_waits_for_pending_work() {
        let (pose, frame, _) = sample();
        let service = Corrections::new(None);
        let mut s = Session::new(&service, vec![pose.route_idx], None);
        s.last_fix = Instant::now() - Duration::from_millis(720);
        assert!(!s.needs_reacquisition(false));
        s.submitted = Some(s.last_fix);
        assert_eq!(s.needs_reacquisition(true), !crate::resources::light());
        assert!(!s.needs_reacquisition(false));
        s.recovery = Some((pose, s.last_fix, terrain_signature(&frame, 0, 0)));
        assert_eq!(s.needs_reacquisition(false), !crate::resources::light());
        let (_tx, rx) = mpsc::channel();
        s.pending = Some(rx);
        assert!(!s.needs_reacquisition(false));
        s.last_fix = Instant::now() - Duration::from_millis(810);
        assert_eq!(s.needs_reacquisition(false), !crate::resources::light());
        s.last_fix = Instant::now() - Duration::from_secs(2);
        assert!(s.needs_reacquisition(false));
    }

    #[test]
    fn each_route_recovers_a_seeded_reference_patch() {
        let mut checked = 0;
        for (idx, t) in templates()
            .iter()
            .enumerate()
            .filter(|(_, t)| t.id != OVERVIEW_ID)
        {
            let &(cx, cy) = t.path.first().expect("route path");
            let (p, frame, point) = sample_at(idx, cx, cy);
            assert!(routes_at(point).contains(&idx), "{}", t.id);
            let mut tracker = PinnedMinimapTracker::new(idx);
            tracker.seed_from_tab(point);
            let (result, _) = tracker.locate(&frame).expect(&t.id);
            assert!(
                (result.cx - p.cx).abs() < 0.025 && (result.cy - p.cy).abs() < 0.03,
                "{}",
                t.id
            );
            checked += 1;
        }
        assert_eq!(checked, 17);
    }

    #[test]
    fn route_candidates_use_player_position_including_border() {
        let (pose, _, point) = sample();
        assert!(routes_at(point).contains(&pose.route_idx));
        assert!(routes_at((-5., -5.)).is_empty());
        assert!(!routes_at(point).contains(&route_index(OVERVIEW_ID).unwrap()));
        let other = MiniLock {
            route_idx: route_index("skovos-east").unwrap(),
            ..pose.clone()
        };
        assert!(choose(vec![pose, other]).is_none());
    }

    #[test]
    fn landmark_requires_repeated_guide_confirmation_and_survives_restart() {
        let (pose, frame, point) = sample();
        let dir = std::env::temp_dir().join(format!(
            "dia4-landmark-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let root = Some(dir.clone());
        let route = pose.route_idx;
        let mut candidate = Candidate {
            tracker: PinnedMinimapTracker::new(route),
            landmarks: Landmarks::load(&root, route),
            trusted: 0,
            trusted_pose: None,
        };
        let (reply, _) = mpsc::channel();
        let mut job = Request {
            tab: None,
            generation: 1,
            routes: vec![route],
            seed: None,
            predicted: Some(pose.clone()),
            frame,
            captured: Instant::now(),
            reply,
        };
        for _ in 0..3 {
            candidate.learn(&job, &pose);
        }
        assert!(!dir.exists());
        job.seed = Some(point);
        for _ in 0..2 {
            candidate.learn(&job, &pose);
        }
        assert!(!dir.exists());
        candidate.learn(&job, &pose);
        let reopened = Landmarks::load(&root, route);
        let verified = reopened.recall(&job.frame).unwrap();
        assert!((verified.cx - pose.cx).abs() < 0.015);
        assert!(reopened.recall(&RgbaImage::new(120, 120)).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn single_pixel_motion_requires_a_unique_terrain_match() {
        let image = RgbaImage::from_fn(128, 128, |x, y| {
            let v = (x * 53 ^ y * 97 ^ (x * y * 13)) as u8;
            image::Rgba([v, v, v, 255])
        });
        let a = image::imageops::crop_imm(&image, 1, 1, 120, 120).to_image();
        let b = image::imageops::crop_imm(&image, 2, 0, 120, 120).to_image();
        assert_eq!(
            fine_motion(
                &b,
                &terrain_signature(&a, 0, 0),
                &terrain_signature(&b, 0, 0)
            ),
            Some((-1, 1))
        );
        let flat = RgbaImage::new(120, 120);
        assert_eq!(fine_motion(&flat, &[0; 100], &[0; 100]), None);
    }

    fn add_markers(frame: &mut RgbaImage) {
        for (x, y, p) in frame.enumerate_pixels_mut() {
            for (cx, cy, rgb) in [
                (34, 34, [233, 45, 38]),
                (84, 35, [237, 207, 123]),
                (37, 85, [250, 250, 250]),
            ] {
                if x.abs_diff(cx).pow(2) + y.abs_diff(cy).pow(2) <= 13 * 13 {
                    *p = image::Rgba([rgb[0], rgb[1], rgb[2], 255]);
                }
            }
        }
    }

    #[test]
    fn markers_do_not_reset_a_stationary_route_or_hide_its_first_step() {
        let (pose, frame, _) = sample();
        let service = Corrections::new(None);
        let mut session = Session::new(&service, vec![pose.route_idx], None);
        let now = Instant::now();
        session.last_change = now - Duration::from_secs(5);
        session.pose = Some((pose.clone(), now - Duration::from_secs(2)));
        session.signature = Some(terrain_signature(&frame, 0, 0));
        session.reference = Some((high_pass(&minimap_patch(&frame, MOTION_GRID), 4), now));
        let (_tx, rx) = mpsc::channel();
        session.pending = Some(rx);
        let mut marked = frame.clone();
        add_markers(&mut marked);
        let (still, source) = session
            .locate(&marked, &service)
            .expect("icons hid stationary route");
        assert!(matches!(source, MiniSource::Motion));
        assert_eq!((still.cx, still.cy), (pose.cx, pose.cy));
        assert!(session.stationary());
        let mut moved = RgbaImage::from_fn(120, 120, |x, y| *frame.get_pixel((x + 2).min(119), y));
        add_markers(&mut moved);
        let (step, source) = session
            .locate(&moved, &service)
            .expect("icons hid scrolling route");
        assert!(matches!(source, MiniSource::Motion));
        assert!((step.cx - pose.cx - 2. * pose.span_x / 120.).abs() < 0.00001);
        assert_eq!(step.cy, pose.cy);
    }

    #[test]
    fn dense_icons_during_slow_registration_still_track_pixel_motion() {
        let (pose, _, _) = sample();
        let frame = RgbaImage::from_fn(120, 120, |x, y| {
            let v = (x * 53 ^ y * 97 ^ (x * y * 13)) as u8;
            image::Rgba([v, v, v, 255])
        });
        let service = Corrections::new(None);
        let mut session = Session::new(&service, vec![pose.route_idx], None);
        let now = Instant::now();
        let anchor = now - Duration::from_millis(1050);
        session.pose = Some((pose.clone(), anchor));
        session.reference = Some((high_pass(&minimap_patch(&frame, MOTION_GRID), 4), now));
        session.signature = Some(terrain_signature(&frame, 0, 0));
        let mut moved = RgbaImage::from_fn(120, 120, |x, y| *frame.get_pixel((x + 2).min(119), y));
        for (x, y, p) in moved.enumerate_pixels_mut() {
            if (x < 44 || x > 77) && (y < 44 || y > 77) {
                *p = image::Rgba([240, 60, 45, 255]);
            }
        }
        let (found, source) = session.locate(&moved, &service).unwrap();
        assert!(matches!(source, MiniSource::Motion));
        assert!((found.cx - pose.cx - 2. * pose.span_x / 120.).abs() < 0.00001);
        assert_eq!(session.pose.as_ref().unwrap().1, anchor);
    }

    #[test]
    fn occluded_scroll_recovers_before_the_hold_expires() {
        let (pose, _, _) = sample();
        let frame = RgbaImage::from_fn(120, 120, |x, y| {
            let v = (x * 53 ^ y * 97 ^ (x * y * 13)) as u8;
            image::Rgba([v, v, v, 255])
        });
        let mut moved = RgbaImage::from_fn(120, 120, |x, y| *frame.get_pixel((x + 8).min(119), y));
        add_markers(&mut moved);
        let service = Corrections::new(None);
        let mut session = Session::new(&service, vec![pose.route_idx], None);
        let now = Instant::now();
        let anchor = now - Duration::from_millis(215);
        session.pose = Some((pose.clone(), anchor));
        session.reference = Some((
            high_pass(&minimap_patch(&frame, MOTION_GRID), 4),
            now - Duration::from_millis(159),
        ));
        session.signature = Some(terrain_signature(&frame, 0, 0));
        let (found, source) = session.locate(&moved, &service).unwrap();
        assert!(matches!(source, MiniSource::Motion));
        assert!((found.cx - pose.cx - 8. * pose.span_x / 120.).abs() < 0.00001);
        assert_eq!(session.pose.as_ref().unwrap().1, anchor);
    }

    #[test]
    fn markers_cannot_anchor_blank_or_unrelated_terrain() {
        let (_, mut original, _) = sample();
        add_markers(&mut original);
        let previous = terrain_signature(&original, 0, 0);
        let (_, other, _) = sample_at(route_index("skovos-east").unwrap(), 0.4, 0.4);
        for mut changed in [RgbaImage::new(120, 120), other] {
            add_markers(&mut changed);
            let current = terrain_signature(&changed, 0, 0);
            assert!(marker_motion(&changed, &previous, &current, 10).is_none());
        }
    }

    #[test]
    fn walking_after_a_long_stop_keeps_the_verified_origin() {
        let (pose, _, _) = sample();
        let service = Corrections::new(None);
        let mut session = Session::new(&service, vec![pose.route_idx], None);
        let image = RgbaImage::from_fn(128, 128, |x, y| {
            let v = (x * 53 ^ y * 97 ^ (x * y * 13)) as u8;
            image::Rgba([v, v, v, 255])
        });
        let a = image::imageops::crop_imm(&image, 1, 1, 120, 120).to_image();
        let b = image::imageops::crop_imm(&image, 2, 0, 120, 120).to_image();
        let now = Instant::now();
        session.last_change = now - Duration::from_secs(8);
        session.pose = Some((pose.clone(), now - Duration::from_secs(7)));
        session.signature = Some(terrain_signature(&a, 0, 0));
        session.reference = Some((high_pass(&minimap_patch(&a, MOTION_GRID), 4), now));
        let (_tx, rx) = mpsc::channel();
        session.pending = Some(rx);
        assert!(session.locate(&a, &service).is_some());
        let (p, source) = session.locate(&b, &service).unwrap();
        assert!(matches!(source, MiniSource::Motion));
        assert!((p.cx - pose.cx - pose.span_x / 120.).abs() < 0.00001);
    }

    #[test]
    fn hud_recovers_the_selected_route_near_its_edge_without_a_tab_arrow() {
        let (expected, frame, _) = sample();
        let service = Corrections::new(None);
        let mut session = Session::new(&service, vec![expected.route_idx], None);
        let deadline = Instant::now() + Duration::from_secs(4);
        let pose = loop {
            if let Some((pose, _)) = session.locate(&frame, &service) {
                break pose;
            }
            assert!(
                Instant::now() < deadline,
                "no HUD match at the edge of the selected route"
            );
            std::thread::sleep(Duration::from_millis(15));
        };
        assert_eq!(pose.route_idx, expected.route_idx);
        assert!((pose.cx - expected.cx).abs() < 0.02 && (pose.cy - expected.cy).abs() < 0.02);
    }

    #[test]
    fn identical_frames_reuse_only_a_recently_verified_pose() {
        let (pose, frame, point) = sample();
        let cs = Corrections::new(None);
        let now = Instant::now();
        let mut session = Session::new(&cs, vec![pose.route_idx], Some((point, now)));
        session.pose = Some((pose.clone(), now));
        session.reference = Some((high_pass(&minimap_patch(&frame, MOTION_GRID), 4), now));
        session.signature = Some(terrain_signature(&frame, 0, 0));
        session.last_change = now - Duration::from_millis(200);
        let (still, _) = session.locate(&frame, &cs).unwrap();
        assert_eq!((still.cx, still.cy), (pose.cx, pose.cy));
        assert!(session.stationary() && session.pending.is_none());
        session.pose.as_mut().unwrap().1 = now - Duration::from_millis(400);
        session.locate(&frame, &cs);
        assert!(session.pending.is_some());
        session.locate(&RgbaImage::new(frame.width(), frame.height()), &cs);
        assert!(!session.stationary());
    }

    #[test]
    fn stationary_hud_survives_registration_timeout_but_not_a_blank_frame() {
        let (pose, frame, _) = sample();
        let service = Corrections::new(None);
        let mut session = Session::new(&service, vec![pose.route_idx], None);
        let now = Instant::now();
        let old = now - Duration::from_secs(3);
        session.pose = Some((pose.clone(), old));
        session.reference = Some((high_pass(&minimap_patch(&frame, MOTION_GRID), 4), now));
        session.signature = Some(terrain_signature(&frame, 0, 0));
        let (_tx, rx) = mpsc::channel();
        session.pending = Some(rx);
        let (still, _) = session.locate(&frame, &service).unwrap();
        assert_eq!((still.cx, still.cy), (pose.cx, pose.cy));
        assert_eq!(session.pose.as_ref().unwrap().1, old);
        assert!(session
            .locate(&RgbaImage::new(120, 120), &service)
            .is_none());
    }

    #[test]
    fn fast_scroll_needs_full_terrain_confirmation_after_a_slow_correction() {
        let (pose, _, _) = sample();
        let terrain = RgbaImage::from_fn(216, 192, |x, y| {
            let v = ((x / 4 * 53 ^ y / 4 * 97 ^ (x / 4 * (y / 4) * 13)) % 182 + 35) as u8;
            image::Rgba([v, v, v, 255])
        });
        let frame = image::imageops::crop_imm(&terrain, 0, 0, 192, 192).to_image();
        let moved = image::imageops::crop_imm(&terrain, 12, 0, 192, 192).to_image();
        let svc = Corrections::new(None);
        let mut s = Session::new(&svc, vec![pose.route_idx], None);
        let now = Instant::now();
        let anchor = now - Duration::from_millis(1090);
        s.pose = Some((pose.clone(), anchor));
        s.reference = Some((high_pass(&minimap_patch(&frame, MOTION_GRID), 4), now));
        s.signature = Some(terrain_signature(&frame, 0, 0));
        let (found, source) = s.locate(&moved, &svc).expect("confirmed scroll");
        assert!(matches!(source, MiniSource::Motion));
        assert!((found.cx - pose.cx - 12. * pose.span_x / 192.).abs() < 0.00001);
        assert_eq!(s.pose.as_ref().unwrap().1, anchor);
        assert!(s.locate(&RgbaImage::new(192, 192), &svc).is_none());
    }

    #[test]
    fn fresh_local_match_bridges_motion_timeout() {
        let (pose, frame, _) = sample();
        let service = Corrections::new(None);
        let mut session = Session::new(&service, vec![pose.route_idx], None);
        let now = Instant::now();
        session.pose = Some((pose.clone(), now - Duration::from_secs(1)));
        session.reference = Some((high_pass(&minimap_patch(&frame, MOTION_GRID), 4), now));
        let (found, source) = session.locate(&frame, &service).unwrap();
        assert!(matches!(source, MiniSource::Absolute));
        assert_eq!(found.route_idx, pose.route_idx);
        assert!((found.cx - pose.cx).abs() < 0.01 && (found.cy - pose.cy).abs() < 0.01);
    }

    #[test]
    fn return_from_tab_requires_a_fresh_local_match_on_the_same_route() {
        let (pose, frame, _) = sample();
        let svc = Corrections::new(None);
        let mut old = Session::new(&svc, vec![pose.route_idx], None);
        let now = Instant::now();
        old.pose = Some((pose.clone(), now));
        old.reference = Some((high_pass(&minimap_patch(&frame, MOTION_GRID), 4), now));
        let hint = old.before_tab().unwrap();
        drop(old);
        let other = route_index("scosglen-marowen").unwrap();
        let mut wrong = Session::new(&svc, vec![other], None);
        assert!(wrong.resume(&frame, Some(hint.clone())).is_none());
        let mut new = Session::new(&svc, vec![pose.route_idx], None);
        let blank = RgbaImage::new(120, 120);
        assert!(new.resume(&blank, Some(hint.clone())).is_none());
        assert!(new
            .resume(&sample_at(other, 0.4, 0.4).1, Some(hint.clone()))
            .is_none());
        assert!(new
            .resume(&frame, Some((pose.clone(), now - Duration::from_secs(9))))
            .is_none());
        assert!(new.pose.is_none());
        let (verified, source) = new.resume(&frame, Some(hint)).unwrap();
        assert!(matches!(source, MiniSource::Absolute));
        assert_eq!(verified.route_idx, pose.route_idx);
        assert!(new.locate(&frame, &svc).is_some());
    }

    #[test]
    fn verified_hud_returns_on_first_clear_frame_after_cover_or_stall() {
        let (pose, frame, _) = sample();
        let service = Corrections::new(None);
        for cover in [true, false] {
            let mut s = Session::new(&service, vec![pose.route_idx], None);
            let old = Instant::now() - Duration::from_millis(260);
            s.pose = Some((pose.clone(), old));
            s.reference = Some((high_pass(&minimap_patch(&frame, MOTION_GRID), 4), old));
            s.signature = Some(terrain_signature(&frame, 0, 0));
            if cover {
                assert!(s.locate(&RgbaImage::new(120, 120), &service).is_none());
                assert!(s.pose.is_none());
            }
            let (found, source) = s.locate(&frame, &service).unwrap();
            assert!(matches!(source, MiniSource::Absolute));
            assert_eq!(found.route_idx, pose.route_idx);
            assert!((found.cx - pose.cx).abs() < 0.01 && (found.cy - pose.cy).abs() < 0.01);
        }
    }

    #[test]
    fn scroll_during_a_capture_gap_needs_a_new_absolute_measurement() {
        let (pose, frame, _) = sample();
        let (moved, shifted, _) = sample_at(pose.route_idx, pose.cx + pose.span_x / 12., pose.cy);
        let signature = terrain_signature(&frame, 0, 0);
        let next = terrain_signature(&shifted, 0, 0);
        assert!(!same_terrain(&signature, &next) && visible_terrain(&signature, &next).is_none());
        let service = Corrections::new(None);
        for (age, image, ok) in [
            (184, &shifted, true),
            (500, &shifted, false),
            (184, &RgbaImage::new(120, 120), false),
            (
                184,
                &sample_at(route_index("skovos-east").unwrap(), 0.5, 0.5).1,
                false,
            ),
        ] {
            let mut s = Session::new(&service, vec![pose.route_idx], None);
            let old = Instant::now() - Duration::from_millis(age);
            s.pose = Some((pose.clone(), old));
            s.reference = Some((high_pass(&minimap_patch(&frame, MOTION_GRID), 4), old));
            s.signature = Some(signature);
            let result = s.locate(image, &service);
            assert_eq!(result.is_some(), ok, "gap {age}ms");
            if let Some((lock, source)) = result {
                assert!(matches!(source, MiniSource::Absolute));
                assert!((lock.cx - moved.cx).abs() < 0.003 && lock.score >= 0.82);
            }
        }
    }

    #[test]
    fn expired_motion_discards_an_inflight_correction_even_on_similar_terrain() {
        let (pose, frame, point) = sample();
        let service = Corrections::new(None);
        let now = Instant::now();
        let mut session = Session::new(&service, vec![pose.route_idx], Some((point, now)));
        let original = session.id;
        session.reference = Some((
            high_pass(&minimap_patch(&frame, MOTION_GRID), 4),
            now - Duration::from_millis(220),
        ));
        session.pose = Some((pose.clone(), now));
        let (send, recv) = mpsc::channel();
        send.send(Some((pose, now, false))).unwrap();
        session.pending = Some(recv);
        assert!(session.locate(&frame, &service).is_none());
        assert_ne!(session.id, original);
        assert!(session.seed.is_none());
    }

    #[test]
    fn delayed_registration_cannot_publish_on_a_new_or_blank_hud() {
        let (pose, _, point) = sample();
        let service = Corrections::new(None);
        let previous = Session::new(
            &service,
            vec![pose.route_idx],
            Some((point, Instant::now())),
        );
        let (send, recv) = mpsc::channel();
        let mut session = Session::new(&service, vec![pose.route_idx], None);
        let id = session.id;
        drop(previous);
        assert_eq!(service.generation.load(Ordering::Acquire), id);
        send.send(Some((pose, Instant::now(), false))).unwrap();
        session.pending = Some(recv);
        assert!(session
            .locate(&RgbaImage::new(120, 120), &service)
            .is_none());
        drop(session);
        assert_ne!(service.generation.load(Ordering::Acquire), id);
    }
}
