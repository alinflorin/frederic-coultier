//! RGBA pictures and what is done to them to be looked at: crop, resize, contrast, edges, and a grid with labels
//! drawn with a tiny digit font (no canvas, no font files).

/// An RGBA picture, 8 bits per channel.
#[derive(Clone, Debug)]
pub struct Raster {
    pub w: usize,
    pub h: usize,
    pub data: Vec<u8>,
}

/// A black-and-white picture: 1 = the piece, 0 = background.
#[derive(Clone, Debug)]
pub struct Mask {
    pub w: usize,
    pub h: usize,
    pub data: Vec<u8>,
}

pub type Color = [u8; 3];

/// A float to a byte the way a canvas does it: rounded and clamped.
pub fn byte(v: f64) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

impl Raster {
    pub fn new(w: usize, h: usize, fill: u8) -> Self {
        Self {
            w,
            h,
            data: vec![fill; w * h * 4],
        }
    }

    pub fn px(&self, x: usize, y: usize, c: usize) -> u8 {
        self.data[(y * self.w + x) * 4 + c]
    }

    /// The pixel at (x, y), the nearest one inside for coordinates outside.
    fn clamped(&self, x: i64, y: i64, c: usize) -> f64 {
        let x = x.clamp(0, self.w as i64 - 1) as usize;
        let y = y.clamp(0, self.h as i64 - 1) as usize;
        f64::from(self.px(x, y, c))
    }
}

impl Mask {
    pub fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            data: vec![0; w * h],
        }
    }

    pub fn at(&self, x: i64, y: i64) -> u8 {
        if x < 0 || y < 0 || x >= self.w as i64 || y >= self.h as i64 {
            0
        } else {
            self.data[y as usize * self.w + x as usize]
        }
    }

    pub fn area(&self) -> usize {
        self.data.iter().map(|&v| usize::from(v)).sum()
    }
}

/// A part of the picture; what is outside it is transparent.
pub fn crop(r: &Raster, x: i64, y: i64, w: usize, h: usize) -> Raster {
    let mut out = Raster::new(w, h, 0);
    for j in 0..h {
        let sy = y + j as i64;
        if sy < 0 || sy >= r.h as i64 {
            continue;
        }
        let x0 = x.max(0);
        let x1 = (x + w as i64).min(r.w as i64);
        if x1 <= x0 {
            continue;
        }
        let src = (sy as usize * r.w + x0 as usize) * 4..(sy as usize * r.w + x1 as usize) * 4;
        let at = (j * w + (x0 - x) as usize) * 4;
        out.data[at..at + src.len()].copy_from_slice(&r.data[src]);
    }
    out
}

/// Area average when shrinking, bilinear when growing.
pub fn resize(r: &Raster, w: f64, h: f64) -> Raster {
    let w = (w.round() as usize).max(1);
    let h = (h.round() as usize).max(1);
    if w == r.w && h == r.h {
        return r.clone();
    }
    let mut out = Raster::new(w, h, 0);
    let sx = r.w as f64 / w as f64;
    let sy = r.h as f64 / h as f64;
    if sx >= 1.0 && sy >= 1.0 {
        for y in 0..h {
            let y0 = y as f64 * sy;
            let y1 = ((y + 1) as f64 * sy).min(r.h as f64);
            for x in 0..w {
                let x0 = x as f64 * sx;
                let x1 = ((x + 1) as f64 * sx).min(r.w as f64);
                let mut sum = [0.0f64; 4];
                let mut n = 0.0;
                for j in y0.floor() as usize..(y1.ceil() as usize).min(r.h) {
                    let wy = ((j + 1) as f64).min(y1) - (j as f64).max(y0);
                    for i in x0.floor() as usize..(x1.ceil() as usize).min(r.w) {
                        let f = wy * (((i + 1) as f64).min(x1) - (i as f64).max(x0));
                        let k = (j * r.w + i) * 4;
                        for (c, s) in sum.iter_mut().enumerate() {
                            *s += f64::from(r.data[k + c]) * f;
                        }
                        n += f;
                    }
                }
                let o = (y * w + x) * 4;
                for c in 0..4 {
                    out.data[o + c] = byte(sum[c] / n);
                }
            }
        }
        return out;
    }
    for y in 0..h {
        let fy = ((y as f64 + 0.5) * sy - 0.5).clamp(0.0, (r.h - 1) as f64);
        let j = fy.floor() as usize;
        let ty = fy - j as f64;
        let j2 = (j + 1).min(r.h - 1);
        for x in 0..w {
            let fx = ((x as f64 + 0.5) * sx - 0.5).clamp(0.0, (r.w - 1) as f64);
            let i = fx.floor() as usize;
            let tx = fx - i as f64;
            let i2 = (i + 1).min(r.w - 1);
            for c in 0..4 {
                let top = f64::from(r.px(i, j, c)) * (1.0 - tx) + f64::from(r.px(i2, j, c)) * tx;
                let bot = f64::from(r.px(i, j2, c)) * (1.0 - tx) + f64::from(r.px(i2, j2, c)) * tx;
                out.data[(y * w + x) * 4 + c] = byte(top * (1.0 - ty) + bot * ty);
            }
        }
    }
    out
}

