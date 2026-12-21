use image::RgbaImage;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NormRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[cfg(windows)]
#[path = "screen_capture.rs"]
mod screen_capture;
#[cfg(windows)]
pub use screen_capture::capture_screen_roi;
#[cfg(windows)]
pub(crate) use screen_capture::release_capture;

#[cfg(not(windows))]
pub fn capture_screen_roi(_x: i32, _y: i32, width: i32, height: i32) -> Result<RgbaImage, String> {
    Ok(RgbaImage::new(width.max(1) as u32, height.max(1) as u32))
}

/// Crop a normalized sub-rect from a captured window image.
pub fn crop_norm(img: &RgbaImage, r: &NormRect) -> RgbaImage {
    let (x, y, w, h) = pixel_rect(img.width(), img.height(), r);
    image::imageops::crop_imm(img, x, y, w, h).to_image()
}

pub(crate) fn pixel_rect(width: u32, height: u32, r: &NormRect) -> (u32, u32, u32, u32) {
    let iw = width as f32;
    let ih = height as f32;
    let x = (r.x * iw).clamp(0.0, iw - 1.0) as u32;
    let y = (r.y * ih).clamp(0.0, ih - 1.0) as u32;
    let w = ((r.width * iw) as u32).clamp(1, width - x);
    let h = ((r.height * ih) as u32).clamp(1, height - y);
    (x, y, w, h)
}

pub(crate) fn center_square((x, y, w, h): (u32, u32, u32, u32)) -> (u32, u32, u32) {
    let side = w.min(h);
    (x + (w - side) / 2, y + (h - side) / 2, side)
}

/// Estimated Diablo IV top-right minimap rect (normalized to the client area).
/// The minimap size scales with the window height, so this works for 16:9 / 16:10 / 21:9.
pub fn compute_d4_minimap_rect(win_w: i32, win_h: i32) -> NormRect {
    let h = win_h.max(1) as f32;
    let w = win_w.max(1) as f32;
    let map_width = h * 0.273;
    let map_height = h * 0.200;
    let right_margin_px = h * 0.018;
    let top_margin_px = h * 0.047;
    NormRect {
        x: (1.0 - (map_width + right_margin_px) / w).clamp(0.6, 0.95),
        y: (top_margin_px / h).clamp(0.0, 0.15),
        width: (map_width / w).clamp(0.05, 0.35),
        height: (map_height / h).clamp(0.08, 0.35),
    }
}

/// Locate symmetric black side bars on wide clients before anchoring the HUD.
pub fn minimap_rect_from_frame(frame: &RgbaImage) -> NormRect {
    let (w, h) = frame.dimensions();
    let mut rect = compute_d4_minimap_rect(w as i32, h as i32);
    if w as f32 / h.max(1) as f32 > 2.0 {
        let dark = |x| (1..16).all(|i| {
            let p = frame.get_pixel(x, h * i / 16);
            p[0].max(p[1]).max(p[2]) < 10
        });
        let max_bar = (w.saturating_sub(h.saturating_mul(2))) / 2;
        let bar = (0..max_bar).step_by(2)
            .take_while(|&x| dark(x) && dark(w - 1 - x)).count() * 2;
        rect.x -= bar as f32 / w as f32;
    }
    rect
}

/// Measure both edges independently. Require a symmetric pair of near-black
/// bands and a sustained transition into visible pixels on both sides.
pub(crate) fn horizontal_bars(frame: &RgbaImage) -> (u32,u32) {
    let (w,h)=frame.dimensions();
    if w<400 || h<306 {return (0,0);}
    let lit = |y| (1..32).filter(|i| {
        let p=frame.get_pixel(w*i/32,y);
        p[0].max(p[1]).max(p[2])>8
    }).count();
    let depth = |bottom:bool| {
        let row=|d| if bottom {h-1-d} else {d};
        let limit=((h-300)/2).min(h/3);
        // A thin highlight in a border can precede the real game edge.
        // Skip isolated rows but never skip a sustained lit area at the edge.
        let d = (0..=limit).find(|&d| {
            let count = lit(row(d));
            count > 1 && (1..=6).filter(|i| lit(row(d+i)) >= 6).count() >= 4
        })?;
        (d >= 3).then_some(d)
    };
    match (depth(false),depth(true)) {
        (Some(a),Some(b)) if a.abs_diff(b)<=2 => (a,b),
        _ => (0,0),
    }
}

