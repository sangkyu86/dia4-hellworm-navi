use crate::automatch::{self, WorldLock, WorldSearchResult, WORLD_ACCEPT, WORLD_MARGIN};
use crate::vision::{crop_norm, NormRect};
use image::RgbaImage;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, PartialEq)]
struct MapView {
    size: (u32, u32),
    terrain: [u8; 40 * 24],
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_tab_discards_a_late_result_and_cancels_the_job() {
        let mut session = WorldSession::new();
        let frame = Arc::new(RgbaImage::new(480, 320));
        let cancel = Arc::new(AtomicBool::new(false));
        let (reply, receive) = mpsc::channel();
        session.pending = Some(Pending {
            view: MapView::read(&frame),
            cancel: cancel.clone(),
            reply: receive,
        });
        session.leave(true);
        assert!(cancel.load(Ordering::Relaxed));
        assert!(reply
            .send(Reading {
                frame,
                terrain: None,
                label: None
            })
            .is_err());
        assert!(!session.searching());
    }

    #[test]
    fn preference_reordering_keeps_a_pending_search_but_restriction_cancels_it() {
        let frame = Arc::new(RgbaImage::new(480, 320));
        let mut session = WorldSession::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let (_reply, receive) = mpsc::channel();
        session.routes = vec![0, 1];
        session.pending = Some(Pending {
            view: MapView::read(&frame),
            cancel: cancel.clone(),
            reply: receive,
        });
        assert!(session.locate(&frame, &[1, 0]).is_none());
        assert!(!cancel.load(Ordering::Relaxed));
        session.locate(&frame, &[1]);
        assert!(cancel.load(Ordering::Relaxed));
    }

    #[test]
    fn a_shared_region_is_not_a_unique_route_hint() {
        assert_eq!(ocr_hint("나한투").len(), 2);
        assert_eq!(
            ocr_hint("쿠라스트 부두"),
            [automatch::route_index("nahantu-kurast").unwrap()]
        );
    }

    #[test]
    fn tab_uses_verified_hud_region_and_rejects_wrong_terrain() {
        let route = automatch::route_index("hawezar-wejinani").unwrap();
        let other = automatch::route_index("skovos-east").unwrap();
        let map = image::open(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/resources/previews/hawezar-wejinani.webp"
        ))
        .unwrap()
        .into_rgba8();
        let frame = Arc::new(image::imageops::resize(
            &map,
            800,
            450,
            image::imageops::FilterType::Triangle,
        ));
        let cancel = AtomicBool::new(false);
        let fast = automatch::world_from_hud(&frame, route, &cancel).expect("HUD lookup");
        assert_eq!(fast.best.route_idx, route);
        assert!(automatch::world_from_hud(&frame, other, &cancel).is_none());
        for hint in [route, other] {
            let mut session = WorldSession::new();
            let deadline = Instant::now() + Duration::from_secs(6);
            loop {
                if let Some(pose) = session.locate_with_hud(&frame, &[other, route], Some(hint)) {
                    assert_eq!(pose.route_idx, route);
                    break;
                }
                assert!(Instant::now() < deadline);
                std::thread::park_timeout(Duration::from_millis(10));
            }
        }
    }

    #[test]
    fn open_tab_tracks_off_centre_zoom_in_and_out_without_dropping_the_route() {
        use image::{imageops, Rgba};

        for (id, file, w, h) in [
            ("hawezar-wejinani", "hawezar-wejinani", 800u32, 450u32),
            (automatch::OVERVIEW_ID, "sanctuary", 1050, 450),
        ] {
            let route = automatch::route_index(id).unwrap();
            let map = image::open(format!(
                "{}/resources/previews/{file}.webp",
                env!("CARGO_MANIFEST_DIR")
            ))
            .unwrap()
            .into_rgba8();
            let mut session = WorldSession::new();
            for (step, scale) in [1.0f32, 1.22, 1.62, 1.12, 0.78, 1.32, 2.25, 3.8, 2.0, 1.05]
                .into_iter()
                .enumerate()
            {
                let width = (w as f32 * scale).round() as u32;
                let scaled = imageops::resize(
                    &map,
                    width,
                    width * map.height() / map.width(),
                    imageops::FilterType::Triangle,
                );
                let left = (w as f32 * (0.73 * (1.0 - scale) + 0.012 * step as f32)).round() as i64;
                let top = (h as f32 * (0.28 * (1.0 - scale) - 0.01 * step as f32)).round() as i64;
                let mut frame = RgbaImage::from_pixel(w, h, Rgba([18, 18, 18, 255]));
                imageops::overlay(&mut frame, &scaled, left, top);
                let frame = Arc::new(frame);
                if step == 0 {
                    let deadline = Instant::now() + Duration::from_secs(8);
                    while session.locate(&frame, &[route]).is_none() {
                        assert!(Instant::now() < deadline, "initial lock for {id}");
                        std::thread::park_timeout(Duration::from_millis(10));
                    }
                }
                let pose = session
                    .locate(&frame, &[route])
                    .unwrap_or_else(|| panic!("lost {id} at step {step}, scale {scale}"));
                assert_eq!(pose.route_idx, route);
                assert!(
                    (pose.f - scale).abs() < 0.04,
                    "{id}, step {step}, expected {scale}: {pose:?}"
                );
                assert!((pose.ox - left as f32 / w as f32).abs() < 0.025, "{pose:?}");
                assert!((pose.oy - top as f32 / h as f32).abs() < 0.035, "{pose:?}");
            }
        }
    }

    #[test]
    fn transient_miss_is_display_only_and_expires_or_clears_on_leaving_tab() {
        let route = automatch::route_index("skovos-east").unwrap();
        let frame = image::open(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/resources/previews/skovos-east.webp"
        ))
        .unwrap()
        .into_rgba8();
        let pose = automatch::search_world(&frame, &[route], 0).unwrap().best;
        let blank = Arc::new(RgbaImage::new(frame.width(), frame.height()));
        for gameplay in [true, false] {
            let mut session = WorldSession::new();
            session.routes.push(route);
            session.current = Some(Confirmed {
                pose: pose.clone(),
                view: MapView::read(&frame),
                verified: Instant::now(),
                distinct: true,
            });
            assert!(session.locate(&blank, &[route]).is_none());
            assert_eq!(session.held_pose().unwrap().route_idx, route);
            assert!(session.searching());
            session.current.as_mut().unwrap().verified -= DISPLAY_GRACE;
            assert!(session.held_pose().is_none());
            session.current.as_mut().unwrap().verified = Instant::now();
            session.leave(gameplay);
            assert!(
                session.held_pose().is_none() && session.previous.is_none() && !session.searching()
            );
        }
    }
}

