//! Finding the piece in a picture: silhouette (transparency, or distance from the backdrop colour with an Otsu
//! threshold), morphology, outlines, comparison of two silhouettes, dominant colours.

use std::collections::HashMap;

use super::raster::{Color, Mask, Raster, byte, has_alpha, resize};

/// The colour of the backdrop: the median of the picture's border pixels.
pub fn backdrop(r: &Raster) -> Color {
    let edge = ((r.w.min(r.h) as f64 * 0.02).round() as usize).max(1);
    let mut ch: [Vec<u8>; 3] = Default::default();
    for y in 0..r.h {
        for x in 0..r.w {
            if x >= edge && x < r.w - edge.min(r.w) && y >= edge && y < r.h - edge.min(r.h) {
                continue;
            }
            for (c, v) in ch.iter_mut().enumerate() {
                v.push(r.px(x, y, c));
            }
        }
    }
    let mut out = [255u8; 3];
    for (c, v) in ch.iter_mut().enumerate() {
        v.sort_unstable();
        if let Some(m) = v.get(v.len() >> 1) {
            out[c] = *m;
        }
    }
    out
}

/// Otsu's threshold of a histogram of 0..255 values.
pub fn otsu(hist: &[u32; 256]) -> f64 {
    let total: f64 = hist.iter().map(|&n| f64::from(n)).sum();
    let sum: f64 = hist
        .iter()
        .enumerate()
        .map(|(i, &n)| i as f64 * f64::from(n))
        .sum();
    let (mut wb, mut sb, mut best, mut best_t) = (0.0, 0.0, 0.0, 0usize);
    for (t, &n) in hist.iter().enumerate() {
        wb += f64::from(n);
        if wb == 0.0 {
            continue;
        }
        let wf = total - wb;
        if wf == 0.0 {
            break;
        }
        sb += t as f64 * f64::from(n);
        let mb = sb / wb;
        let mf = (sum - sb) / wf;
        let between = wb * wf * (mb - mf).powi(2);
        if between > best {
            best = between;
            best_t = t;
        }
    }
    best_t as f64
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MaskOptions {
    /// Distance from the backdrop colour (0..255) above which a pixel is the piece; default: found automatically.
    pub threshold: Option<f64>,
    /// Holes smaller than this share of the piece (percent) are filled (stones, highlights). Default 0.3.
    pub fill: Option<f64>,
    /// The piece is the backdrop colour and the backdrop is the rest.
    pub invert: bool,
    /// Components smaller than this share of the biggest (percent) are dropped as dust. Default 2.
    pub dust: Option<f64>,
}

#[derive(Debug)]
pub struct MaskResult {
    pub mask: Mask,
    pub threshold: f64,
    /// None: the picture is transparent around the piece.
    pub backdrop: Option<Color>,
}

/// Separates the piece from its backdrop: transparency if the picture has any, else distance from the border colour.
pub fn segment(r: &Raster, o: &MaskOptions) -> MaskResult {
    let n = r.w * r.h;
    let mut m = Mask::new(r.w, r.h);
    let threshold;
    let mut bg = None;
    if has_alpha(r) {
        threshold = o.threshold.unwrap_or(128.0);
        for i in 0..n {
            m.data[i] = u8::from(f64::from(r.data[i * 4 + 3]) > threshold);
        }
    } else {
        let b = backdrop(r);
        bg = Some(b);
        let mut dist = vec![0u8; n];
        let mut hist = [0u32; 256];
        for i in 0..n {
            let d = (0..3)
                .map(|c| (f64::from(r.data[i * 4 + c]) - f64::from(b[c])).powi(2))
                .sum::<f64>()
                .sqrt()
                / std::f64::consts::SQRT_2;
            let d = d.min(255.0) as u8;
            dist[i] = d;
            hist[usize::from(d)] += 1;
        }
        threshold = o.threshold.unwrap_or_else(|| (otsu(&hist) * 0.7).max(12.0));
        for i in 0..n {
            m.data[i] = u8::from(f64::from(dist[i]) > threshold);
        }
    }
    let radius = ((r.w.min(r.h) as f64 / 400.0).round() as usize).max(1);
    let mut out = open(&close(&m, radius), 1);
    out = keep_main(&out, o.dust.unwrap_or(2.0) / 100.0);
    out = fill_holes(&out, o.fill.unwrap_or(0.3) / 100.0);
    if o.invert {
        for v in &mut out.data {
            *v = 1 - *v;
        }
    }
    MaskResult {
        mask: out,
        threshold,
        backdrop: bg,
    }
}

/// Square structuring element of radius r; what is outside the picture counts as empty.
fn dilate(m: &Mask, r: usize) -> Mask {
    let pass = |src: &[u8], w: usize, h: usize, horizontal: bool| {
        let mut out = vec![0u8; w * h];
        let (outer, inner) = if horizontal { (h, w) } else { (w, h) };
        let idx = |o: usize, i: usize| if horizontal { o * w + i } else { i * w + o };
        for o in 0..outer {
            // prefix counts of set pixels along the line
            let mut pre = vec![0u32; inner + 1];
            for i in 0..inner {
                pre[i + 1] = pre[i] + u32::from(src[idx(o, i)] != 0);
            }
            for i in 0..inner {
                let (a, b) = (i.saturating_sub(r), (i + r + 1).min(inner));
                out[idx(o, i)] = u8::from(pre[b] > pre[a]);
            }
        }
        out
    };
    let tmp = pass(&m.data, m.w, m.h, true);
    Mask {
        w: m.w,
        h: m.h,
        data: pass(&tmp, m.w, m.h, false),
    }
}

fn invert(m: &Mask) -> Mask {
    Mask {
        w: m.w,
        h: m.h,
        data: m.data.iter().map(|v| 1 - v).collect(),
    }
}

/// Removes specks and thin bridges.
pub fn open(m: &Mask, r: usize) -> Mask {
    dilate(&invert(&dilate(&invert(m), r)), r)
}

/// Closes pin holes and hairline gaps.
pub fn close(m: &Mask, r: usize) -> Mask {
    invert(&dilate(&invert(&dilate(m, r)), r))
}

#[derive(Clone, Debug)]
pub struct Component {
    pub label: i32,
    pub area: usize,
    pub x0: usize,
    pub y0: usize,
    pub x1: usize,
    pub y1: usize,
}

/// 4-connected components of the pixels equal to `value`.
pub fn components(m: &Mask, value: u8) -> (Vec<i32>, Vec<Component>) {
    let mut labels = vec![-1i32; m.w * m.h];
    let mut list: Vec<Component> = Vec::new();
    let mut stack = Vec::new();
    for s in 0..labels.len() {
        if m.data[s] != value || labels[s] >= 0 {
            continue;
        }
        let mut c = Component {
            label: list.len() as i32,
            area: 0,
            x0: m.w,
            y0: m.h,
            x1: 0,
            y1: 0,
        };
        labels[s] = c.label;
        stack.push(s);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % m.w, i / m.w);
            c.area += 1;
            c.x0 = c.x0.min(x);
            c.x1 = c.x1.max(x);
            c.y0 = c.y0.min(y);
            c.y1 = c.y1.max(y);
            let around = [
                (x > 0).then(|| i - 1),
                (x + 1 < m.w).then(|| i + 1),
                (y > 0).then(|| i - m.w),
                (y + 1 < m.h).then(|| i + m.w),
            ];
            for j in around.into_iter().flatten() {
                if m.data[j] == value && labels[j] < 0 {
                    labels[j] = c.label;
                    stack.push(j);
                }
            }
        }
        list.push(c);
    }
    (labels, list)
}