/// Keep a fixed HUD crop through edge noise on an unchanged client. The
/// worker clears the previous measurement whenever the client is resized.
pub(crate) fn stable_bars(frame: &RgbaImage, previous: (u32, u32), measured: (u32, u32)) -> (u32, u32) {
    let (top, bottom) = previous;
    let (w, h) = frame.dimensions();
    if top < 3 || bottom < 3 || w < 400 || h < top + bottom + 300 {
        return measured;
    }
    if top.abs_diff(measured.0) <= 2 && bottom.abs_diff(measured.1) <= 2 {
        return previous;
    }
    if measured == (0, 0) {
        // A dark scene can obscure the boundary. Require both old bands
        // to remain dark, including near their inner edges.
        let dark = |y| (1..32).filter(|i| {
            let p = frame.get_pixel(w * i / 32, y);
            p[0].max(p[1]).max(p[2]) <= 8
        }).count() >= 29;
        if [top / 2, top - 3, h - 1 - bottom / 2, h - bottom + 2].into_iter().all(dark) {
            return previous;
        }
    }
    measured
}

/// An unchanged window can have a single bright frame at a letterbox edge.
/// Confirm small boundary changes on a second capture, without delaying a
/// resize (the worker clears previous and pending on client changes).
pub(crate) fn confirm_bars(
    previous: (u32, u32),
    detected: (u32, u32),
    pending: &mut Option<(u32, u32)>,
) -> (u32, u32) {
    let prior = pending.take();
    if previous == detected || previous == (0, 0) || detected == (0, 0)
        || previous.0.abs_diff(detected.0).max(previous.1.abs_diff(detected.1)) > 8 {
        return detected;
    }
    if prior.is_some_and(|(a,b)| a.abs_diff(detected.0) <= 1 && b.abs_diff(detected.1) <= 1) {
        return detected;
    }
    *pending = Some(detected);
    previous
}

/// Drop whole rows in place, keeping a single capture allocation.
pub(crate) fn trim_bars(frame:RgbaImage,(top,bottom):(u32,u32))->RgbaImage {
    if top+bottom==0 {return frame;}
    let (w,h)=frame.dimensions();
    let stride=w as usize*4;
    let mut pixels=frame.into_raw();
    let height=h-top-bottom;
    pixels.copy_within(top as usize*stride..(h-bottom) as usize*stride,0);
    pixels.truncate(height as usize*stride);
    RgbaImage::from_raw(w,height,pixels).expect("whole capture rows")
}

/// Classify the current Diablo IV frame from an already-captured client image:
/// - "world_map": full-screen map (HUD health globe hidden, map-like muted tones dominate)
/// - "in_game":   regular gameplay HUD
/// - "other":     loading / black / menus
pub fn classify_from_image(img: &RgbaImage) -> String {
    let (w, h) = (img.width() as f32, img.height() as f32);
    if w < 400.0 || h < 300.0 {
        return "other".to_string();
    }

    // The selected map tab has a red backdrop centred about 0.14 client
    // heights left of the header centre, including on a red Helltide map.
    // Red enemies and fire effects can fill the selected-tab area during combat.
    // The Tab menu also has evenly spaced pale labels on its dark header.
    let red = red_coverage(img, tab_rect(img.width(),img.height()));
    // At 720p a few rows of antialiased text can occupy a large fraction of
    // the button. Require an extra navigation label for borderline samples.
    if (red > 1./3. && map_labels(img) >= 4)
        || (h <= 800. && red > 0.20 && red <= 1./3. && map_labels(img) >= 5) {
        return "world_map".into();
    }

    // Dark gameplay can resemble muted map terrain. Only the map header above
    // enables registration. A sparse centre sample distinguishes loading frames.
    let mut black = 0;
    for row in 0..8 {
        for col in 0..8 {
            let x = img.width() * (8 + col * 2) / 32;
            let y = img.height() * (7 + row * 2) / 32;
            let p = img.get_pixel(x, y);
            if p[0].max(p[1]).max(p[2]) < 12 { black += 1; }
        }
    }
    if black > 52 { "other".into() } else { "in_game".into() }
}