impl MapView {
    fn read(frame: &RgbaImage) -> Self {
        let (w, h) = frame.dimensions();
        let terrain = std::array::from_fn(|i| {
            let x = ((8 + 2 * (i % 40)) as u32 * w) / 96;
            let y = ((7 + 2 * (i / 40)) as u32 * h) / 60;
            let [r, g, b, _] = frame.get_pixel(x, y).0;
            ((u16::from(r) + 2 * u16::from(g) + u16::from(b)) / 4) as u8
        });
        Self {
            size: (w, h),
            terrain,
        }
    }

    // Isolated animated icons can change between the submitted and live
    // captures. A compatible signature still requires a live terrain fit.
    fn compatible(&self, other: &Self) -> bool {
        self.size == other.size
            && self
                .terrain
                .iter()
                .zip(&other.terrain)
                .filter(|(a, b)| a.abs_diff(**b) > 8)
                .take(25)
                .count()
                < 25
    }
}

const WORLD_KEEP: f32 = 0.30;
const DISPLAY_GRACE: Duration = Duration::from_millis(250);

fn ocr_hint(text: &str) -> Vec<usize> {
    let norm = crate::ocr::normalize(text);
    let tpls = automatch::templates();
    // Waypoint name is the most specific hint
    let mut hits: Vec<usize> = tpls
        .iter()
        .enumerate()
        .filter(|(_, t)| {
            let wp = crate::ocr::normalize(&t.waypoint.replace("순간이동진", ""));
            wp.chars().count() >= 2 && norm.contains(&wp)
        })
        .map(|(i, _)| i)
        .collect();
    if hits.is_empty() {
        hits = tpls
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                let reg = crate::ocr::normalize(&t.region);
                !reg.is_empty() && norm.contains(&reg)
            })
            .map(|(i, _)| i)
            .collect();
    }
    hits
}