/// Shrinks so the longer side is at most `max` (never enlarges). Returns the factor applied.
pub fn fit(r: &Raster, max: f64) -> (Raster, f64) {
    let scale = (max / r.w.max(r.h) as f64).min(1.0);
    if scale >= 1.0 {
        (r.clone(), 1.0)
    } else {
        (resize(r, r.w as f64 * scale, r.h as f64 * scale), scale)
    }
}

/// Puts transparent pixels on white, so a cut-out piece is readable.
pub fn flatten(r: &Raster) -> Raster {
    let mut out = Raster::new(r.w, r.h, 255);
    for i in 0..r.w * r.h {
        let a = f64::from(r.data[i * 4 + 3]) / 255.0;
        for c in 0..3 {
            out.data[i * 4 + c] = byte(f64::from(r.data[i * 4 + c]) * a + 255.0 * (1.0 - a));
        }
    }
    out
}

pub fn has_alpha(r: &Raster) -> bool {
    let n = r
        .data
        .iter()
        .skip(3)
        .step_by(4)
        .filter(|&&a| a < 250)
        .count();
    n as f64 > (r.w * r.h) as f64 * 0.02
}

pub fn luma(r: &Raster) -> Vec<f64> {
    (0..r.w * r.h)
        .map(|i| {
            0.299 * f64::from(r.data[i * 4])
                + 0.587 * f64::from(r.data[i * 4 + 1])
                + 0.114 * f64::from(r.data[i * 4 + 2])
        })
        .collect()
}

pub fn to_gray(r: &Raster) -> Raster {
    let l = luma(r);
    let mut out = Raster::new(r.w, r.h, 255);
    for (i, v) in l.iter().enumerate() {
        let v = byte(*v);
        out.data[i * 4..i * 4 + 3].fill(v);
    }
    out
}

/// Stretches the contrast (1% and 99% of each channel become black and white) and sharpens a little.
pub fn enhance(r: &Raster) -> Raster {
    let mut out = Raster::new(r.w, r.h, 255);
    let total = (r.w * r.h) as f64;
    let mut lo = [0usize; 3];
    let mut hi = [255usize; 3];
    for c in 0..3 {
        let mut hist = [0u32; 256];
        for i in 0..r.w * r.h {
            hist[usize::from(r.data[i * 4 + c])] += 1;
        }
        let mut acc = 0.0;
        for (v, n) in hist.iter().enumerate() {
            acc += f64::from(*n);
            if acc >= total * 0.01 {
                lo[c] = v;
                break;
            }
        }
        acc = 0.0;
        for v in (0..256).rev() {
            acc += f64::from(hist[v]);
            if acc >= total * 0.01 {
                hi[c] = v;
                break;
            }
        }
        if hi[c] < lo[c] + 8 {
            lo[c] = 0;
            hi[c] = 255;
        }
    }
    for y in 0..r.h as i64 {
        for x in 0..r.w as i64 {
            for c in 0..3 {
                // unsharp mask: the pixel plus its difference from the 4-neighbour average
                let blur = (r.clamped(x - 1, y, c)
                    + r.clamped(x + 1, y, c)
                    + r.clamped(x, y - 1, c)
                    + r.clamped(x, y + 1, c))
                    / 4.0;
                let here = r.clamped(x, y, c);
                let v = here + 0.8 * (here - blur);
                let (l, h) = (lo[c] as f64, hi[c] as f64);
                out.data[(y as usize * r.w + x as usize) * 4 + c] = byte((v - l) / (h - l) * 255.0);
            }
        }
    }
    out
}