fn tab_rect(w: u32, h: u32) -> (u32,u32,u32,u32) {
    let aspect = h as f32 / w as f32;
    pixel_rect(w,h,&NormRect { x:0.5-0.17*aspect, y:0.023, width:0.06*aspect, height:0.030 })
}

fn red_coverage(img: &RgbaImage, (x,y,w,h): (u32,u32,u32,u32)) -> f32 {
    let mut red = 0;
    for row in y..y+h {
        for col in x..x+w {
            let [r,g,b,_] = img.get_pixel(col,row).0;
            red += u32::from(r > 55 && r/2 > g && r/2 > b);
        }
    }
    red as f32 / (w*h).max(1) as f32
}

// One BitBlt includes the HUD, selected Tab control, and two rows of the
// loading detector. Twelve non-dark samples rule out its >52/64 black test.
// Any ambiguous probe asks the normal full-frame classifier for a decision.
pub struct HudProbe {
    pub bounds: (u32,u32,u32,u32),
    client: (u32,u32),
    square: (u32,u32,u32),
}

impl HudProbe {
    pub fn new(w: u32,h: u32, rect: &NormRect) -> Self {
        let (sx,sy,s) = center_square(pixel_rect(w,h,rect));
        let (tx,ty,tw,th) = tab_rect(w,h);
        let x = sx.min(tx).min(w*8/32);
        let y = sy.min(ty).min(h*7/32);
        let right = (sx+s).max(tx+tw).max(w*22/32+1);
        let bottom = (sy+s).max(ty+th).max(h*9/32+1);
        Self { bounds:(x,y,right-x,bottom-y), client:(w,h), square:(sx-x,sy-y,s) }
    }

    pub fn gameplay_patch(&self, img: &RgbaImage) -> Option<RgbaImage> {
        let (w,h) = self.client;
        let (x,y,_,_) = self.bounds;
        let (tx,ty,tw,th) = tab_rect(w,h);
        let threshold = if h <= 800 { 0.20 } else { 1./3. };
        if w < 400 || h < 300 || red_coverage(img,(tx-x,ty-y,tw,th)) > threshold { return None; }
        let mut visible = 0;
        for row in 0..2 {
            for col in 0..8 {
                let p = img.get_pixel(w*(8+col*2)/32-x,h*(7+row*2)/32-y);
                visible += u32::from(p[0].max(p[1]).max(p[2]) >= 12);
            }
        }
        let (sx,sy,s) = self.square;
        (visible >= 12).then(|| image::imageops::crop_imm(img,sx,sy,s,s).to_image())
    }
}

fn map_labels(img: &RgbaImage) -> usize {
    let (w,h) = (img.width() as f32,img.height() as f32);
    let mut labels = 0;
    for offset in [-0.355, -0.25, -0.04, 0.068, 0.163, 0.26, 0.35] {
        let center = w/2. + offset*h;
        let mut ink = 0;
        let mut dark = 0;
        let mut total = 0;
        for y in ((0.018*h) as u32..(0.048*h) as u32).step_by(2) {
            for x in (((center-0.028*h).max(0.) as u32)..((center+0.028*h).min(w) as u32)).step_by(2) {
                let [r,g,b,_] = img.get_pixel(x,y).0;
                let (hi,lo) = (r.max(g).max(b),r.min(g).min(b));
                ink += i32::from(lo > 65 && hi-lo < 65);
                dark += i32::from(hi < 65);
                total += 1;
            }
        }
        if ink >= 3 && ink*40 >= total && dark*2 > total { labels += 1; }
    }
    labels
}

#[cfg(test)]
mod screen_tests {
    use image::Rgba;
    use super::*;