/// Keeps the components that are at least `min` of the biggest one's area (a pair of earrings stays whole).
pub fn keep_main(m: &Mask, min: f64) -> Mask {
    let (labels, list) = components(m, 1);
    let biggest = list.iter().map(|c| c.area).max().unwrap_or(0) as f64;
    let keep: Vec<bool> = list
        .iter()
        .map(|c| c.area as f64 >= biggest * min)
        .collect();
    let mut out = Mask::new(m.w, m.h);
    for (i, &l) in labels.iter().enumerate() {
        if l >= 0 && keep[l as usize] {
            out.data[i] = 1;
        }
    }
    out
}

/// Fills the background islands that do not touch the border and are smaller than `max` of the piece.
pub fn fill_holes(m: &Mask, max: f64) -> Mask {
    let (labels, list) = components(m, 0);
    let total = m.area() as f64;
    let mut out = m.clone();
    let fill: Vec<bool> = list
        .iter()
        .map(|c| {
            let touches = c.x0 == 0 || c.y0 == 0 || c.x1 == m.w - 1 || c.y1 == m.h - 1;
            !touches && c.area as f64 <= total * max
        })
        .collect();
    for (i, &l) in labels.iter().enumerate() {
        if l >= 0 && fill[l as usize] {
            out.data[i] = 1;
        }
    }
    out
}

