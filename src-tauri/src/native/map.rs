use super::{
    canvas::{Bounds, Canvas, Preview},
    data::{self, Atlas, Options, Point, Route},
};
#[cfg(test)]
mod tests;
use dia4_overlay_lib::{vision::NormRect, worker::AutoVisionEvent};
use std::io;
use windows_sys::Win32::{
    Foundation::HWND,
    Graphics::GdiPlus::PointF,
    UI::WindowsAndMessaging::{ShowWindow, SW_HIDE, SW_SHOWNOACTIVATE},
};
const EDGE: u32 = 0xff0b1319;
const GOLD: u32 = 0xffffd032;
const WHITE: u32 = 0xffffffff;
fn p(x: f32, y: f32) -> PointF {
    PointF { X: x, Y: y }
}
fn rect(x: f32, y: f32, width: f32, height: f32) -> NormRect {
    NormRect {
        x,
        y,
        width,
        height,
    }
}

#[derive(Clone, PartialEq)]
enum Artwork {
    World {
        frame: NormRect,
        all: bool,
        preview: bool,
    },
    Mini {
        x: f32,
        y: f32,
        sx: f32,
        sy: f32,
    },
}
#[derive(Clone, PartialEq)]
pub struct Scene {
    bounds: Bounds,
    art: Artwork,
    selected: usize,
    show_extra: bool,
}

impl Scene {
    pub fn from_event(
        atlas: &Atlas,
        e: &AutoVisionEvent,
        selected: usize,
        pin: Option<usize>,
        opt: &Options,
        opened: bool,
        visible: bool,
    ) -> Option<Self> {
        let win = &e.window;
        if !visible || !win.found || (!opened && !win.is_foreground) {
            return None;
        }
        let (w, h) = (win.width as f32, win.height as f32);
        let (frame, art, selected) = if e.screen_state == "in_game" {
            let m = e.minimap.as_ref()?;
            let route = atlas.index(&m.route_id)?;
            if pin != Some(route) || m.view_span_x <= 0. || m.view_span_y <= 0. {
                return None;
            }
            (
                m.minimap_rect,
                Artwork::Mini {
                    x: m.player_x,
                    y: m.player_y,
                    sx: m.view_span_x,
                    sy: m.view_span_y,
                },
                route,
            )
        } else {
            let target = if opt.sanctuary {
                "sanctuary-overview"
            } else {
                &atlas.routes[selected].id
            };
            let f = if e.screen_state == "world_map" {
                atlas.frame(e.world_map.as_ref()?, target)?
            } else {
                return None;
            };
            (
                f,
                Artwork::World {
                    frame: f,
                    all: opt.sanctuary,
                    preview: false,
                },
                selected,
            )
        };
        if ![frame.x, frame.y, frame.width, frame.height]
            .iter()
            .all(|n| n.is_finite())
            || frame.width <= 0.
            || frame.height <= 0.
        {
            return None;
        }
        // Keep the full fixed-size dot at a map edge, clipped to the game client.
        let (extent, pad) = match art {
            Artwork::World { .. } if opt.hide_extra => (frame, 10.),
            Artwork::World { all, .. } => (sanctuary_frame(atlas, selected, all, frame), 10.),
            Artwork::Mini { .. } => (frame, 0.),
        };
        let x = (extent.x * w - pad).floor().clamp(0., w) as i32;
        let y = (extent.y * h - pad).floor().clamp(0., h) as i32;
        let right = ((extent.x + extent.width) * w + pad).ceil().clamp(0., w) as i32;
        let bottom = ((extent.y + extent.height) * h + pad).ceil().clamp(0., h) as i32;
        if right <= x || bottom <= y {
            return None;
        }
        let art = match art {
            Artwork::World { all, preview, .. } => Artwork::World {
                frame: rect(
                    frame.x * w - x as f32,
                    frame.y * h - y as f32,
                    frame.width * w,
                    frame.height * h,
                ),
                all,
                preview,
            },
            other => other,
        };
        Some(Self {
            bounds: Bounds {
                x: win.x + x,
                y: win.y + y,
                w: right - x,
                h: bottom - y,
            },
            art,
            selected,
            show_extra: !opt.hide_extra,
        })
    }
}

