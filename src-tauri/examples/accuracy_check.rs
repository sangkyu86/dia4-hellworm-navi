//! Synthetic zoom, pan, tint and minimap recognition regression sweep.
use dia4_overlay_lib::automatch as after;
use image::{imageops, Rgba, RgbaImage};
fn main() {
    let mut world = Vec::new();
    let mut mini = Vec::new();
    let mut hits = 0;
    let routes: Vec<_> = (0..after::templates().len()).collect();
    let warm = image::open(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/resources/previews/skovos-east.webp"
    ))
    .unwrap()
    .into_rgba8();
    let _ = after::search_world(&warm, &routes, 0);
    let _ = after::search_world(
        &image::RgbaImage::from_pixel(800, 480, Rgba([127, 127, 127, 255])),
        &routes,
        0,
    );
    for (i, t) in after::templates().iter().enumerate() {
        let name = if t.id == after::OVERVIEW_ID {
            "sanctuary"
        } else {
            &t.id
        };
        let map = image::open(format!(
            "{}/resources/previews/{name}.webp",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
        .into_rgba8();
        for (j, (width, x, y)) in [
            (880, -34, -18),
            (675, 52, 31),
            (1230, -260, -111),
            (2100, -740, -350),
        ]
        .into_iter()
        .enumerate()
        {
            let mut frame = RgbaImage::from_pixel(800, 480, Rgba([15, 15, 15, 255]));
            let scaled = imageops::resize(
                &map,
                width,
                width * map.height() / map.width(),
                imageops::FilterType::Triangle,
            );
            imageops::overlay(&mut frame, &scaled, x, y);
            if j % 2 == 0 {
                for (u, v, p) in frame.enumerate_pixels_mut() {
                    p[0] = p[0].saturating_add(31);
                    if u > 340 && u < 400 && v > 146 && v < 176 {
                        *p = Rgba([235, 230, 226, 255]);
                    }
                }
            }
            let start = std::time::Instant::now();
            let new = after::search_world(&frame, &routes, 0).unwrap();
            let ms = start.elapsed().as_secs_f32() * 1000.;
            let correct = |r: usize, f: f32, ox: f32, oy: f32, score: f32, gap: f32| {
                r == i
                    && (f - width as f32 / 800.).abs() < 0.045
                    && (ox - x as f32 / 800.).abs() < 0.035
                    && (oy - y as f32 / 480.).abs() < 0.04
                    && score >= 0.42
                    && gap >= 0.035
            };
            let b = &new.best;
            world.push(ms);
            let good = correct(
                b.route_idx,
                b.f,
                b.ox,
                b.oy,
                b.score,
                b.score - new.runner_up,
            );
            assert!(good, "invalid world match {name} width {width}");
        }
        if t.id == after::OVERVIEW_ID {
            continue;
        }
        let n = after::search_world(&map, &routes, 0).unwrap().best;
        let other = after::tab_terrain::TabTerrain::capture(&map, &n, i).unwrap();
        for (x, y) in [(0.3, 0.45), (0.48, 0.58), (0.7, 0.4)] {
            for frac in [0.056, 0.078, 0.13, 0.19, 0.24] {
                let s = (map.width() as f32 * frac) as u32;
                let piece = imageops::crop_imm(
                    &map,
                    (x * map.width() as f32) as u32 - s / 2,
                    (y * map.height() as f32) as u32 - s / 2,
                    s,
                    s,
                )
                .to_image();
                let mut hud = imageops::resize(&piece, 180, 180, imageops::FilterType::Triangle);
                for (u, v, p) in hud.enumerate_pixels_mut() {
                    if (u as f32 - 90.).hypot(v as f32 - 90.) < 14. {
                        *p = Rgba([254; 4]);
                    }
                }
                let start = std::time::Instant::now();
                let b = other.locate(&hud, None, None);
                mini.push(start.elapsed().as_secs_f32() * 1000.);
                let err = |cx: f32, cy: f32, span: f32| {
                    (
                        (cx - x).hypot((cy - y) / t.aspect) / frac,
                        (span / frac - 1.).abs(),
                    )
                };
                let eb = b.as_ref().map(|p| err(p.cx, p.cy, p.span_x));
                let good = eb.is_some_and(|(e, f)| e < 0.15 && f < 0.2);
                if b.is_none() {
                    eprintln!("miss {name} {x} {y} {frac}");
                }
                if b.is_some() {
                    assert!(good, "incorrect minimap match {name} {x} {y} {frac}");
                    hits += 1;
                }
            }
        }
    }
    println!(
        "world {}/{} minimap {hits}/{}",
        world.len(),
        world.len(),
        mini.len()
    );
    assert_eq!(mini.len(), 255);
    assert_eq!(hits, mini.len(), "every Tab-assisted HUD view must match");
    for (label, mut times) in [("world", world), ("minimap", mini)] {
        times.sort_by(f32::total_cmp);
        let n = times.len();
        println!(
            "{label} median {:.4} ms, p90 {:.4} ms",
            (times[(n - 1) / 2] + times[n / 2]) / 2.,
            times[9 * n / 10]
        );
    }
}