/// The box around all set pixels (x1 and y1 exclusive).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub x0: usize,
    pub y0: usize,
    pub x1: usize,
    pub y1: usize,
}

pub fn bounds(m: &Mask) -> Option<Bounds> {
    let mut b: Option<Bounds> = None;
    for y in 0..m.h {
        for x in 0..m.w {
            if m.data[y * m.w + x] != 0 {
                let e = b.get_or_insert(Bounds {
                    x0: x,
                    y0: y,
                    x1: x + 1,
                    y1: y + 1,
                });
                e.x0 = e.x0.min(x);
                e.y0 = e.y0.min(y);
                e.x1 = e.x1.max(x + 1);
                e.y1 = e.y1.max(y + 1);
            }
        }
    }
    b
}

/// A coloured preview: the piece tinted, the rest greyed, its outline in red.
pub fn preview(r: &Raster, m: &Mask) -> Raster {
    let mut out = Raster::new(r.w, r.h, 255);
    for y in 0..r.h as i64 {
        for x in 0..r.w as i64 {
            let i = y as usize * r.w + x as usize;
            let inside = m.data[i] != 0;
            let edge = inside
                && (m.at(x - 1, y) == 0
                    || m.at(x + 1, y) == 0
                    || m.at(x, y - 1) == 0
                    || m.at(x, y + 1) == 0);
            for c in 0..3 {
                let v = f64::from(r.data[i * 4 + c]);
                out.data[i * 4 + c] = byte(if edge {
                    if c == 0 { 255.0 } else { 0.0 }
                } else if inside {
                    v * 0.75 + if c == 2 { 64.0 } else { 0.0 }
                } else {
                    v * 0.25 + 255.0 * 0.5
                });
            }
        }
    }
    out
}

// ---- contours ----

pub type Pt = (f64, f64);

#[derive(Clone, Debug)]
pub struct Loop {
    pub points: Vec<Pt>,
    pub area: f64,
    pub hole: bool,
}

