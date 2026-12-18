use dia4_overlay_lib::automatch::{route_index, search_world, templates, OVERVIEW_ID};
use dia4_overlay_lib::vision::{classify_from_image, minimap_rect_from_frame};
use image::{imageops, Rgba, RgbaImage};

#[test]
fn matches_each_packaged_d4guides_map_to_its_route_coordinates() {
    let candidates: Vec<_> = (0..templates().len()).collect();
    for (i, terrain) in templates().iter().enumerate() {
        let name = if terrain.id == OVERVIEW_ID { "sanctuary" } else { &terrain.id };
        let path = format!("{}/resources/previews/{name}.webp", env!("CARGO_MANIFEST_DIR"));
        let map = image::open(path).unwrap().into_rgba8();
        let result = search_world(&map, &candidates, 0).unwrap();
        let pose = result.best;
        assert_eq!(pose.route_idx, i, "{name}: {pose:?}");
        assert!(pose.score >= dia4_overlay_lib::automatch::WORLD_ACCEPT
            && pose.score - result.runner_up >= dia4_overlay_lib::automatch::WORLD_MARGIN,
            "{name}: {pose:?}, runner-up {}", result.runner_up);
        assert!((pose.f - 1.).abs() < 0.04 && pose.ox.abs() < 0.025 && pose.oy.abs() < 0.025,
            "{name}: {pose:?}");
    }
}

#[test]
fn shifted_tinted_maps_keep_their_route_and_reject_stale_positions() {
    use dia4_overlay_lib::automatch::{track_world, WORLD_ACCEPT, WORLD_MARGIN};
    let candidates: Vec<_> = (0..templates().len()).collect();
    for name in ["kehjistan-north-desert", "nahantu-kurast", "hawezar-wejinani", "kehjistan-fields-of-hatred"] {
        let path = format!("{}/resources/previews/{name}.webp", env!("CARGO_MANIFEST_DIR"));
        let map = image::open(path).unwrap().into_rgba8();
        let scaled = imageops::resize(&map, 1230, 1230 * map.height() / map.width(), imageops::FilterType::Triangle);
        let mut frame = imageops::crop_imm(&scaled, 260, 111, 800, 480).to_image();
        for (x, y, pixel) in frame.enumerate_pixels_mut() {
            pixel[0] = pixel[0].saturating_add(31);
            if (341..400).contains(&x) && (147..176).contains(&y) {
                *pixel = Rgba([235, 230, 226, 255]);
            }
        }
        let found = search_world(&frame, &candidates, 0).unwrap();
        let p = found.best;
        assert_eq!(p.route_idx, route_index(name).unwrap(), "{name}");
        assert!(p.score >= WORLD_ACCEPT && p.score - found.runner_up >= WORLD_MARGIN);
        assert!((p.f - 1.5375).abs() < 0.045 && (p.ox + 0.325).abs() < 0.035 && (p.oy + 0.23125).abs() < 0.04);
        let warm = track_world(&frame, &p, 0).unwrap();
        assert!(track_world(&frame, &warm, 0).is_some());
        assert!(track_world(&RgbaImage::new(800, 480), &warm, 0).is_none());
    }
}

#[test]
fn follows_movement_inside_the_pinned_route() {
    use dia4_overlay_lib::automatch::{search_minimap, track_minimap};
    let route = route_index("hawezar-wejinani").unwrap();
    let terrain = &templates()[route];
    let side = (terrain.w as f32 * 0.19).round() as u32;
    let patch = |left: usize, top: usize| {
        RgbaImage::from_fn(side, side, |x, y| {
            let value = (35.0 + 140.0 * terrain.data[(top + y as usize) * terrain.w + left + x as usize]) as u8;
            Rgba([value, value, value, 255])
        })
    };
    let initial = search_minimap(&patch(60, 36), &[route], None, 0).unwrap();
    assert!(initial.score >= 0.55);
    let moved = track_minimap(&patch(64, 39), &initial, 1).unwrap();
    assert!(moved.score >= 0.45);
    assert_eq!(moved.route_idx, route);
    assert!(((moved.cx - initial.cx) * terrain.w as f32 - 4.0).abs() < 1.0);
    assert!(((moved.cy - initial.cy) * terrain.h as f32 - 3.0).abs() < 1.0);
}

