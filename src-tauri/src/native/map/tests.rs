use super::*;
use crate::native::canvas::DrawingSystem;

#[test]
fn worker_frames_place_the_hud_in_client_pixels_and_hide_it_on_dungeon_events() {
    use dia4_overlay_lib::{
        overlay::WindowRectInfo,
        worker::{AutoMiniMatch, AutoWorldMatch},
    };
    let atlas = Atlas::load().unwrap();
    let route = &atlas.routes[0];
    let opts: Options = serde_json::from_str(r#"{"sanctuary":false}"#).unwrap();
    assert!(!opts.hide_boss && !opts.hide_extra && !opts.compatibility);
    let mut event = AutoVisionEvent {
        pinned_route_id: Some(route.id.clone()),
        window: WindowRectInfo {
            found: true,
            is_foreground: true,
            background: Default::default(),
            x: -1800,
            y: 50,
            width: 1600,
            height: 800,
            window_title: String::new(),
        },
        screen_state: "in_game".into(),
        world_map: None,
        minimap: Some(AutoMiniMatch {
            route_id: route.id.clone(),
            confidence: 0.9,
            player_x: 0.5,
            player_y: 0.45,
            minimap_rect: rect(0.75, 0.125, 0.125, 0.25),
            view_span_x: 0.4,
            view_span_y: 0.4,
        }),
        best_world_score: 0.,
        best_minimap_score: 0.9,
        ocr_text: None,
        ocr_route_hint: None,
        searching: false,
        status: String::new(),
    };
    let scene = |e: &AutoVisionEvent| Scene::from_event(&atlas, e, 0, Some(0), &opts, false, true);
    assert_eq!(
        scene(&event).unwrap().bounds,
        Bounds {
            x: -600,
            y: 150,
            w: 200,
            h: 200
        }
    );
    assert!(Scene::from_event(&atlas, &event, 0, Some(1), &opts, false, true).is_none());
    assert_eq!(
        Scene::from_event(&atlas, &event, 1, Some(0), &opts, false, true)
            .unwrap()
            .selected,
        0
    );
    event.minimap = None;
    assert!(scene(&event).is_none());
    event.screen_state = "world_map".into();
    event.world_map = Some(AutoWorldMatch {
        route_id: "sanctuary-overview".into(),
        rect: rect(0., 0., 1., 1.),
        confidence: 0.9,
        player_on_map: None,
    });
    assert_eq!(
        atlas.frame(event.world_map.as_ref().unwrap(), &route.id),
        Some(route.bounds_in_sanctuary)
    );
    assert!(scene(&event).is_some());
    event.window.is_foreground = false;
    assert!(scene(&event).is_none());
    event.window.background = dia4_overlay_lib::overlay::Background::Uncovered;
    assert!(scene(&event).is_some());
    event.window.background = dia4_overlay_lib::overlay::Background::Snipping;
    assert!(scene(&event).is_none());
    event.window.found = false;
    event.window.is_foreground = true;
    assert!(Scene::from_event(&atlas, &event, 0, None, &opts, true, true).is_none());
}

#[test]
fn waypoint_keeps_its_screen_size_across_zoom_levels() {
    let _drawing = DrawingSystem::start().unwrap();
    let mut atlas = Atlas::load().unwrap();
    atlas.routes[0].route_points.clear();
    atlas.routes[0].waypoint_pos = Some(data::Point { x: 0.5, y: 0.5 });
    let c = Canvas::new(64, 64).unwrap();
    let mut first = None;
    for (w, h) in [(600., 350.), (1200., 704.), (4800., 2800.)] {
        let frame = rect(32. - w / 2., 32. - h / 2., w, h);
        c.begin(w / 1200., h / 704., frame.x, frame.y).unwrap();
        c.screen_coordinates().unwrap();
        world_points(&c, &atlas, 0, false, frame);
        let pixels = c.pixels();
        assert!(pixels.iter().filter(|p| **p >> 24 >= 128).count() > 100);
        assert_eq!(
            first.get_or_insert_with(|| pixels.to_vec()).as_slice(),
            pixels
        );
    }
}

#[test]
fn tab_visit_dots_keep_their_pixel_diameter_while_zooming_and_panning() {
    let _drawing = DrawingSystem::start().unwrap();
    let mut atlas = Atlas::load().unwrap();
    atlas.routes.truncate(1);
    atlas.routes[0].route_points.truncate(1);
    let visit = atlas.routes[0].route_points[0];
    let c = Canvas::new(96, 96).unwrap();
    for all in [false, true] {
        let center = if all {
            visit.at(atlas.routes[0].bounds_in_sanctuary)
        } else {
            p(visit.x, visit.y)
        };
        let mut first = Vec::new();
        for (i, (w, h)) in [(600., 350.), (1200., 703.), (3000., 1600.)]
            .into_iter()
            .enumerate()
        {
            let x = 30 + i as i32 * 6;
            let y = 50 - i as i32 * 3;
            let frame = rect(x as f32 - center.X * w, y as f32 - center.Y * h, w, h);
            c.begin(w / 1200., h / 703., frame.x, frame.y).unwrap();
            c.screen_coordinates().unwrap();
            world_points(&c, &atlas, 0, all, frame);
            let ink: Vec<_> = c
                .pixels()
                .iter()
                .enumerate()
                .filter(|(_, v)| **v >> 24 >= 128)
                .map(|(j, _)| ((j % 96) as i32 - x, (j / 96) as i32 - y))
                .collect();
            assert!(ink.len() >= if all { 35 } else { 100 });
            if i == 0 {
                first = ink;
            } else {
                assert_eq!(ink, first);
            }
        }
    }
}

#[test]
fn off_route_sites_project_to_the_same_pixels_in_both_views() {
    let _drawing = DrawingSystem::start().unwrap();
    let atlas = Atlas::load().unwrap();
    assert_eq!(atlas.hellworm_sites.len(), 756);
    assert_eq!(
        atlas
            .hellworm_sites
            .iter()
            .filter(|s| s.route_ids.is_empty())
            .count(),
        396
    );
    for route in &atlas.routes {
        let sites: Vec<_> = atlas
            .hellworm_sites
            .iter()
            .filter(|s| s.route_ids.contains(&route.id))
            .collect();
        assert_eq!(sites.len(), route.route_points.len());
        for visit in &route.route_points {
            let v = visit.at(route.bounds_in_sanctuary);
            assert!(sites
                .iter()
                .any(|site| (site.point.x - v.X).hypot(site.point.y - v.Y) < 0.0004));
        }
    }
    let b = atlas.routes[0].bounds_in_sanctuary;
    let point = atlas
        .hellworm_sites
        .iter()
        .find(|s| s.route_ids.is_empty())
        .unwrap()
        .point;
    let c = Canvas::new(80, 80).unwrap();
    let w = 5000.;
    let h = 4000.;
    let x = 40. - w * point.x;
    let y = 40. - h * point.y;
    for (all, frame) in [
        (true, rect(x, y, w, h)),
        (
            false,
            rect(x + b.x * w, y + b.y * h, b.width * w, b.height * h),
        ),
    ] {
        c.begin(1., 1., 0., 0.).unwrap();
        extra_points(&c, &atlas, 0, all, frame);
        assert_eq!(c.pixels()[40 * 80 + 40], 0xff5eead4);
    }
}

#[test]
fn extra_toggle_only_removes_teal_sites_and_survives_reload() {
    let _drawing = DrawingSystem::start().unwrap();
    let atlas = Atlas::load().unwrap();
    let mut renderer = Renderer::default();
    for all in [false, true] {
        for preview in [false, true] {
            for visible in [true, false, true] {
                let opts = Options {
                    sanctuary: all,
                    hide_extra: !visible,
                    compatibility: all,
                    hide_boss: !visible,
                    hotkeys: crate::native::hotkeys::DEFAULT,
                };
                let loaded: Options =
                    serde_json::from_slice(&serde_json::to_vec(&opts).unwrap()).unwrap();
                assert_eq!(loaded.compatibility, all);
                assert_eq!(loaded.hide_boss, !visible);
                let scene = Scene {
                    bounds: Bounds {
                        x: 0,
                        y: 0,
                        w: 1200,
                        h: 800,
                    },
                    selected: 0,
                    show_extra: !loaded.hide_extra,
                    art: Artwork::World {
                        frame: rect(0., 0., 1200., 800.),
                        all: loaded.sanctuary,
                        preview,
                    },
                };
                renderer.render(&atlas, &scene).unwrap();
                let px = renderer.surface.as_ref().unwrap().pixels();
                assert_eq!(px.contains(&0xff5eead4), visible);
                assert!(px.contains(&GOLD));
            }
        }
    }
}

#[test]
fn every_embedded_preview_and_its_route_render_without_external_codecs() {
    let _drawing = DrawingSystem::start().unwrap();
    let atlas = Atlas::load().unwrap();
    assert_eq!(atlas.routes.len(), 17);
    assert_eq!(
        atlas
            .routes
            .iter()
            .map(|r| r.route_points.len())
            .sum::<usize>(),
        364
    );
    for route in &atlas.routes {
        let mut vertices = route.path_vertices.iter();
        for (index, visit) in route.route_points.iter().enumerate() {
            assert!(
                vertices.any(|v| v.x == visit.x && v.y == visit.y),
                "{} visit {} is missing or out of order on the path",
                route.id,
                index + 1
            );
        }
    }
    let c = Canvas::new(640, 400).unwrap();
    let mut signatures = std::collections::HashSet::new();
    for i in 0..=atlas.routes.len() {
        let all = i == atlas.routes.len();
        let j = i % atlas.routes.len();
        let r = &atlas.routes[j];
        let id = if all { "sanctuary" } else { &r.id };
        let h = 1200.
            / if all {
                atlas.sanctuary_aspect_ratio
            } else {
                r.aspect_ratio
            };
        let preview = Preview::load(data::preview(id).unwrap()).unwrap();
        c.begin(640. / 1200., 400. / h, 0., 0.).unwrap();
        c.background(&preview, 1200., h);
        let pixels = c.pixels();
        assert!(
            pixels.iter().filter(|v| **v >> 24 > 240).count() > 250_000,
            "{id}: background"
        );
        signatures.insert(
            pixels
                .iter()
                .step_by(511)
                .fold(0u64, |hash, v| hash.wrapping_mul(31) ^ u64::from(*v)),
        );
        world(&c, &atlas, j, all, h);
        assert!(
            c.pixels()
                .iter()
                .filter(|v| **v == GOLD || **v == 0xffffde63 || **v == 0xfffde047)
                .count()
                > 20,
            "{id}: route"
        );
    }
    assert_eq!(signatures.len(), atlas.routes.len() + 1);
}

#[test]
fn hud_surface_is_transparent_outside_route_and_shows_return_arrow() {
    let _drawing = DrawingSystem::start().unwrap();
    let atlas = Atlas::load().unwrap();
    let r = &atlas.routes[0];
    let c = Canvas::new(240, 240).unwrap();
    for off_route in [false, true] {
        c.begin(1., 1., 0., 0.).unwrap();
        c.clip_minimap().unwrap();
        let center = if off_route {
            Point { x: 2., y: 2. }
        } else {
            r.path_vertices[0]
        };
        let scale = 800.;
        mini(
            &c,
            r,
            rect(
                120. - scale * center.x,
                120. - scale * center.y,
                scale,
                scale,
            ),
        );
        let px = c.pixels();
        assert!(px[..240 * 3].iter().all(|v| *v == 0));
        assert!(
            px.iter().enumerate().any(|(i, v)| i % 240 > 110
                && i % 240 < 130
                && i / 240 > 110
                && i / 240 < 130
                && (v & 0xff00) > ((v >> 8) & 0xff00)
                && *v >> 24 > 128),
            "player"
        );
        assert!(
            px.iter().filter(|v| **v == GOLD).count() > 5,
            "route or return arrow"
        );
        if off_route {
            assert!(px
                .iter()
                .enumerate()
                .filter(|(_, v)| **v == GOLD)
                .all(|(i, _)| (i % 240).abs_diff(120).max((i / 240).abs_diff(120)) > 85));
        }
    }
}

// Two independently registered Tab zoom levels from Tyrael's Encampment.
#[test]
fn skovos_east_camp_shows_the_route_inside_the_minimap() {
    let _drawing = DrawingSystem::start().unwrap();
    let atlas = Atlas::load().unwrap();
    let route = &atlas.routes[atlas.index("skovos-east").unwrap()];
    let canvas = Canvas::new(240, 240).unwrap();
    for (x, y, span) in [(0.40028, 0.22814, 0.06334), (0.39763, 0.23126, 0.06413)] {
        let sx = span * 1.365;
        let sy = span * route.aspect_ratio;
        let frame = rect(
            120. - 240. * x / sx,
            120. - 240. * y / sy,
            240. / sx,
            240. / sy,
        );
        assert!(path(route, frame)
            .windows(2)
            .any(|s| intersects_hud(s[0], s[1])));
        canvas.begin(1., 1., 0., 0.).unwrap();
        canvas.clip_minimap().unwrap();
        mini(&canvas, route, frame);
        assert!(canvas
            .pixels()
            .iter()
            .enumerate()
            .any(|(i, v)| *v == GOLD && (i % 240).abs_diff(120).max((i / 240).abs_diff(120)) < 80));
    }
}

#[test]
fn crossing_rounded_hud_counts_even_with_both_ends_outside() {
    assert!(intersects_hud(p(-30., 55.), p(300., 55.)));
    assert!(!intersects_hud(p(3., 7.), p(7., 3.)));
}