fn region_label(frame: &RgbaImage) -> RgbaImage {
    let ratio = frame.height() as f32 / frame.width() as f32;
    crop_norm(
        frame,
        &NormRect {
            x: 0.5 - 0.371 * ratio,
            y: 0.066,
            width: 0.082 * ratio,
            height: 0.069,
        },
    )
}

struct Reading {
    frame: Arc<RgbaImage>,
    terrain: Option<WorldSearchResult>,
    label: Option<(RgbaImage, Option<String>)>,
}

struct Request {
    hud: Option<usize>,
    frame: Arc<RgbaImage>,
    routes: Vec<usize>,
    cancel: Arc<AtomicBool>,
    reply: mpsc::Sender<Reading>,
}

struct Pending {
    view: MapView,
    cancel: Arc<AtomicBool>,
    reply: Receiver<Reading>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

struct Confirmed {
    pose: WorldLock,
    view: MapView,
    verified: Instant,
    distinct: bool,
}

pub(super) struct WorldSession {
    send: SyncSender<Request>,
    pending: Option<Pending>,
    current: Option<Confirmed>,
    previous: Option<Confirmed>,
    velocity: Option<(f32, f32)>,
    misses: u8,
    rejected: Option<(MapView, Instant, Arc<RgbaImage>)>,
    routes: Vec<usize>,
    pub score: f32,
    pub text: Option<String>,
    pub hint: Option<usize>,
}

impl WorldSession {
    pub fn new() -> Self {
        let (send, recv) = mpsc::sync_channel::<Request>(1);
        let owner = std::thread::current();
        std::thread::Builder::new()
            .name("d4-tab-registration".into())
            .spawn(move || {
                let mut last_label = None;
                while let Ok(job) = recv.recv() {
                    let terrain = job
                        .hud
                        .and_then(|route| automatch::world_from_hud(&job.frame, route, &job.cancel))
                        .or_else(|| {
                            automatch::search_world_cancellable(
                                &job.frame,
                                &job.routes,
                                0,
                                &job.cancel,
                            )
                        });
                    if job.cancel.load(Ordering::Relaxed) {
                        continue;
                    }
                    let ambiguous = terrain.as_ref().is_some_and(|r| {
                        r.best.score >= WORLD_ACCEPT && r.best.score - r.runner_up < WORLD_MARGIN
                    });
                    let label = ambiguous.then(|| {
                        let image = region_label(&job.frame);
                        if last_label
                            .as_ref()
                            .is_none_or(|(previous, _)| previous != &image)
                        {
                            let text = crate::ocr::recognize_korean(&image);
                            last_label = Some((image.clone(), text));
                        }
                        (image, last_label.as_ref().and_then(|(_, t)| t.clone()))
                    });
                    if job
                        .reply
                        .send(Reading {
                            frame: job.frame,
                            terrain,
                            label,
                        })
                        .is_ok()
                    {
                        owner.unpark();
                    }
                }
            })
            .expect("Tab map registration worker");
        Self {
            send,
            pending: None,
            current: None,
            previous: None,
            velocity: None,
            misses: 0,
            rejected: None,
            routes: Vec::new(),
            score: 0.,
            text: None,
            hint: None,
        }
    }

    pub fn leave(&mut self, gameplay: bool) {
        self.velocity = None;
        self.pending = None;
        if let Some(last) = self.current.take() {
            self.previous =
                (gameplay && self.misses == 0 && last.distinct && last.pose.score >= WORLD_ACCEPT)
                    .then_some(last);
        }
        if !gameplay {
            self.previous = None;
        }
        self.misses = 0;
        self.rejected = None;
        self.score = 0.;
        self.text = None;
        self.hint = None;
    }

    pub fn searching(&self) -> bool {
        self.pending.is_some()
    }

    /// Display only. A missed frame cannot confirm an outdoor map or anchor the HUD.
    pub fn held_pose(&self) -> Option<&WorldLock> {
        self.current
            .as_ref()
            .filter(|last| self.misses > 0 && last.verified.elapsed() <= DISPLAY_GRACE)
            .map(|last| &last.pose)
    }

    #[cfg(test)]
    pub fn locate(&mut self, frame: &Arc<RgbaImage>, routes: &[usize]) -> Option<&WorldLock> {
        self.locate_with_hud(frame, routes, None)
    }

