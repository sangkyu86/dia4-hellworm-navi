//! Background auto-vision worker.
//!
//! Track moving terrain at 60 Hz and probe screen transitions on a separate cadence.

use crate::automatch::{self, session::{routes_at, Corrections, Session}, WORLD_ACCEPT};
use crate::overlay::{find_diablo_window, primary_screen_rect, WindowRectInfo};
use crate::vision::{capture_screen_roi, classify_from_image, minimap_rect_from_frame, NormRect};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use std::{path::PathBuf, sync::Arc};

#[path = "world_session.rs"]
mod world_session;
const MINIMAP_TICK: Duration = Duration::from_micros(16_667);
const HUD_RECHECK: Duration = Duration::from_millis(150);

fn default_visible() -> bool { true }

// Tracking coordinates are relative to the game client. A desktop translation
// changes the capture and display origins, not the minimap or its terrain.
fn tracking_layout(win: &WindowRectInfo, attached: bool) -> (i32, i32, bool) {
    (win.width, win.height, attached)
}

fn hold_for_snip(win: &WindowRectInfo, bars: (u32, u32), last: Option<&AutoVisionEvent>) -> bool {
    win.background == crate::overlay::Background::Snipping && last.is_some_and(|event| {
        let prior = &event.window;
        prior.can_track() && prior.x == win.x && prior.width == win.width
            && prior.y == win.y + bars.0 as i32
            && prior.height == win.height - (bars.0 + bars.1) as i32
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoConfig {
    pub enabled: bool,
    #[serde(default = "default_visible")]
    pub visible: bool,
    pub attach_to_diablo: bool,
    /// Route the user picked. If `auto_switch_route` is false, only this route is matched.
    pub preferred_route_id: Option<String>,
    #[serde(alias = "pinnedRouteId")]
    pub manual_route_id: Option<String>,
    pub auto_switch_route: bool,
    /// Optional user override of the minimap rect (normalized client coords)
    pub minimap_rect: Option<NormRect>,
}

impl Default for AutoConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            visible: true,
            attach_to_diablo: true,
            preferred_route_id: None,
            manual_route_id: None,
            auto_switch_route: true,
            minimap_rect: None,
        }
    }
}

pub struct WorkerShared {
    pub stopping: AtomicBool,
    pub config: Mutex<AutoConfig>,
    pub route_changed: AtomicBool,
    pub overlay_hwnd: AtomicIsize,
    /// Last game capture result, retained while the tray has focus.
    pub capture_status: std::sync::atomic::AtomicU8,
    pub bar_jitter: std::sync::atomic::AtomicU32,
    pub hud_losses: std::sync::atomic::AtomicU32,
    pub last_hud_gap_ms: std::sync::atomic::AtomicU32,
    pub thread: std::sync::OnceLock<std::thread::Thread>,
    pub republish: AtomicBool,
}