    #[test]
    fn probe_returns_the_same_hud_or_defers_to_full_classification() {
        for (w,h) in [(1280,720),(1727,936),(1200,900),(2560,1080)] {
            let rect = compute_d4_minimap_rect(w as i32,h as i32);
            let probe = HudProbe::new(w,h,&rect);
            let (x,y,pw,ph) = probe.bounds;
            let read = |image: &RgbaImage| probe.gameplay_patch(
                &image::imageops::crop_imm(image,x,y,pw,ph).to_image());
            let mut frame = RgbaImage::new(w,h);
            assert!(read(&frame).is_none());
            for i in 0..12 {
                frame.put_pixel(w*(8+(i%8)*2)/32,h*(7+(i/8)*2)/32,Rgba([56,42,38,255]));
                if i < 11 { assert!(read(&frame).is_none()); }
            }
            let (sx,sy,s) = center_square(pixel_rect(w,h,&rect));
            frame.put_pixel(sx+1,sy+2,Rgba([170,20,52,255]));
            assert_eq!(read(&frame).unwrap(),image::imageops::crop_imm(&frame,sx,sy,s,s).to_image());
            let (tx,ty,tw,th) = tab_rect(w,h);
            for j in ty..ty+th { for i in tx..tx+tw { frame.put_pixel(i,j,Rgba([144,30,20,255])); } }
            assert!(read(&frame).is_none());
        }
    }

    #[test]
    fn letterbox_preserves_tab_and_hud_coordinates() {
        let mut game=RgbaImage::from_pixel(1280,720,Rgba([28,25,24,255]));
        let (x,y,w,h)=tab_rect(1280,720);
        for j in y..y+h { for i in x..x+w {game.put_pixel(i,j,Rgba([140,24,16,255]));} }
        for x in [384,460,757,827,892] {
            for j in 16..27 {for i in x-10..x+10 {game.put_pixel(i,j,Rgba([151,145,136,255]));}}
        }
        assert_eq!(classify_from_image(&game),"world_map");
        for j in y+h/4..y+h {for i in x..x+w {game.put_pixel(i,j,Rgba([28,25,24,255]));}}
        assert_eq!(classify_from_image(&game),"world_map");
        let probe=HudProbe::new(1280,720,&compute_d4_minimap_rect(1280,720));
        let (px,py,pw,ph)=probe.bounds;
        assert!(probe.gameplay_patch(&image::imageops::crop_imm(&game,px,py,pw,ph).to_image()).is_none());
        for (top,bottom) in [(0,0),(12,13),(120,120),(250,249)] {
            let mut window=RgbaImage::new(1280,720+top+bottom);
            image::imageops::replace(&mut window,&game,0,top as i64);
            let bars=horizontal_bars(&window);
            assert_eq!(bars,(top,bottom));
            let view=trim_bars(window,bars);
            assert_eq!(view,game);
            assert_eq!(classify_from_image(&view),"world_map");
        }
        let mut window=RgbaImage::new(1280,960);
        assert_eq!(horizontal_bars(&window),(0,0));
        image::imageops::replace(&mut window,&game,0,0);
        assert_eq!(horizontal_bars(&window),(0,0));
    }

    #[test]
    fn letterbox_jitter_preserves_the_hud_but_real_changes_take_effect() {
        let view = |top: u32, bottom: u32| RgbaImage::from_fn(1516, 981, |_, y| {
            let value = if y < top || y >= 981 - bottom { 0 } else { 42 };
            Rgba([value, value, value, 255])
        });
        let stable_bars = |frame: &RgbaImage, prev| super::stable_bars(frame, prev, horizontal_bars(frame));
        let original = (16, 17);
        assert_eq!(stable_bars(&view(16, 17), (0, 0)), original);
        let mut noisy = view(16,17);
        for x in 0..1516 { noisy.put_pixel(x, 5, Rgba([24,24,24,255])); }
        assert_eq!(horizontal_bars(&noisy), original);
        for (top, bottom) in [(16, 16), (17, 16), (18, 18), (17, 20)] {
            assert_eq!(stable_bars(&view(top, bottom), original), original);
        }
        assert_eq!(stable_bars(&view(0, 0), original), (0, 0));
        assert_eq!(stable_bars(&view(30, 30), original), (30, 30));
        assert_eq!(stable_bars(&view(4, 12), original), (0, 0));
    }