    pub fn locate_with_hud(
        &mut self,
        frame: &Arc<RgbaImage>,
        routes: &[usize],
        hud: Option<usize>,
    ) -> Option<&WorldLock> {
        if self.routes != routes {
            // Pinning a recognized route puts it first on the next UI update.
            // The pending comparison still covers exactly the same candidates.
            if self.routes.len() != routes.len() || routes.iter().any(|r| !self.routes.contains(r))
            {
                self.leave(false);
            }
            self.routes = routes.to_vec();
        }
        let view = MapView::read(frame);
        let track =
            |p: &WorldLock| automatch::track_world(frame, p, if p.signed >= 0. { 1 } else { -1 });
        if let Some(last) = self.current.as_mut() {
            if self.misses == 0
                && last.view == view
                && last.verified.elapsed() < Duration::from_secs(1)
            {
                return self.current.as_ref().map(|l| &l.pose);
            }
            let sign = if last.pose.signed >= 0. { 1 } else { -1 };
            let velocity = self
                .velocity
                .take()
                .filter(|_| last.verified.elapsed() < Duration::from_millis(220));
            if let Some(pose) = automatch::track_predicted(frame, &last.pose, sign, velocity)
                .filter(|p| p.score >= WORLD_KEEP)
            {
                let delta = (pose.ox - last.pose.ox, pose.oy - last.pose.oy);
                self.velocity = (pose.f == last.pose.f
                    && delta != (0., 0.)
                    && self.misses == 0
                    && last.verified.elapsed() < Duration::from_millis(220))
                .then_some(delta);
                last.pose = pose;
                last.view = view;
                last.verified = Instant::now();
                self.misses = 0;
                self.pending = None;
                self.rejected = None;
                return self.current.as_ref().map(|l| &l.pose);
            }
            self.misses = self.misses.saturating_add(1);
            if self.misses >= 3 && last.verified.elapsed() > DISPLAY_GRACE {
                self.current = None;
                self.misses = 0;
            }
        }
        if let Some(last) = self
            .previous
            .take()
            .filter(|l| l.verified.elapsed() < Duration::from_secs(10) && l.view.compatible(&view))
        {
            if let Some(pose) = track(&last.pose).filter(|p| p.score >= WORLD_ACCEPT) {
                self.current = Some(Confirmed {
                    pose,
                    view,
                    verified: Instant::now(),
                    distinct: true,
                });
                return self.current.as_ref().map(|l| &l.pose);
            }
        }
        if self
            .pending
            .as_ref()
            .is_some_and(|p| !p.view.compatible(&view))
        {
            self.pending = None;
        }
        if let Some(job) = &self.pending {
            match job.reply.try_recv() {
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => self.pending = None,
                Ok(reading) => {
                    self.pending = None;
                    self.text = reading
                        .label
                        .filter(|(image, _)| *image == region_label(frame))
                        .and_then(|(_, text)| text);
                    self.hint = self.text.as_deref().and_then(|t| {
                        let routes = ocr_hint(t);
                        if let [one] = routes.as_slice() {
                            Some(*one)
                        } else {
                            None
                        }
                    });
                    if let Some(r) = reading.terrain {
                        self.score = r.best.score;
                        let distinct = r.best.score - r.runner_up >= WORLD_MARGIN;
                        if r.best.score >= WORLD_ACCEPT
                            && (distinct || self.hint == Some(r.best.route_idx))
                        {
                            if let Some(pose) = track(&r.best).filter(|p| p.score >= WORLD_ACCEPT) {
                                self.current = Some(Confirmed {
                                    pose,
                                    view,
                                    verified: Instant::now(),
                                    distinct,
                                });
                                self.misses = 0;
                                return self.current.as_ref().map(|l| &l.pose);
                            }
                        }
                    }
                    self.rejected = Some((view, Instant::now(), reading.frame));
                    return None;
                }
            }
        }
        if self.rejected.as_ref().is_some_and(|(old, time, capture)| {
            old.compatible(&view) && (time.elapsed() < Duration::from_secs(3) || frame == capture)
        }) {
            return None;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let (reply, recv) = mpsc::channel();
        if self
            .send
            .try_send(Request {
                hud: hud.filter(|id| routes.contains(id)),
                frame: Arc::clone(frame),
                routes: routes.to_vec(),
                cancel: cancel.clone(),
                reply,
            })
            .is_ok()
        {
            self.rejected = None;
            self.text = None;
            self.hint = None;
            self.score = 0.;
            self.pending = Some(Pending {
                view,
                cancel,
                reply: recv,
            });
        }
        None
    }
}