impl Default for WorkerShared {
    fn default() -> Self {
        Self {
            stopping: AtomicBool::new(false),
            config: Mutex::new(AutoConfig::default()),
            route_changed: AtomicBool::new(false),
            overlay_hwnd: AtomicIsize::new(0),
            capture_status: Default::default(),
            bar_jitter: Default::default(),
            hud_losses: Default::default(),
            last_hud_gap_ms: Default::default(),
            thread: Default::default(),
            republish: AtomicBool::new(false),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoWorldMatch {
    pub player_on_map: Option<(f32,f32)>,
    pub route_id: String,
    pub rect: NormRect,
    pub confidence: f32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoMiniMatch {
    pub route_id: String,
    pub confidence: f32,
    pub player_x: f32,
    pub player_y: f32,
    pub minimap_rect: NormRect,
    pub view_span_x: f32,
    pub view_span_y: f32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoVisionEvent {
    pub pinned_route_id: Option<String>,
    pub window: WindowRectInfo,
    pub screen_state: String,
    pub world_map: Option<AutoWorldMatch>,
    pub minimap: Option<AutoMiniMatch>,
    pub best_world_score: f32,
    pub best_minimap_score: f32,
    pub ocr_text: Option<String>,
    pub ocr_route_hint: Option<String>,
    pub searching: bool,
    pub status: String,
}

impl AutoMiniMatch {
    fn geometry(&self) -> (&str, NormRect, f32, f32, f32, f32) {
        (&self.route_id,self.minimap_rect,self.player_x,self.player_y,self.view_span_x,self.view_span_y)
    }
}

impl AutoVisionEvent {
    fn same_display(&self, other: &Self) -> bool {
        self.window == other.window && self.screen_state == other.screen_state
            && self.pinned_route_id == other.pinned_route_id && self.status == other.status
            && self.world_map == other.world_map
            && self.minimap.as_ref().map(AutoMiniMatch::geometry) == other.minimap.as_ref().map(AutoMiniMatch::geometry)
    }

    fn publish(&self, send: &impl Fn(Self), last: &mut Option<Self>) {
        if last.as_ref().is_none_or(|prev| !self.same_display(prev)) {
            send(self.clone());
            *last = Some(self.clone());
        }
    }
}

// The dungeon layer list survives neither closing Tab nor loading the HUD.
// Keep its last confirmed meaning until a later outdoor map is verified.
#[derive(Default)]
struct DungeonMap {
    hidden: bool,
    seen_this_opening: bool,
    clear_reads: u8,
}

impl DungeonMap {
    fn leave_map(&mut self) {
        self.seen_this_opening = false;
        self.clear_reads = 0;
    }

    fn observe_layers(&mut self, marker: Option<bool>) {
        match marker {
            Some(true) => {
                self.hidden = true;
                self.seen_this_opening = true;
                self.clear_reads = 0;
            }
            Some(false) => self.clear_reads = self.clear_reads.saturating_add(1),
            None => self.clear_reads = 0,
        }
    }

    fn confirm_outdoor_terrain(&mut self) {
        if !self.seen_this_opening && self.clear_reads >= 2 {
            self.hidden = false;
        }
    }
}

fn candidate_routes(cfg: &AutoConfig) -> Vec<usize> {
    let preferred = cfg.preferred_route_id.as_deref().and_then(automatch::route_index);
    let mut routes: Vec<_> = preferred.into_iter().collect();
    if cfg.auto_switch_route {
        routes.extend(automatch::templates().iter().enumerate().filter_map(|(i,t)|
            (Some(i) != preferred && t.id != automatch::OVERVIEW_ID).then_some(i)));
    }
    if let Some(i) = automatch::route_index(automatch::OVERVIEW_ID) {
        if !routes.contains(&i) { routes.push(i); }
    }
    routes
}
#[derive(Default)]
struct TabSelection {
    candidates: Vec<usize>,
    automatic: Option<usize>,
    player: Option<((f32, f32), Instant)>,
    verified_tab: Option<Instant>,
    hud: Option<(usize, Instant)>,
    terrain: Option<Arc<automatch::tab_terrain::TabTerrain>>,
}

impl TabSelection {
    fn recent_hud(&self, now: Instant) -> Option<usize> {
        self.hud.filter(|(_, t)| now.duration_since(*t) < Duration::from_secs(2)).map(|(i, _)| i)
    }

    fn open_map(&mut self, now: Instant) {
        // Carry route identity only. Zoom, pan and the player marker must
        // come from this Tab frame, never from a stale HUD transform.
        let automatic = self.recent_hud(now);
        *self = Self { automatic, ..Self::default() };
    }

    fn observe(&mut self, route: usize, preferred: Option<usize>, point: Option<(f32, f32)>, now: Instant) {
        self.verified_tab = Some(now);
        if let Some(point) = point {
            self.player = Some((point, now));
            self.candidates = routes_at(point);
            self.automatic = match self.candidates.as_slice() {
                [only] => Some(*only),
                routes if self.automatic.is_some_and(|id| routes.contains(&id)) => self.automatic,
                routes if routes.contains(&route) => Some(route),
                routes => preferred.filter(|id| routes.contains(id)),
            };
        } else if self.player.is_none() {
            // Tab can display a regional route even when the player arrow is off-screen.
            // Use that route as a HUD search candidate. Only HUD terrain can confirm it.
            let region = |&i: &usize| automatch::templates()[i].id != automatch::OVERVIEW_ID;
            self.candidates.clear();
            self.candidates.extend(Some(route).filter(region).or(preferred.filter(region)));
        }
    }

    fn capture_interrupted(&mut self, black_count: u8, now: Instant) {
        self.hud = None;
        if black_count >= 3 {
            // A sustained blackout can be a waypoint transition. Do not
            // restrict the next HUD scan to the region before the load.
            *self = Self::default();
        } else {
            self.leave_tab(false, now);
        }
    }

    fn leave_tab(&mut self, gameplay: bool, now: Instant) {
        if !gameplay && !self.verified_tab.is_some_and(|t| now.duration_since(t) < Duration::from_secs(2)) {
            // A missed HUD probe must not erase a confirmed route. Discard the
            // old position and require a fresh HUD match before drawing again.
            self.player = None;
            self.candidates.clear();
            self.verified_tab = None;
            if self.automatic.is_none() {
                self.terrain = None;
            }
        }
    }

    fn hud_routes(&self, manual: Option<usize>) -> Vec<usize> {
        // A manual route controls drawing. Localize on the player's terrain when
        // the Tab player is known to be outside the manually selected region.
        let local_manual = manual.filter(|i| self.player.is_none() || self.candidates.contains(i));
        local_manual.or(self.automatic).map(|i| vec![i]).unwrap_or_else(|| self.candidates.clone())
    }
}

pub fn spawn(shared: Arc<WorkerShared>, cache: Option<PathBuf>, send: impl Fn(AutoVisionEvent) + Send + 'static) -> std::io::Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new().name("d4-auto-vision".into())
        .spawn(move || run(shared, cache, send))
}

// Check full client frames only, avoiding black minimap corners and borders.
fn black_client(frame: &image::RgbaImage) -> bool {
    let (w, h) = frame.dimensions();
    w >= 64 && h >= 64 && (1..16).all(|i| (1..12).all(|j| {
        frame.get_pixel(w * i / 16, h * j / 12).0[..3].iter().all(|v| *v <= 5)
    }))
}

fn run(shared: Arc<WorkerShared>, cache: Option<PathBuf>, send: impl Fn(AutoVisionEvent)) {
    let _ = shared.thread.set(std::thread::current());
    let long_ago = Instant::now() - Duration::from_secs(60);
    let mut world = world_session::WorldSession::new();
    // Warm up template parsing off the UI thread
    let _ = automatch::templates();

    let corrections = Corrections::new(cache);
    let mut mini: Option<Session> = None;
    let mut before_tab = None;
    let mut selection = TabSelection::default();
    let mut map_open = false;
    let mut dungeon = DungeonMap::default();
    let mut last_layers = long_ago;
    let mut last_marker_scan = long_ago;
    let mut tracker_roi = None;
    let mut tracked_rect: Option<NormRect> = None;
    let mut last_full_capture = long_ago;
    let mut last_probe = long_ago;
    let mut probe_after_loss = false;
    let mut last_event = None;
    let mut last_pin = None;
    let mut last_client = None;
    let mut last_override = None;
    let mut was_active = false;
    let mut black_count = 0u8;
    let mut hud_gap = None;
    let mut bars = (0u32,0u32);
    let mut pending_bars = None;
    let mut first_view_check = true;
    let mut checked_memory = long_ago;
    while !shared.stopping.load(Ordering::Relaxed) {
        let tick_start = Instant::now();
        if !crate::resources::light() && checked_memory.elapsed() >= Duration::from_secs(5) {
            crate::resources::check_memory();
            checked_memory = tick_start;
        }
        let cfg = shared.config.lock().map(|c| c.clone()).unwrap_or_default();
        let overlay_hwnd = shared.overlay_hwnd.load(Ordering::Relaxed);
        let route_changed = shared.route_changed.swap(false, Ordering::Relaxed);
        if shared.republish.swap(false, Ordering::Relaxed) || route_changed { last_event = None; }

        let win = if cfg.attach_to_diablo {
            find_diablo_window(if overlay_hwnd != 0 { Some(overlay_hwnd) } else { None })
        } else {
            primary_screen_rect()
        };

        // The snipping surface contains a frozen/dimmed desktop. Keep the
        // previous display while selecting, but never register those pixels.
        if was_active && cfg.enabled && cfg.visible && !route_changed && cfg.attach_to_diablo
            && hold_for_snip(&win, bars, last_event.as_ref()) {
            std::thread::park_timeout(Duration::from_millis(100));
            continue;
        }
        let active = cfg.enabled && (!cfg.attach_to_diablo || win.can_track());
        let client = tracking_layout(&win, cfg.attach_to_diablo);
        let layout_changed = last_client != Some(client);
        let pin = cfg.manual_route_id.as_deref().and_then(automatch::route_index);
        if pin != last_pin || layout_changed || active != was_active || route_changed || cfg.minimap_rect != last_override {
            mini = None;
            before_tab = None;
            tracked_rect = None;
            last_pin = pin;
            last_override = cfg.minimap_rect;
        }
        if layout_changed || active != was_active || route_changed {
            black_count = 0;
            bars = (0,0);
            pending_bars = None;
            first_view_check = true;
            if !win.found { shared.capture_status.store(0, Ordering::Relaxed); }
            selection.hud = None;
            selection.player = None;
            selection.candidates.clear();
            selection.verified_tab = None;
            selection.terrain = None;
            map_open = false;
            last_marker_scan = long_ago;
            world.leave(false);
            dungeon.leave_map();
            last_layers = long_ago;
        }
        let standard = bars == (0,0) && i64::from(win.width) <= 2*i64::from(win.height)
            && 9*i64::from(win.width)>=16*i64::from(win.height);
        // A single early retry on an unresolved narrow client avoids tracking
        // the wrong crop for two seconds when the game is still fading in.
        let check_after = if pending_bars.is_some() || (first_view_check && bars == (0,0)) {
            HUD_RECHECK
        } else { Duration::from_secs(2) };
        let tracked_once = tracked_rect.is_some();
        let mut fast_rect = tracked_rect.take().filter(|_| standard || last_full_capture.elapsed() < check_after);
        if tracked_once && fast_rect.is_none() { first_view_check = false; }
        let probe_due = last_probe.elapsed() >= HUD_RECHECK || probe_after_loss;
        probe_after_loss = false;
        let mut ev = AutoVisionEvent {
            pinned_route_id: pin.or(selection.automatic).map(|i: usize| automatch::templates()[i].id.clone()),
            window: win.clone(),
            screen_state: "other".into(),
            world_map: None,
            minimap: None,
            best_world_score: 0.0,
            best_minimap_score: 0.0,
            ocr_text: None,
            ocr_route_hint: None,
            searching: false,
            status: String::new(),
        };

        last_client = Some(client);
        #[cfg(windows)]
        if was_active && !active {
            crate::vision::release_capture();
        }
        was_active = active;
        if !active {
            hud_gap = None;
            ev.status = if !cfg.enabled {
                "자동 계산 꺼짐".into()
            } else if !win.found {
                "Diablo IV 창을 찾는 중".into()
            } else {
                "Diablo IV 창이 가려졌거나 최소화됨".into()
            };
            if cfg.visible { ev.publish(&send,&mut last_event); }
            std::thread::park_timeout(Duration::from_millis(500));
            continue;
        }

        if !crate::resources::light() { automatch::terrain_index::warm_up(); }
        // Probe Tab and loading transitions without an entire client readback.
        let capture = (|| {
            let (w,h) = (win.width as u32,win.height as u32-bars.0-bars.1);
            let origin_y=win.y+bars.0 as i32;
            if let Some(rect) = fast_rect {
                if !probe_due {
                    let (x,y,s) = crate::vision::center_square(crate::vision::pixel_rect(w,h,&rect));
                    return capture_screen_roi(win.x+x as i32,origin_y+y as i32,s as i32,s as i32);
                }
                let probe = crate::vision::HudProbe::new(w,h,&rect);
                let (x,y,pw,ph) = probe.bounds;
                let img = capture_screen_roi(win.x+x as i32,origin_y+y as i32,pw as i32,ph as i32)?;
                last_probe = tick_start;
                if let Some(patch) = probe.gameplay_patch(&img) { return Ok(patch); }
                fast_rect = None;
            }
            last_probe = tick_start;
            last_full_capture = tick_start;
            capture_screen_roi(win.x,win.y,win.width,win.height)
        })();
        let capture = capture.and_then(|frame| {
            let frame = if fast_rect.is_none() {
                let measured = crate::vision::horizontal_bars(&frame);
                let stable = crate::vision::stable_bars(&frame, bars, measured);
                let detected = crate::vision::confirm_bars(bars, stable, &mut pending_bars);
                if detected != measured {
                    shared.bar_jitter.fetch_add(1, Ordering::Relaxed);
                }
                if detected != bars {
                    bars = detected;
                    before_tab = None;
                    mini = None;
                    world.leave(false);
                    map_open = false;
                    last_marker_scan = long_ago;
                    last_layers = long_ago;
                    selection.terrain = None;
                }
                crate::vision::trim_bars(frame,bars)
            } else { frame };
            if fast_rect.is_none() && black_client(&frame) {
                black_count = black_count.saturating_add(1);
                if black_count >= 3 {
                    #[cfg(windows)]
                    crate::vision::release_capture();
                    return Err("검은 화면 감지 · 창 모드와 게임 화면 확인".into());
                }
            } else {
                black_count = 0;
            }
            Ok(frame)
        });
        let frame = match capture {
            Ok(f) => {
                shared.capture_status.store(1, Ordering::Relaxed);
                Arc::new(f)
            }
            Err(e) => {
                shared.capture_status.store(if black_count >= 3 { 3 } else { 2 }, Ordering::Relaxed);
                mini = None;
                before_tab = None;
                selection.capture_interrupted(black_count, Instant::now());
                ev.pinned_route_id = pin.or(selection.automatic).map(|i| automatch::templates()[i].id.clone());
                map_open = false;
                world.leave(false);
                dungeon.leave_map();
                last_layers = long_ago;
                hud_gap = None;
                ev.status = format!("화면 캡처 실패: {e}");
                if cfg.visible { ev.publish(&send,&mut last_event); }
                std::thread::park_timeout(Duration::from_millis(500));
                continue;
            }
        };
        // Project into the measured viewport. Keep the raw client for the
        // final stale-window guard, including on negative monitor origins.
        ev.window.y += bars.0 as i32;
        ev.window.height -= (bars.0+bars.1) as i32;
        let screen_aspect = win.width.max(1) as f32 / ev.window.height.max(1) as f32;
        let state = if fast_rect.is_some() { "in_game".into() } else { classify_from_image(&frame) };
        ev.screen_state = state.clone();
        if state == "in_game" && cfg.attach_to_diablo {
            tracked_rect = Some(fast_rect.or(cfg.minimap_rect).unwrap_or_else(|| minimap_rect_from_frame(&frame)));
        }
        if state != "world_map" {
            map_open = false;
        }

        if state == "world_map" {
            // In the Korean dungeon map, the left floor selector lists
            // "세계 지도" above the dungeon floors. Its width scales with HUD height.
            let interval = if dungeon.hidden && !dungeon.seen_this_opening { 350 } else { 1500 };
            if !dungeon.seen_this_opening && last_layers.elapsed() >= Duration::from_millis(interval) {
                dungeon.observe_layers(crate::vision::dungeon_layers(&frame));
                last_layers = Instant::now();
            }
        } else {
            dungeon.leave_map();
            last_layers = long_ago;
        }

        if state == "other" || dungeon.hidden {
            before_tab = None;
        }
        if state == "world_map" && dungeon.seen_this_opening {
            mini = None;
            selection = TabSelection::default();
            world.leave(false);
            ev.status = "던전 · 미니맵 경로 숨김".into();
        } else if state == "world_map" {
            if let Some(session) = mini.take() {
                before_tab = session.before_tab();
            }
            let hud = selection.recent_hud(tick_start);
            let lock = world.locate_with_hud(&frame, &candidate_routes(&cfg), hud).cloned();
            ev.best_world_score = world.score;
            ev.searching = world.searching();
            ev.ocr_text = world.text.clone();
            ev.ocr_route_hint = world.hint.map(|i| automatch::templates()[i].id.clone());
            let verified = lock.is_some();
            if let Some(l) = lock.as_ref().or_else(|| world.held_pose()) {
                if verified { dungeon.confirm_outdoor_terrain(); }
                let (x, y, w, h) = l.rect(screen_aspect);
                let confidence = if verified { l.score } else { 0.0 };
                ev.best_world_score = confidence;
                let mut marker = None;
                if dungeon.hidden {
                    selection = TabSelection::default();
                } else if verified && confidence >= WORLD_ACCEPT {
                    // A brief Tab press or a spurious map classification can
                    // end before a new map is identified. Keep the HUD choice
                    // until a verified replacement is available.
                    if !map_open {
                        selection.open_map(tick_start);
                        map_open = true;
                    }
                    let marker_scan_due = last_marker_scan.elapsed() >= Duration::from_millis(250);
                    if marker_scan_due {
                        marker = crate::vision::tab_player_marker(&frame);
                        last_marker_scan = Instant::now();
                    }
                    let point = marker.and_then(|p| l.player_in_sanctuary(p, screen_aspect));
                    let preferred = cfg.preferred_route_id.as_deref().and_then(automatch::route_index);

                    selection.observe(l.route_idx, preferred, point, Instant::now());
                    let target = selection.hud_routes(pin).first().copied();
                    if let Some(id) = target {
                        if selection.terrain.as_ref().is_none_or(|t| !t.same_view(l, id)) {
                            selection.terrain = automatch::tab_terrain::TabTerrain::capture(&frame, l, id).map(Arc::new);
                        }
                    } else {
                        selection.terrain = None;
                    }
                }
                ev.world_map = Some(AutoWorldMatch {
                    player_on_map: marker,
                    route_id: automatch::templates()[l.route_idx].id.clone(),
                    rect: NormRect { x, y, width: w, height: h },
                    confidence,
                });
                ev.status = if verified { format!("전체 지도 정합됨 ({:.2})", l.score) }
                    else { "지도 위치 확인 중".into() };
            } else if ev.status.is_empty() {
                last_marker_scan = long_ago;
                ev.status = format!("전체 지도에서 순환로 탐색 중 (최고 {:.2})", ev.best_world_score);
            }
        } else {
            last_marker_scan = long_ago;
            if state != "in_game" { selection.hud = None; }
            selection.leave_tab(state == "in_game", Instant::now());
            world.leave(state == "in_game" && !dungeon.hidden);
            ev.status = if state == "in_game" { "Tab 지도 대기" } else { "로딩/메뉴 화면" }.into();
        }

        if state == "in_game" && dungeon.hidden {
            ev.status = "던전 · 미니맵 경로 숨김".into();
            mini = None;
            selection = TabSelection::default();
        } else if let Some(rect) = tracked_rect {
            if pin.is_none() && mini.as_ref().is_some_and(|s| {
                s.needs_reacquisition(selection.automatic.is_none() && selection.player.is_none())
            }) {
                // A portal or an old Tab seed must not keep searching one region forever.
                let terrain = selection.terrain.take();
                mini = Some(Session::new(&corrections, vec![], None).with_tab_terrain(terrain));
                selection = TabSelection::default();
            }
            if cfg.visible || pin.is_some() || mini.as_ref().is_some_and(|s| !s.discovering()) {
                let roi = crate::vision::pixel_rect(win.width as u32, ev.window.height as u32, &rect);
                if tracker_roi != Some(roi) {
                    mini = None;
                    tracker_roi = Some(roi);
                }
                let (x, y, side) = crate::vision::center_square(roi);
                let cropped;
                let patch = if fast_rect.is_some() {
                    frame.as_ref()
                } else {
                    cropped = image::imageops::crop_imm(frame.as_ref(), x, y, side, side).to_image();
                    &cropped
                };
                let tracker = mini.get_or_insert_with(|| {
                    Session::new(&corrections, selection.hud_routes(pin), selection.player)
                        .with_tab_terrain(selection.terrain.clone())
                });
                let found = tracker.resume(patch, before_tab.take())
                    .or_else(|| tracker.locate(patch, &corrections));
                if let Some((m, source)) = found {
                    // A newly opened Tab replaces the HUD entirely. Probe the
                    // next frame early instead of waiting for the 150ms cycle.
                    if matches!(source, automatch::MiniSource::Held) && !probe_due
                        && cfg.visible && fast_rect.is_some() && !crate::resources::light()
                        && last_probe.elapsed() >= Duration::from_millis(45) {
                        probe_after_loss = true;
                    }
                    if !matches!(source, automatch::MiniSource::Held) {
                        selection.hud = Some((m.route_idx, tick_start));
                    }
                    let idx = pin.unwrap_or(m.route_idx);
                    let (cx, cy, sx, sy) = m.view_on_route(idx);
                    if pin.is_none() { selection.automatic = Some(idx); }
                    ev.best_minimap_score = m.score;
                    ev.minimap = Some(AutoMiniMatch {
                        route_id: automatch::templates()[idx].id.clone(),
                        confidence: m.score, player_x: cx, player_y: cy, minimap_rect: rect,
                        view_span_x: sx * roi.2 as f32 / side as f32,
                        view_span_y: sy * roi.3 as f32 / side as f32,
                    });
                    // A change of tracking method is not a change in navigation state.
                    ev.status = "미니맵 경로 안내 중".into();
                } else {
                    ev.status = if tracker.discovering() {
                        "미니맵 자동 탐색 중 · Tab으로 위치 확인"
                    } else {
                        "고정 순환로에서 현재 위치 확인 중"
                    }.into();
                }
            }
        } else {
            mini = None;
        }
        ev.pinned_route_id = pin.or(selection.automatic).map(|idx| automatch::templates()[idx].id.clone());
        if cfg.attach_to_diablo && (ev.world_map.is_some() || ev.minimap.is_some()) {
            let now = find_diablo_window(Some(overlay_hwnd));
            if !now.can_track() ||
                (now.x, now.y, now.width, now.height) != (win.x, win.y, win.width, win.height) {
                // Do not spin on repeated rejected captures during a drag.
                if let Some(wait) = MINIMAP_TICK.checked_sub(tick_start.elapsed()) {
                    std::thread::park_timeout(wait);
                }
                continue;
            }
        }
        // Count only interruptions inside uninterrupted, visible gameplay.
        if !cfg.visible || state != "in_game" || dungeon.hidden || route_changed || layout_changed {
            hud_gap = None;
        } else if ev.minimap.is_some() {
            if let Some(start) = hud_gap.take() {
                let ms = tick_start.saturating_duration_since(start).as_millis();
                shared.last_hud_gap_ms.store(ms.min(u32::MAX as u128) as u32, Ordering::Relaxed);
            }
        } else if hud_gap.is_none() && last_event.as_ref().is_some_and(|e| e.minimap.is_some()) {
            hud_gap = Some(tick_start);
            shared.hud_losses.fetch_add(1, Ordering::Relaxed);
        }
        if cfg.visible { ev.publish(&send,&mut last_event); }

        let elapsed = tick_start.elapsed();
        let target = if ev.minimap.is_some() && mini.as_ref().is_some_and(Session::stationary) {
            Duration::from_millis(33)
        } else if ev.minimap.is_some() {
            MINIMAP_TICK
        } else if mini.as_ref().is_some_and(Session::discovering) {
            Duration::from_millis(80)
        } else if mini.is_some() {
            Duration::from_millis(45)
        } else if ev.world_map.is_some() || ev.searching {
            Duration::from_millis(83)
        } else if state == "world_map" {
            Duration::from_millis(250)
        } else {
            Duration::from_millis(500)
        };
        let target = if !cfg.visible {
            target.max(Duration::from_millis(125))
        } else if crate::resources::light() {
            let floor = if ev.minimap.is_some() && mini.as_ref().is_some_and(Session::stationary) {
                66
            } else if state == "world_map" { 100 } else { 33 };
            target.max(Duration::from_millis(floor))
        } else { target };
        if elapsed < target {
            std::thread::park_timeout(target - elapsed);
        }
    }
}

#[cfg(test)]
mod dungeon_tests {
    #[test]
    fn black_capture_requires_dark_interior() {
        let mut image = image::RgbaImage::new(1920, 1080);
        assert!(super::black_client(&image));
        image.put_pixel(960, 540, image::Rgba([0, 44, 0, 255]));
        assert!(!super::black_client(&image));
        assert!(!super::black_client(&image::RgbaImage::new(1, 1)));
    }
    use super::*;

    #[test]
    fn unchanged_minimap_skips_publication_but_movement_and_hiding_do_not() {
        let mut event = AutoVisionEvent {
            window: WindowRectInfo { found:true,is_foreground:true,background:Default::default(),x:0,y:0,width:1000,height:600,window_title:"Diablo IV".into() },
            pinned_route_id:Some("route".into()),screen_state:"in_game".into(),world_map:None,
            minimap:Some(AutoMiniMatch { route_id:"route".into(), confidence:0.82, player_x:0.2,
                player_y:0.3,minimap_rect:NormRect { x:0.8,y:0.02,width:0.15,height:0.15 },
                view_span_x:0.1,view_span_y:0.1 }),
            best_world_score:0.,best_minimap_score:0.82,ocr_text:None,ocr_route_hint:None,searching:false,status:"확인됨".into(),
        };
        let initial = event.clone();
        let mut moved = initial.clone();
        moved.window.x = -1200;
        moved.window.y = 58;
        assert_eq!(tracking_layout(&initial.window, true), tracking_layout(&moved.window, true));
        assert!(!initial.same_display(&moved));
        moved.window.height += 1;
        assert_ne!(tracking_layout(&initial.window, true), tracking_layout(&moved.window, true));
        event.minimap.as_mut().unwrap().confidence = 0.83;
        assert!(initial.same_display(&event));
        event.minimap.as_mut().unwrap().player_x += 0.001;
        assert!(!initial.same_display(&event));
        event.minimap = None;
        assert!(!initial.same_display(&event));
        let mut lost_focus = initial.clone();
        lost_focus.window.is_foreground = false;
        assert!(!initial.same_display(&lost_focus));
        let mut snip = lost_focus.window;
        assert!(!hold_for_snip(&snip, (0,0), Some(&initial)));
        snip.background = crate::overlay::Background::Snipping;
        snip.y -= 16;
        snip.height += 33;
        assert!(hold_for_snip(&snip, (16,17), Some(&initial)));
        assert!(!hold_for_snip(&snip, (16,17), None));
        snip.x += 1;
        assert!(!hold_for_snip(&snip, (16,17), Some(&initial)));
    }

    #[test]
    fn tab_to_hud_preserves_the_displayed_route_until_terrain_confirms_it() {
        let now = Instant::now();
        let region = automatch::route_index("dry-steppes-north").unwrap();
        let manual = automatch::route_index("nahantu-kurast").unwrap();
        let overview = automatch::route_index(automatch::OVERVIEW_ID).unwrap();
        for map in [region, overview] {
            let mut tab = TabSelection::default();
            tab.observe(map, Some(region), None, now);
            tab.leave_tab(false, now + Duration::from_millis(400));
            tab.leave_tab(true, now + Duration::from_millis(500));
            tab.leave_tab(false, now + Duration::from_millis(600));
            tab.leave_tab(true, now + Duration::from_millis(700));
            assert_eq!(tab.hud_routes(None), [region]);
            assert_eq!(tab.hud_routes(Some(manual)), [manual]);
            assert!(tab.automatic.is_none() && tab.player.is_none());
        }
        let mut tab = TabSelection::default();
        tab.observe(region, None, None, now);
        tab.leave_tab(false, now + Duration::from_secs(3));
        assert!(tab.hud_routes(None).is_empty());
        tab.observe(region, None, Some((-1., -1.)), now);
        tab.observe(region, None, None, now);
        assert!(tab.hud_routes(None).is_empty());
    }

    #[test]
    fn recent_hud_persists_on_tab_until_a_different_region_is_verified() {
        let now = Instant::now();
        let east = automatch::route_index("skovos-east").unwrap();
        let west = automatch::route_index("skovos-west").unwrap();
        let overview = automatch::route_index(automatch::OVERVIEW_ID).unwrap();
        let mut tab = TabSelection { hud: Some((west, now)), ..Default::default() };
        tab.open_map(now);
        tab.observe(overview, Some(east), None, now);
        assert_eq!(tab.automatic, Some(west));
        tab.observe(east, Some(east), Some((0.14524767, 0.8014047)), now);
        assert_eq!(tab.automatic, Some(west));
        tab.observe(east, None, Some((-1., -1.)), now);
        assert_eq!(tab.automatic, None);
        tab.hud = Some((east, now));
        tab.open_map(now + Duration::from_secs(3));
        assert_eq!(tab.automatic, None);
    }

    #[test]
    fn loading_releases_the_previous_region_but_a_single_miss_does_not() {
        let now = Instant::now();
        let route = automatch::route_index("scosglen-marowen").unwrap();
        let mut selection = TabSelection {
            automatic: Some(route), hud: Some((route, now)), candidates: vec![route],
            player: Some(((0.2, 0.3), now)), verified_tab: Some(now), ..Default::default()
        };
        selection.capture_interrupted(1, now);
        assert_eq!(selection.hud_routes(None), [route]);
        selection.capture_interrupted(3, now);
        assert!(selection.hud_routes(None).is_empty());
        assert!(selection.player.is_none() && selection.hud.is_none());
        assert_eq!(selection.hud_routes(Some(route)), [route]);
    }

    #[test]
    fn confirmed_route_survives_a_missed_hud_probe_without_reusing_position() {
        let now = Instant::now();
        let east = automatch::route_index("skovos-east").unwrap();
        let mut tab = TabSelection::default();
        tab.observe(east, None, Some((0.14524767, 0.8014047)), now);
        tab.leave_tab(false, now + Duration::from_secs(30));
        tab.leave_tab(true, now + Duration::from_secs(31));
        assert_eq!(tab.hud_routes(None), [east]);
        assert!(tab.player.is_none() && tab.candidates.is_empty());
    }

    #[test]
    fn overlapping_skovos_routes_keep_the_region_verified_on_tab() {
        let east = automatch::route_index("skovos-east").unwrap();
        let west = automatch::route_index("skovos-west").unwrap();
        let distant = automatch::route_index("nahantu-kurast").unwrap();
        let mut tab = TabSelection::default();
        tab.observe(east, Some(west), Some((0.14524767, 0.8014047)), Instant::now());
        assert!(tab.candidates.contains(&west));
        assert_eq!(tab.candidates.first(), Some(&east));
        assert_eq!(tab.hud_routes(None), [east]);
        assert_eq!(tab.hud_routes(Some(west)), [west]);
        assert_eq!(tab.hud_routes(Some(distant)), [east]);
    }

    #[test]
    fn dungeon_hides_until_a_later_confirmed_outdoor_map() {
        let mut d = DungeonMap::default();
        assert!(!d.hidden);
        d.observe_layers(Some(true));
        for _ in 0..2 { d.observe_layers(Some(false)); }
        d.confirm_outdoor_terrain();
        assert!(d.hidden);

        d.leave_map();
        assert!(d.hidden);
        d.observe_layers(Some(false));
        d.observe_layers(None);
        d.observe_layers(Some(false));
        d.confirm_outdoor_terrain();
        assert!(d.hidden);
        d.observe_layers(Some(false));
        assert!(d.hidden);
        d.confirm_outdoor_terrain();
        assert!(!d.hidden);
    }
}
