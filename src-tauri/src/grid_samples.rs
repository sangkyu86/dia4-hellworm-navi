//! Shared by the build-time HUD atlas and the portable live sampler.
pub fn sample<const CLEAN: bool>(
    img: &image::RgbaImage,
    gw: usize,
    gh: usize,
) -> (Vec<f32>, Vec<f32>) {
    let iw = img.width() as usize;
    let ih = img.height() as usize;
    let raw = img.as_raw();
    let mut v = vec![0.0f32; gw * gh];
    let mut m = vec![0.0f32; gw * gh];

    for gy in 0..gh {
        let y0 = gy * ih / gh;
        let y1 = ((gy + 1) * ih / gh).max(y0 + 1).min(ih);
        let sy = ((y1 - y0) / 4).max(1);
        for gx in 0..gw {
            let x0 = gx * iw / gw;
            let x1 = ((gx + 1) * iw / gw).max(x0 + 1).min(iw);
            let sx = ((x1 - x0) / 4).max(1);
            let mut sum = 0.0f32;
            let mut n = 0usize;
            let mut good = 0usize;
            let mut y = y0;
            while y < y1 {
                let mut x = x0;
                while x < x1 {
                    let i = (y * iw + x) * 4;
                    let r = raw[i] as f32;
                    let g = raw[i + 1] as f32;
                    let b = raw[i + 2] as f32;
                    let l = 0.299 * r + 0.587 * g + 0.114 * b;
                    let mx = raw[i].max(raw[i + 1]).max(raw[i + 2]) as u16;
                    let mn = raw[i].min(raw[i + 1]).min(raw[i + 2]) as u16;
                    // For 8-bit channels (max-min)/max > 0.62 iff 50*min < 19*max.
                    let saturated = 50 * mn < 19 * mx;
                    let valid = (l >= 9.) & (l <= 232.) & ((l <= 70.) | !saturated);
                    // A single marker edge can overwhelm an otherwise valid dark cell.
                    // Only clean HUD lookup excludes marker pixels from the mean.
                    let terrain = valid && (!CLEAN || (mx < 222 && (mx < 135 || mx - mn < 90)));
                    if !CLEAN || terrain {
                        sum += l;
                    }
                    n += 1;
                    good += terrain as usize;
                    x += sx;
                }
                y += sy;
            }
            let idx = gy * gw + gx;
            v[idx] = sum / (if CLEAN { good } else { n }).max(1) as f32;
            m[idx] = if good * 10 >= n * 6 { 1.0 } else { 0.0 };
        }
    }
    (v, m)
}