#[test]
fn finds_overview_and_region_in_resized_game_clients() {
    let candidates: Vec<_> = (0..templates().len()).collect();
    for (file, id, width, height, map_width, x, y) in [
        ("sanctuary", OVERVIEW_ID, 1280, 800, 900, 150, 25),
        ("skovos-west", "skovos-west", 900, 560, 840, 32, 39),
        ("kehjistan-coast", "kehjistan-coast", 800, 500, 3200, -1600, -360),
        (
            "kehjistan-north-desert",
            "kehjistan-north-desert",
            1680,
            720,
            1550,
            -50,
            -70,
        ),
    ] {
        let path = format!("{}/tests/fixtures/maps/{file}.png", env!("CARGO_MANIFEST_DIR"));
        let map = image::open(path).unwrap().into_rgba8();
        let map_height = map_width * map.height() / map.width();
        let scaled = imageops::resize(&map, map_width, map_height, imageops::FilterType::Triangle);
        let mut frame = RgbaImage::from_pixel(width, height, Rgba([18, 18, 18, 255]));
        imageops::overlay(&mut frame, &scaled, x, y);
        let result = search_world(&frame, &candidates, 0).unwrap();
        let lock = result.best;
        assert_eq!(lock.route_idx, route_index(id).unwrap(), "{file}: {lock:?}");
        assert!(
            lock.score >= 0.42 && lock.score - result.runner_up >= 0.035,
            "{file}: {lock:?}, runner-up {}",
            result.runner_up
        );
        assert!(
            (lock.f - map_width as f32 / width as f32).abs() < 0.035,
            "{lock:?}"
        );
        assert!(
            (lock.ox - x as f32 / width as f32).abs() < 0.025,
            "{lock:?}"
        );
        assert!(
            (lock.oy - y as f32 / height as f32).abs() < 0.025,
            "{lock:?}"
        );
    }
}

#[test]
fn tracks_hud_inside_ultrawide_side_bars() {
    let mut frame = RgbaImage::from_pixel(1920, 540, Rgba([0, 0, 0, 255]));
    let game = RgbaImage::from_pixel(1620, 540, Rgba([75, 45, 20, 255]));
    imageops::overlay(&mut frame, &game, 150, 0);
    let rect = minimap_rect_from_frame(&frame);
    let right = (rect.x + rect.width) * 1920.0;
    assert!((right - (1770.0 - 540.0 * 0.018)).abs() < 2.0);
    assert!((rect.width * 1920.0 / (rect.height * 540.0) - 1.365).abs() < 0.01);
    assert_eq!(classify_from_image(&frame), "in_game");
    let tab = RgbaImage::from_pixel(33, 19, Rgba([125, 24, 15, 255]));
    imageops::overlay(&mut frame, &tab, 868, 11);
    assert_eq!(classify_from_image(&frame), "in_game");
    let header = RgbaImage::from_pixel(540, 26, Rgba([25, 22, 20, 255]));
    imageops::overlay(&mut frame, &header, 690, 7);
    imageops::overlay(&mut frame, &tab, 868, 11);
    let label = RgbaImage::from_pixel(12, 8, Rgba([170, 160, 150, 255]));
    for x in [763, 819, 990, 1042, 1094] {
        imageops::overlay(&mut frame, &label, x, 14);
    }
    assert_eq!(classify_from_image(&frame), "world_map");
}
#[test]
fn reacquires_after_a_covered_frame_and_fast_movement() {
    use dia4_overlay_lib::automatch::{MiniSource, PinnedMinimapTracker};
    use std::time::Instant;
    let route = route_index("hawezar-wejinani").unwrap();
    let terrain = &templates()[route];
    let side = (terrain.w as f32 * 0.19).round() as u32;
    let patch = |left: usize, top: usize| {
        RgbaImage::from_fn(side, side, |x, y| {
            let v = (35.0 + 140.0 * terrain.data[(top + y as usize) * terrain.w + left + x as usize]) as u8;
            Rgba([v, v, v, 255])
        })
    };
    let started = Instant::now();
    let mut tracker = PinnedMinimapTracker::new(route);
    assert!(tracker.locate(&patch(60, 36)).is_some());
    let acquire = started.elapsed();
    let started = Instant::now();
    let mut correct = 0;
    let mut previous = None;
    for (i, (x, y)) in [(64,39), (68,42), (68,42), (84,48), (88,50)].into_iter().enumerate() {
        let covered = i == 2;
        let frame = if covered { RgbaImage::from_pixel(side, side, Rgba([80,80,80,255])) } else { patch(x,y) };
        let found = tracker.locate(&frame);
        if covered {
            if let Some((p, source)) = found {
                assert!(matches!(source, MiniSource::Held));
                assert_eq!(Some((p.cx, p.cy)), previous);
            }
        } else if let Some((p, _)) = &found {
            previous = Some((p.cx, p.cy));
            let dx = p.cx * terrain.w as f32 - x as f32 - side as f32 / 2.0;
            let dy = p.cy * terrain.h as f32 - y as f32 - side as f32 / 2.0;
            correct += usize::from(dx.abs() <= 2.0 && dy.abs() <= 2.0);
        }
    }
    println!("acquire={acquire:?}, replay={:?}, accurate={correct}/4", started.elapsed());
    assert_eq!(correct, 4);
}