    #[test]
    fn transient_three_pixel_hud_resize_does_not_drop_a_route() {
        let mut pending = None;
        let old = (16,17);
        let transient = (16,14);
        assert_eq!(confirm_bars(old,transient,&mut pending),old);
        assert_eq!(confirm_bars(old,old,&mut pending),old);
        assert_eq!(pending,None);
        assert_eq!(confirm_bars(old,transient,&mut pending),old);
        assert_eq!(confirm_bars(old,transient,&mut pending),transient);
        assert_eq!(confirm_bars(old,(40,40),&mut pending),(40,40));
        assert_eq!(confirm_bars(old,(0,0),&mut pending),(0,0));
        assert_eq!(confirm_bars((0,0),old,&mut pending),old);
    }

    #[test]
    fn red_combat_bar_needs_map_navigation_to_count_as_tab() {
        let mut frame = RgbaImage::from_pixel(1000, 600, Rgba([20, 18, 16, 255]));
        for y in 13..32 {
            for x in 395..580 { frame.put_pixel(x, y, Rgba([145, 18, 15, 255])); }
        }
        assert_eq!(classify_from_image(&frame), "in_game");
        for center in [287,350,598,656,710] {
            for y in 15..24 {
                for x in center-8..center+8 { frame.put_pixel(x, y, Rgba([165,155,144,255])); }
            }
        }
        assert_eq!(classify_from_image(&frame), "world_map");
    }
}

/// Locate the Korean "세계 지도" layer label in the left Tab-map selector.
/// The reference is a 68x20 crop from a 993px-high game client.
pub(crate) fn dungeon_layers(frame: &RgbaImage) -> Option<bool> {
    // A stationary Tab map often has a completely unchanged floor selector.
    // Include the client height because it determines the label scale.
    thread_local! {
        static PREVIOUS: std::cell::RefCell<Option<(u32, RgbaImage, Option<bool>, std::time::Instant)>> =
            const { std::cell::RefCell::new(None) };
    }
    let aspect = frame.width() as f32 / frame.height().max(1) as f32;
    let bounds = NormRect { x: 0.012, y: 0.24, width: (0.34 / aspect).min(0.35), height: 0.48 };
    let panel = crop_norm(frame, &bounds);
    PREVIOUS.with(|slot| {
        let mut slot = slot.borrow_mut();
        if let Some((height,previous,result,time)) = slot.as_ref() {
            if *height == frame.height() && previous == &panel && time.elapsed() < std::time::Duration::from_secs(5) {
                return *result;
            }
        }
        let result = classify_layer_panel(&panel, frame.height());
        *slot = Some((frame.height(), panel, result, std::time::Instant::now()));
        result
    })
}

fn classify_layer_panel(panel: &RgbaImage, height: u32) -> Option<bool> {
    use std::sync::OnceLock;
    static LABEL: OnceLock<image::GrayImage> = OnceLock::new();
    let label = LABEL.get_or_init(|| image::load_from_memory(
        include_bytes!("../resources/dungeon-world-label.png")
    ).expect("embedded dungeon label").into_luma8());
    let width = (panel.width() as f32 * 993.0 / height as f32).round() as u32;
    if width < label.width() { return None; }
    let panel = image::imageops::resize(panel, width, 477, image::imageops::FilterType::Triangle);
    let gray = image::imageops::grayscale(&panel);
    let stride = width as usize;
    let pixels = gray.as_raw();
    // Compare stroke shape after normalizing contrast. The two stroke probes
    // cheaply discard most positions in the scrolling floor selector.
    for y in 0..=gray.height()-label.height() {
        for x in 0..=width-label.width() {
            let at = y as usize * stride + x as usize;
            if pixels[at+6*stride+14].saturating_sub(pixels[at+14]) < 23 ||
               pixels[at+8*stride+47].saturating_sub(pixels[at+47]) < 23 { continue; }
            let (mut a, mut b, mut aa, mut bb, mut ab, mut n) = (0.,0.,0.,0.,0.,0.);
            for row in (0..label.height()).step_by(2) {
                for col in (0..label.width()).step_by(2) {
                    let u = pixels[at + row as usize * stride + col as usize] as f32;
                    let v = label.get_pixel(col,row)[0] as f32;
                    a += u; b += v; aa += u*u; bb += v*v; ab += u*v; n += 1.;
                }
            }
            if n*ab-a*b > 0.78 * ((n*aa-a*a)*(n*bb-b*b)).sqrt() {
                return Some(true);
            }
        }
    }
    // OCR also accommodates other UI font sizes and spacing. The visual
    // scan remains available if the Windows Korean OCR engine is missing.
    Some(crate::ocr::recognize_korean(&panel).is_some_and(|s|
        crate::ocr::normalize(&s).contains("세계지도")))
}