/// The outlines of the set pixels as closed polylines (pixel units, y down). Outer outlines run one way and holes the
/// other, so the sign of the area tells them apart.
pub fn trace_loops(m: &Mask) -> Vec<Loop> {
    let w1 = m.w + 1;
    let key = |x: usize, y: usize| y * w1 + x;
    let mut next: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut order: Vec<usize> = Vec::new();
    let mut add = |x0: usize, y0: usize, x1: usize, y1: usize| {
        let e = next.entry(key(x0, y0)).or_insert_with(|| {
            order.push(key(x0, y0));
            Vec::new()
        });
        e.push(key(x1, y1));
    };
    for y in 0..m.h {
        for x in 0..m.w {
            if m.data[y * m.w + x] == 0 {
                continue;
            }
            let (xi, yi) = (x as i64, y as i64);
            if m.at(xi, yi - 1) == 0 {
                add(x, y, x + 1, y);
            }
            if m.at(xi + 1, yi) == 0 {
                add(x + 1, y, x + 1, y + 1);
            }
            if m.at(xi, yi + 1) == 0 {
                add(x + 1, y + 1, x, y + 1);
            }
            if m.at(xi - 1, yi) == 0 {
                add(x, y + 1, x, y);
            }
        }
    }
    let dir = |from: usize, to: usize| {
        let (cx, cy, nx, ny) = (from % w1, from / w1, to % w1, to / w1);
        if nx > cx {
            0
        } else if ny > cy {
            1
        } else if nx < cx {
            2
        } else {
            3
        }
    };
    let mut loops = Vec::new();
    for &start in &order {
        while next.get(&start).is_some_and(|v| !v.is_empty()) {
            let mut pts: Vec<Pt> = Vec::new();
            let mut cur = start;
            let mut prev_dir: i32 = -1;
            loop {
                let Some(outs) = next.get_mut(&cur).filter(|v| !v.is_empty()) else {
                    break;
                };
                let mut pick = 0;
                if outs.len() > 1 && prev_dir >= 0 {
                    // at a pinch point turn consistently so diagonal neighbours stay separate
                    let want = (prev_dir + 1) % 4;
                    pick = outs.iter().position(|&k| dir(cur, k) == want).unwrap_or(0);
                }
                let to = outs.remove(pick);
                prev_dir = dir(cur, to);
                pts.push(((cur % w1) as f64, (cur / w1) as f64));
                cur = to;
                if cur == start {
                    break;
                }
            }
            if pts.len() >= 3 {
                let a = shoelace(&pts);
                loops.push(Loop {
                    points: pts,
                    area: a.abs(),
                    hole: a < 0.0,
                });
            }
        }
    }
    loops.sort_by(|p, q| q.area.total_cmp(&p.area));
    loops
}

/// Signed area (y down: outer loops, with the piece on their left, come out positive).
pub fn shoelace(p: &[Pt]) -> f64 {
    let mut a = 0.0;
    for i in 0..p.len() {
        let (x0, y0) = p[i];
        let (x1, y1) = p[(i + 1) % p.len()];
        a += x0 * y1 - x1 * y0;
    }
    a / 2.0
}

/// Averages each point with its neighbours (removes the pixel staircase).
pub fn smooth(p: &[Pt], radius: usize) -> Vec<Pt> {
    let n = p.len();
    if n < 2 * radius + 3 {
        return p.to_vec();
    }
    (0..n)
        .map(|i| {
            let (mut x, mut y) = (0.0, 0.0);
            for k in 0..=2 * radius {
                let q = p[(i + n + k - radius) % n];
                x += q.0;
                y += q.1;
            }
            let d = (2 * radius + 1) as f64;
            (x / d, y / d)
        })
        .collect()
}

/// Douglas-Peucker for a closed loop (split at the two points farthest apart).
pub fn simplify_loop(p: &[Pt], tol: f64) -> Vec<Pt> {
    if p.len() <= 4 {
        return p.to_vec();
    }
    let mut a = 0;
    for i in 1..p.len() {
        if p[i].0 + p[i].1 < p[a].0 + p[a].1 {
            a = i;
        }
    }
    let (mut b, mut far) = (a, -1.0);
    for (i, q) in p.iter().enumerate() {
        let d = (q.0 - p[a].0).hypot(q.1 - p[a].1);
        if d > far {
            far = d;
            b = i;
        }
    }
    let mut rot: Vec<Pt> = p[a..].to_vec();
    rot.extend_from_slice(&p[..a]);
    let k = (b + p.len() - a) % p.len();
    let first = dp(&rot[..=k], tol);
    let mut tail = rot[k..].to_vec();
    tail.push(rot[0]);
    let second = dp(&tail, tol);
    let mut out = first[..first.len() - 1].to_vec();
    out.extend_from_slice(&second[..second.len() - 1]);
    out
}