/// Edges (Sobel) as dark lines on white: the shape of a piece without its shading.
pub fn edges(r: &Raster) -> Raster {
    let l = luma(r);
    let at = |x: i64, y: i64| {
        l[y.clamp(0, r.h as i64 - 1) as usize * r.w + x.clamp(0, r.w as i64 - 1) as usize]
    };
    let mut mag = vec![0.0f64; r.w * r.h];
    for y in 0..r.h as i64 {
        for x in 0..r.w as i64 {
            let gx = -at(x - 1, y - 1) - 2.0 * at(x - 1, y) - at(x - 1, y + 1)
                + at(x + 1, y - 1)
                + 2.0 * at(x + 1, y)
                + at(x + 1, y + 1);
            let gy = -at(x - 1, y - 1) - 2.0 * at(x, y - 1) - at(x + 1, y - 1)
                + at(x - 1, y + 1)
                + 2.0 * at(x, y + 1)
                + at(x + 1, y + 1);
            mag[y as usize * r.w + x as usize] = gx.hypot(gy);
        }
    }
    // scale so the 99th percentile is fully dark
    let mut sorted = mag.clone();
    sorted.sort_by(f64::total_cmp);
    let p99 = sorted
        .get((sorted.len() as f64 * 0.99).floor() as usize)
        .copied()
        .unwrap_or(1.0);
    let reference = p99.max(8.0);
    let mut out = Raster::new(r.w, r.h, 255);
    for (i, m) in mag.iter().enumerate() {
        let v = byte(255.0 - (m / reference * 255.0).min(255.0));
        out.data[i * 4..i * 4 + 3].fill(v);
    }
    out
}

// ---- drawing (a 3x5 font, so no canvas is needed) ----

/// Each glyph is 3 columns by 5 rows, row by row.
fn glyph(ch: char) -> Option<&'static str> {
    Some(match ch.to_ascii_lowercase() {
        '0' => "111101101101111",
        '1' => "010110010010111",
        '2' => "111001111100111",
        '3' => "111001111001111",
        '4' => "101101111001001",
        '5' => "111100111001111",
        '6' => "111100111101111",
        '7' => "111001001001001",
        '8' => "111101111101111",
        '9' => "111101111001111",
        '-' => "000000111000000",
        '.' => "000000000000010",
        '#' => "101111101111101",
        ':' => "000010000010000",
        'a' => "010101111101101",
        'b' => "110101110101110",
        'c' => "011100100100011",
        'd' => "110101101101110",
        'e' => "111100110100111",
        'f' => "111100110100100",
        'g' => "011100101101011",
        'h' => "101101111101101",
        'i' => "111010010010111",
        'k' => "101101110101101",
        'l' => "100100100100111",
        'm' => "101111111101101",
        'n' => "110101101101101",
        'o' => "010101101101010",
        'p' => "110101110100100",
        'r' => "110101110101101",
        's' => "011100010001110",
        't' => "111010010010010",
        'u' => "101101101101111",
        'w' => "101101111111101",
        _ => return None,
    })
}

pub fn set_pixel(r: &mut Raster, x: f64, y: f64, c: Color, alpha: f64) {
    let (x, y) = (x.round(), y.round());
    if x < 0.0 || y < 0.0 || x >= r.w as f64 || y >= r.h as f64 {
        return;
    }
    let k = (y as usize * r.w + x as usize) * 4;
    for (i, v) in c.iter().enumerate() {
        r.data[k + i] = byte(f64::from(r.data[k + i]) * (1.0 - alpha) + f64::from(*v) * alpha);
    }
}