#[derive(Default)]
pub struct Renderer {
    last: Option<Scene>,
    surface: Option<Canvas>,
    preview: Option<(String, Preview)>,
}
impl Renderer {
    pub fn update(&mut self, hwnd: HWND, atlas: &Atlas, scene: Option<Scene>) -> io::Result<()> {
        if self.last == scene {
            return Ok(());
        }
        let Some(s) = scene else {
            unsafe {
                ShowWindow(hwnd, SW_HIDE);
            }
            if dia4_overlay_lib::resources::light() {
                self.surface = None;
            }
            self.last = None;
            return Ok(());
        };
        self.render(atlas, &s)?;
        self.surface.as_ref().unwrap().present(hwnd, s.bounds)?;
        unsafe {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        self.last = Some(s);
        Ok(())
    }

    pub fn paint_desktop(
        &mut self,
        dc: windows_sys::Win32::Graphics::Gdi::HDC,
        atlas: &Atlas,
        selected: usize,
        all: bool,
        show_extra: bool,
        width: i32,
        height: i32,
    ) -> io::Result<()> {
        if width <= 0 || height <= 0 {
            return Ok(());
        }
        let (w, h) = (width, height);
        let bounds = Bounds { x: 0, y: 0, w, h };
        let scene = Scene {
            bounds,
            selected,
            show_extra,
            art: Artwork::World {
                frame: rect(0., 0., w as f32, h as f32),
                all,
                preview: true,
            },
        };
        if self.last.as_ref() != Some(&scene) {
            self.render(atlas, &scene)?;
            self.last = Some(scene);
        }
        self.surface
            .as_ref()
            .unwrap()
            .copy_to(dc, bounds.x, bounds.y)
    }

    fn render(&mut self, atlas: &Atlas, s: &Scene) -> io::Result<()> {
        let b = s.bounds;
        if !self
            .surface
            .as_ref()
            .is_some_and(|c| c.w == b.w && c.h == b.h)
        {
            self.surface = None;
            self.surface = Some(Canvas::new(b.w, b.h)?);
        }
        let c = self.surface.as_ref().unwrap();
        let route = &atlas.routes[s.selected];
        match s.art {
            Artwork::World {
                frame,
                all,
                preview,
            } => {
                let h = (1200.
                    / if all {
                        atlas.sanctuary_aspect_ratio
                    } else {
                        route.aspect_ratio
                    })
                .round();
                c.begin(frame.width / 1200., frame.height / h, frame.x, frame.y)?;
                if preview {
                    let id = if all { "sanctuary" } else { &route.id };
                    if self.preview.as_ref().is_none_or(|(key, _)| key != id) {
                        let bytes = data::preview(id)
                            .ok_or_else(|| io::Error::other("지도 이미지가 없습니다"))?;
                        self.preview = Some((id.into(), Preview::load(bytes)?));
                    }
                    c.background(&self.preview.as_ref().unwrap().1, 1200., h);
                }
                world(c, atlas, s.selected, all, h);
                c.screen_coordinates()?;
                if s.show_extra {
                    extra_points(c, atlas, s.selected, all, frame);
                }
                world_points(c, atlas, s.selected, all, frame);
            }
            Artwork::Mini { x, y, sx, sy } => {
                c.begin(b.w as f32 / 240., b.h as f32 / 240., 0., 0.)?;
                c.clip_minimap()?;
                mini(
                    c,
                    route,
                    rect(
                        120. - 240. * x / sx,
                        120. - 240. * y / sy,
                        240. / sx,
                        240. / sy,
                    ),
                );
            }
        }
        Ok(())
    }
}

fn path(route: &Route, frame: NormRect) -> Vec<PointF> {
    let mut pts: Vec<_> = route.path_vertices.iter().map(|p| p.at(frame)).collect();
    if route.is_loop && !pts.is_empty() {
        pts.push(pts[0]);
    }
    pts
}
fn outlined(c: &Canvas, pts: &[PointF], outer: f32, inner: f32, color: u32) {
    c.line(pts, EDGE, outer);
    c.line(pts, color, inner);
}
fn oriented(origin: PointF, dx: f32, dy: f32, x: f32, y: f32) -> PointF {
    p(origin.X + dx * x - dy * y, origin.Y + dy * x + dx * y)
}

fn world(c: &Canvas, atlas: &Atlas, selected: usize, all: bool, h: f32) {
    let full = rect(0., 0., 1200., h);
    if all {
        for (i, r) in atlas.routes.iter().enumerate() {
            let b = r.bounds_in_sanctuary;
            let region = rect(b.x * 1200., b.y * h, b.width * 1200., b.height * h);
            let pts = path(r, region);
            c.polygon(
                &pts,
                if i == selected {
                    0x20facc15
                } else {
                    0x09facc15
                },
            );
            outlined(
                c,
                &pts,
                5.5,
                3.,
                if i == selected { 0xfffde047 } else { GOLD },
            );
        }
        return;
    }
    let r = &atlas.routes[selected];
    let pts = path(r, full);
    outlined(c, &pts, 8.5, 4.6, GOLD);
}

fn sanctuary_frame(atlas: &Atlas, selected: usize, all: bool, frame: NormRect) -> NormRect {
    if all {
        return frame;
    }
    let b = atlas.routes[selected].bounds_in_sanctuary;
    let w = frame.width / b.width;
    let h = frame.height / b.height;
    rect(frame.x - b.x * w, frame.y - b.y * h, w, h)
}

fn extra_points(c: &Canvas, atlas: &Atlas, selected: usize, all: bool, frame: NormRect) {
    let full = sanctuary_frame(atlas, selected, all, frame);
    let route = &atlas.routes[selected].id;
    for site in &atlas.hellworm_sites {
        let on_route = if all {
            !site.route_ids.is_empty()
        } else {
            site.route_ids.contains(route)
        };
        if on_route {
            continue;
        }
        let q = site.point.at(full);
        if q.X >= -5. && q.Y >= -5. && q.X < c.w as f32 + 5. && q.Y < c.h as f32 + 5. {
            c.dot(q, if all { 2.4 } else { 3.3 }, 0xff5eead4, EDGE, 1.4);
        }
    }
}

// The frame is in surface pixels, including the offset of a cropped or panned map.
fn world_points(c: &Canvas, atlas: &Atlas, selected: usize, all: bool, frame: NormRect) {
    if all {
        for route in &atlas.routes {
            let b = route.bounds_in_sanctuary;
            let region = rect(
                frame.x + b.x * frame.width,
                frame.y + b.y * frame.height,
                b.width * frame.width,
                b.height * frame.height,
            );
            for point in &route.route_points {
                c.dot(point.at(region), 3.2, 0xffffde63, EDGE, 1.3);
            }
        }
    } else {
        if let Some(wp) = atlas.routes[selected].waypoint_pos {
            let q = wp.at(frame);
            let diamond = [
                p(q.X, q.Y - 8.),
                p(q.X + 8., q.Y),
                p(q.X, q.Y + 8.),
                p(q.X - 8., q.Y),
                p(q.X, q.Y - 8.),
            ];
            c.polygon(&diamond, 0xff60a5fa);
            c.line(&diamond, EDGE, 2.);
            c.dot(q, 2., EDGE, 0, 0.);
        }
        for point in &atlas.routes[selected].route_points {
            c.dot(point.at(frame), 5.2, WHITE, EDGE, 2.2);
        }
    }
}

fn closest(a: PointF, b: PointF, q: PointF) -> PointF {
    let (dx, dy) = (b.X - a.X, b.Y - a.Y);
    let d = dx * dx + dy * dy;
    let t = if d > 0. {
        (((q.X - a.X) * dx + (q.Y - a.Y) * dy) / d).clamp(0., 1.)
    } else {
        0.
    };
    p(a.X + t * dx, a.Y + t * dy)
}
fn intersects_hud(a: PointF, b: PointF) -> bool {
    let (mut enter, mut leave) = (0f32, 1f32);
    for (origin, delta) in [(a.X, b.X - a.X), (a.Y, b.Y - a.Y)] {
        if delta == 0. {
            if !(4. ..=236.).contains(&origin) {
                return false;
            }
            continue;
        }
        let (lo, hi) = ((4. - origin) / delta, (236. - origin) / delta);
        enter = enter.max(lo.min(hi));
        leave = leave.min(lo.max(hi));
    }
    if enter > leave {
        return false;
    }
    let at = |t: f32| p(a.X + (b.X - a.X) * t, a.Y + (b.Y - a.Y) * t);
    let (a, b) = (at(enter), at(leave));
    for x in [18., 222.] {
        for y in [18., 222.] {
            let corner = |v: PointF| {
                (if x == 18. { v.X < x } else { v.X > x })
                    && (if y == 18. { v.Y < y } else { v.Y > y })
            };
            if corner(a) && corner(b) {
                let q = closest(a, b, p(x, y));
                return (q.X - x).hypot(q.Y - y) <= 14.;
            }
        }
    }
    true
}
fn mini(c: &Canvas, route: &Route, f: NormRect) {
    let pts = path(route, f);
    outlined(c, &pts, 5.5, 2.8, GOLD);
    let marker = |v: Point, r, fill, edge| {
        let q = v.at(f);
        if (-12. ..=252.).contains(&q.X) && (-12. ..=252.).contains(&q.Y) {
            c.dot(q, r, fill, edge, 1.5);
        }
    };
    for v in &route.route_points {
        marker(*v, 4.5, WHITE, EDGE);
    }
    let center = p(120., 120.);
    if !pts.windows(2).any(|s| intersects_hud(s[0], s[1])) {
        let target = pts
            .windows(2)
            .map(|s| closest(s[0], s[1], center))
            .min_by(|a, b| {
                (a.X - 120.)
                    .hypot(a.Y - 120.)
                    .total_cmp(&(b.X - 120.).hypot(b.Y - 120.))
            });
        if let Some(t) = target {
            let (vx, vy) = (t.X - 120., t.Y - 120.);
            let len = vx.hypot(vy);
            if len > 0. {
                let k = 100. / vx.abs().max(vy.abs());
                let q = p(120. + vx * k, 120. + vy * k);
                let arrow = [(8., 0.), (-6., -6.), (-3., 0.), (-6., 6.), (8., 0.)]
                    .map(|(x, y)| oriented(q, vx / len, vy / len, x, y));
                c.polygon(&arrow, GOLD);
                c.line(&arrow, EDGE, 1.8);
            }
        }
    }
    c.dot(center, 6., 0, 0xff4ade80, 1.5);
}