fn dp(p: &[Pt], tol: f64) -> Vec<Pt> {
    if p.len() < 3 {
        return p.to_vec();
    }
    let (a, b) = (p[0], p[p.len() - 1]);
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx.hypot(dy);
    let (mut worst, mut at) = (-1.0, 0);
    for (i, q) in p.iter().enumerate().take(p.len() - 1).skip(1) {
        let d = if len == 0.0 {
            (q.0 - a.0).hypot(q.1 - a.1)
        } else {
            (dy * q.0 - dx * q.1 + b.0 * a.1 - b.1 * a.0).abs() / len
        };
        if d > worst {
            worst = d;
            at = i;
        }
    }
    if worst <= tol {
        return vec![a, b];
    }
    let mut out = dp(&p[..=at], tol);
    out.pop();
    out.extend(dp(&p[at..], tol));
    out
}

// ---- comparing two silhouettes ----

const SIDE: usize = 256;

pub struct Normalized {
    pub mask: Mask,
    pub bx: Bounds,
}

/// The piece cropped to its box, scaled to fit a square (one scale for both axes) and centred.
pub fn normalize(m: &Mask) -> Option<Normalized> {
    let bx = bounds(m)?;
    let (bw, bh) = (bx.x1 - bx.x0, bx.y1 - bx.y0);
    let scale = (SIDE - 8) as f64 / bw.max(bh) as f64;
    let mut gray = Raster::new(bw, bh, 0);
    for y in 0..bh {
        for x in 0..bw {
            if m.data[(bx.y0 + y) * m.w + bx.x0 + x] != 0 {
                gray.data[(y * bw + x) * 4..(y * bw + x) * 4 + 3].fill(255);
            }
        }
    }
    let small = resize(&gray, bw as f64 * scale, bh as f64 * scale);
    let mut out = Mask::new(SIDE, SIDE);
    let ox = ((SIDE as f64 - small.w as f64) / 2.0).round() as usize;
    let oy = ((SIDE as f64 - small.h as f64) / 2.0).round() as usize;
    for y in 0..small.h {
        for x in 0..small.w {
            if small.px(x, y, 0) > 127 && y + oy < SIDE && x + ox < SIDE {
                out.data[(y + oy) * SIDE + x + ox] = 1;
            }
        }
    }
    Some(Normalized { mask: out, bx })
}

#[derive(Clone, Copy, Debug)]
pub struct Band {
    pub from: f64,
    pub to: f64,
    pub reference: f64,
    pub model: f64,
}

pub struct Comparison {
    pub iou: f64,
    /// Share of the union the model misses / has outside the reference.
    pub missing: f64,
    pub extra: f64,
    /// Width of the piece per horizontal band from the top, as a share of the reference's height.
    pub bands: Vec<Band>,
    /// Width over height: (reference, model).
    pub aspect: (f64, f64),
    pub image: Raster,
}

