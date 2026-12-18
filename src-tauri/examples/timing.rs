use dia4_overlay_lib::automatch::*;
use image::{imageops, RgbaImage};
use std::time::Instant;
fn time<T>(name: &str, n: usize, work: impl Fn() -> T) -> T {
    let value = work();
    let mut times = vec![];
    for _ in 0..n {
        let start = Instant::now();
        std::hint::black_box(work());
        times.push(start.elapsed().as_secs_f64() * 1000.);
    }
    times.sort_by(f64::total_cmp);
    println!("{name} {:.4} ms", times[n / 2]);
    value
}
fn main() {
    let routes: Vec<_> = (0..templates().len()).collect();
    // Decode and resize outside the timed loops. The first call warms caches.
    for name in ["skovos-east", "hawezar-wejinani", "sanctuary"] {
        let path = format!(
            "{}/resources/previews/{name}.webp",
            env!("CARGO_MANIFEST_DIR")
        );
        let frame = image::open(path).unwrap().into_rgba8();
        let m = time(name, 5, || search_world(&frame, &routes, 0).unwrap()).best;
        println!(
            "{} {:.5} {:.5} {:.5} {:.5}",
            templates()[m.route_idx].id,
            m.f,
            m.ox,
            m.oy,
            m.score
        );
        if name == "skovos-east" {
            time("track", 41, || track_world(&frame, &m, 0).unwrap());
            let tab = tab_terrain::TabTerrain::capture(&frame, &m, m.route_idx).unwrap();
            for fraction in [0.065, 0.125, 0.19] {
                let side = (frame.width() as f32 * fraction) as u32;
                let x = frame.width() * 4 / 10 - side / 2;
                let y = frame.height() * 4 / 10 - side / 2;
                let patch = imageops::crop_imm(&frame, x, y, side, side).to_image();
                let hud: RgbaImage =
                    imageops::resize(&patch, 180, 180, imageops::FilterType::Triangle);
                let pos = time(&format!("hud {fraction}"), 9, || {
                    tab.locate(&hud, None, None)
                });
                println!(
                    "{:?}",
                    pos.as_ref().map(|p| (p.cx, p.cy, p.span_x, p.score))
                );
                let p = pos.expect("missing minimap match");
                assert!((p.cx - 0.4).abs() < 0.015 && (p.cy - 0.4).abs() < 0.015);
                assert!((p.span_x - fraction).abs() < 0.015);
                time("verify", 51, || tab.verify(&hud, &p).unwrap());
            }
        }
        let expected = if name == "sanctuary" {
            OVERVIEW_ID
        } else {
            name
        };
        assert_eq!(templates()[m.route_idx].id, expected);
        assert!((m.f - 1.).abs() < 0.04 && m.ox.abs() < 0.025 && m.oy.abs() < 0.025);
    }
    let map = image::open(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/maps/kehjistan-coast.png"
    ))
    .unwrap()
    .into_rgba8();
    let large = imageops::resize(
        &map,
        3200,
        3200 * map.height() / map.width(),
        imageops::FilterType::Triangle,
    );
    let zoom = imageops::crop_imm(&large, 1600, 360, 800, 500).to_image();
    let p = time("zoom", 3, || search_world(&zoom, &routes, 0).unwrap()).best;
    println!(
        "{} {:.5} {:.5} {:.5} {:.5}",
        templates()[p.route_idx].id,
        p.f,
        p.ox,
        p.oy,
        p.score
    );
    assert_eq!(templates()[p.route_idx].id, "kehjistan-coast");
    assert!((p.f - 4.).abs() < 0.035 && (p.ox + 2.).abs() < 0.025 && (p.oy + 0.72).abs() < 0.025);
}