/// Writes digits and a few letters with a background box so they read on any picture.
pub fn draw_text(r: &mut Raster, text: &str, x: f64, y: f64, scale: usize, fg: Color, bg: Color) {
    let s = scale as f64;
    let n = text.chars().count() as f64;
    let (w, h) = (n * 4.0 * s + s, 5.0 * s + 2.0 * s);
    for j in 0..h as usize {
        for i in 0..w as usize {
            set_pixel(r, x + i as f64, y + j as f64, bg, 0.75);
        }
    }
    let mut cx = x + s;
    for ch in text.chars() {
        if let Some(g) = glyph(ch).map(str::as_bytes) {
            for j in 0..5 {
                for i in 0..3 {
                    if g[j * 3 + i] == b'1' {
                        for a in 0..scale {
                            for b in 0..scale {
                                let px = cx + (i * scale + a) as f64;
                                let py = y + ((j + 1) * scale + b) as f64;
                                set_pixel(r, px, py, fg, 1.0);
                            }
                        }
                    }
                }
            }
        }
        cx += 4.0 * s;
    }
}

pub fn draw_line(r: &mut Raster, x0: f64, y0: f64, x1: f64, y1: f64, c: Color, alpha: f64) {
    let n = (x1 - x0).abs().max((y1 - y0).abs()).ceil() as usize;
    for i in 0..=n {
        let t = if n == 0 { 0.0 } else { i as f64 / n as f64 };
        set_pixel(r, x0 + (x1 - x0) * t, y0 + (y1 - y0) * t, c, alpha);
    }
}

/// A nice step (1, 2, 5 times a power of ten) so a grid has about `count` lines across `span` units.
pub fn nice_step(span: f64, count: f64) -> f64 {
    let raw = span / count;
    let p = 10f64.powf(raw.log10().floor());
    let f = raw / p;
    let k = if f < 1.5 {
        1.0
    } else if f < 3.5 {
        2.0
    } else if f < 7.5 {
        5.0
    } else {
        10.0
    };
    k * p
}

/// Draws a grid labelled with the coordinates of the ORIGINAL picture: `origin` is where the shown area starts in
/// it and `scale` how many shown pixels one original pixel is. The agent reads positions off the labels.
pub fn draw_grid(r: &mut Raster, origin: (f64, f64), scale: f64) -> f64 {
    let step = nice_step(r.w.max(r.h) as f64 / scale, 8.0);
    let font = ((r.w.min(r.h) as f64 / 320.0).round() as usize).max(1);
    let (line, label, back) = ([255, 40, 160], [255, 255, 255], [120, 0, 70]);
    let (w, h) = (r.w as f64, r.h as f64);
    let first = |o: f64| (o / step).ceil() * step;
    let mut gx = first(origin.0);
    while (gx - origin.0) * scale < w {
        let x = (gx - origin.0) * scale;
        draw_line(r, x, 0.0, x, h, line, 0.45);
        gx += step;
    }
    let mut gy = first(origin.1);
    while (gy - origin.1) * scale < h {
        let y = (gy - origin.1) * scale;
        draw_line(r, 0.0, y, w, y, line, 0.45);
        gy += step;
    }
    let mut gx = first(origin.0);
    while (gx - origin.0) * scale < w {
        draw_text(
            r,
            &format!("{}", gx.round()),
            (gx - origin.0) * scale + 2.0,
            2.0,
            font,
            label,
            back,
        );
        gx += step;
    }
    let mut gy = first(origin.1);
    while (gy - origin.1) * scale < h {
        draw_text(
            r,
            &format!("{}", gy.round()),
            2.0,
            (gy - origin.1) * scale + 2.0,
            font,
            label,
            back,
        );
        gy += step;
    }
    step
}

/// A numbered cross at each point (original coordinates), to check a guess against the picture.
pub fn draw_marks(r: &mut Raster, origin: (f64, f64), scale: f64, points: &[(f64, f64)]) {
    let font = ((r.w.min(r.h) as f64 / 320.0).round() as usize).max(1);
    let arm = 6.0 * font as f64;
    for (i, (px, py)) in points.iter().enumerate() {
        let x = (px - origin.0) * scale;
        let y = (py - origin.1) * scale;
        draw_line(r, x - arm, y, x + arm, y, [255, 0, 0], 1.0);
        draw_line(r, x, y - arm, x, y + arm, [255, 0, 0], 1.0);
        draw_text(
            r,
            &format!("#{}", i + 1),
            x + arm / 2.0,
            y + arm / 2.0,
            font,
            [255, 255, 255],
            [160, 0, 0],
        );
    }
}