/// How far a model silhouette is from a reference one: overlap, and a picture of where they differ.
pub fn compare(reference: &Mask, model: &Mask, bands: usize) -> Result<Comparison, String> {
    let a = normalize(reference).ok_or("the picture has no silhouette to compare")?;
    let b = normalize(model).ok_or("the model has no silhouette to compare")?;
    let (mut both, mut only, mut extra) = (0usize, 0usize, 0usize);
    let mut image = Raster::new(SIDE, SIDE, 255);
    for i in 0..SIDE * SIDE {
        let (p, q) = (a.mask.data[i] != 0, b.mask.data[i] != 0);
        let c: Color = match (p, q) {
            (true, true) => {
                both += 1;
                [150, 150, 150]
            }
            (true, false) => {
                only += 1;
                [230, 40, 40] // in the reference, missing from the model
            }
            (false, true) => {
                extra += 1;
                [40, 90, 230] // in the model, not in the reference
            }
            _ => [255, 255, 255],
        };
        image.data[i * 4..i * 4 + 3].copy_from_slice(&c);
    }
    let union = ((both + only + extra).max(1)) as f64;
    let profile = |m: &Mask, bx: Bounds| -> Vec<f64> {
        let hh = bx.y1 - bx.y0;
        (0..bands)
            .map(|k| {
                let y0 = bx.y0 + k * hh / bands;
                let y1 = bx.y0 + ((k + 1) * hh / bands).max(k * hh / bands + 1);
                let (mut width, mut rows) = (0usize, 0usize);
                for y in y0..y1 {
                    let row = &m.data[y * m.w..(y + 1) * m.w];
                    if let (Some(f), Some(l)) = (
                        row.iter().position(|&v| v != 0),
                        row.iter().rposition(|&v| v != 0),
                    ) {
                        width += l - f + 1;
                    }
                    rows += 1;
                }
                width as f64 / rows.max(1) as f64 / hh as f64
            })
            .collect()
    };
    let box_a = bounds(&a.mask).ok_or("empty")?;
    let box_b = bounds(&b.mask).ok_or("empty")?;
    let pa = profile(&a.mask, box_a);
    let pb = profile(&b.mask, box_b);
    let h_a = (box_a.y1 - box_a.y0) as f64;
    let h_b = (box_b.y1 - box_b.y0) as f64;
    Ok(Comparison {
        iou: both as f64 / union,
        missing: only as f64 / union,
        extra: extra as f64 / union,
        // the profiles are shares of each piece's own height; restate both against the reference height
        bands: pa
            .iter()
            .enumerate()
            .map(|(k, v)| Band {
                from: k as f64 / bands as f64,
                to: (k + 1) as f64 / bands as f64,
                reference: *v,
                model: pb[k] * h_b / h_a,
            })
            .collect(),
        aspect: (
            (a.bx.x1 - a.bx.x0) as f64 / (a.bx.y1 - a.bx.y0) as f64,
            (b.bx.x1 - b.bx.x0) as f64 / (b.bx.y1 - b.bx.y0) as f64,
        ),
        image,
    })
}

// ---- colours ----

/// The main colours of the piece (or of the whole picture): 4 bits per channel, most common first, as (hex, share).
pub fn dominant_colors(r: &Raster, m: Option<&Mask>, count: usize) -> Vec<(String, f64)> {
    struct Bin {
        key: u32,
        n: usize,
        sum: [f64; 3],
    }
    let mut bins: Vec<Bin> = Vec::new();
    let mut at: HashMap<u32, usize> = HashMap::new();
    let mut total = 0usize;
    for i in 0..r.w * r.h {
        if m.is_some_and(|m| m.data[i] == 0) {
            continue;
        }
        let v = [r.data[i * 4], r.data[i * 4 + 1], r.data[i * 4 + 2]];
        let key = (u32::from(v[0] >> 4) << 8) | (u32::from(v[1] >> 4) << 4) | u32::from(v[2] >> 4);
        let k = *at.entry(key).or_insert_with(|| {
            bins.push(Bin {
                key,
                n: 0,
                sum: [0.0; 3],
            });
            bins.len() - 1
        });
        bins[k].n += 1;
        for c in 0..3 {
            bins[k].sum[c] += f64::from(v[c]);
        }
        total += 1;
    }
    bins.sort_by(|p, q| q.n.cmp(&p.n).then(p.key.cmp(&q.key)));
    bins.iter()
        .take(count)
        .map(|e| {
            let h = |c: usize| format!("{:02x}", byte(e.sum[c] / e.n as f64));
            (
                format!("#{}{}{}", h(0), h(1), h(2)),
                e.n as f64 / total.max(1) as f64,
            )
        })
        .collect()
}