/// Screen position of the light, dark-outlined player arrow on the Tab map.
/// Pairs sample the arrow's divided head and tail at a 936 px client height.
/// Round portal and waypoint icons have different internal edges.
pub fn tab_player_marker(frame: &RgbaImage) -> Option<(f32, f32)> {
    const PAIRS: [(i32, i32, i32, i32); 12] = [
        (-4,-2,-8,-2), (4,3,4,6), (-4,-2,-1,-2), (2,0,0,0),
        (-5,-3,-4,-5), (5,2,8,1), (-5,0,-7,2), (1,3,-1,0),
        (6,4,6,6), (-2,4,-3,2), (2,-1,5,-2), (-5,-1,-2,1),
    ];
    let (w,h) = frame.dimensions();
    let scale = h as f32 / 936.0;
    let border = (14.0 * scale).ceil() as usize + 1;
    let (w,h) = (w as usize,h as usize);
    if w <= 2*border || h < 160 { return None; }
    let classes: Vec<_> = frame.pixels().map(|p| {
        let [r,g,b,_] = p.0;
        let lo = r.min(g).min(b);
        let hi = r.max(g).max(b);
        if lo > 112 && hi-lo < 64 { 1u8 } else if hi < 82 { 2 } else { 0 }
    }).collect();
    // Test both mandatory light/dark pairs for 64 neighbouring centres at once.
    // Keep the original scan order and verify every surviving centre globally.
    let mut light = vec![0u64; classes.len().div_ceil(64) + 1];
    let mut dark = vec![0u64; light.len()];
    for (i, block) in classes.chunks(64).enumerate() {
        for (k, &value) in block.iter().enumerate() {
            light[i] |= ((value == 1) as u64) << k;
            dark[i] |= ((value == 2) as u64) << k;
        }
    }
    let bits = |bank: &[u64], start: isize| {
        let start = start as usize;
        let shift = start % 64;
        let word = start / 64;
        if shift == 0 { bank[word] } else { bank[word] >> shift | bank[word+1] << (64-shift) }
    };
    let mut hits = Vec::new();
    for k in 0..32 {
        let (sin,cos) = (k as f32 * std::f32::consts::TAU/32.).sin_cos();
        let offset = |x: i32,y: i32| {
            let dx = (scale*(cos*x as f32-sin*y as f32)).round() as isize;
            let dy = (scale*(sin*x as f32+cos*y as f32)).round() as isize;
            dy*w as isize + dx
        };
        let pairs = PAIRS.map(|(x,y,u,v)| (offset(x,y),offset(u,v)));
        for y in (h/10).max(border)..(h-h/12).min(h-border) {
            let row = y*w;
            for start in (border..w-border).step_by(64) {
                let i = (row+start) as isize;
                let mut possible = bits(&light, i+pairs[0].0) & bits(&dark, i+pairs[0].1)
                    & bits(&light, i+pairs[1].0) & bits(&dark, i+pairs[1].1);
                possible &= u64::MAX >> (64 - (w-border-start).min(64));
                while possible != 0 {
                    let x = start + possible.trailing_zeros() as usize;
                    possible &= possible-1;
                    let i = (row+x) as isize;
                    let score = 2 + pairs[2..].iter().filter(|&&(a,b)|
                        classes[(i+a) as usize]==1 && classes[(i+b) as usize]==2).count();
                    if score >= 11 { hits.push((score,x,y)); }
                }
            }
        }
    }
    let &(score,x,y) = hits.iter().max_by_key(|h| h.0)?;
    if hits.iter().any(|&(other,u,v)| other >= score &&
        (x.abs_diff(u)>border || y.abs_diff(v)>border)) { return None; }
    Some(((x as f32+0.5)/w as f32,(y as f32+0.5)/h as f32))
}
