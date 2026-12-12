//! Looking at pictures for the agent: the pictures of the conversation (numbered), and the image processing
//! behind the `img` commands (zoom, grid, silhouette, outline, colours, comparison with a render).
//! Pure Rust on top of the `image` crate for decoding and encoding; everything else is here.

pub mod mask;
pub mod raster;

use std::io::Cursor;
use std::sync::{Arc, Mutex, OnceLock};

use mask::{MaskOptions, Pt};
use raster::Raster;

/// What the agent is shown is at most this many pixels on the long side (the API shrinks anything bigger).
pub const SHOW_MAX: f64 = 1568.0;
/// Masks and outlines are computed at this size, then scaled back to the original's pixels.
const WORK_MAX: f64 = 1200.0;
/// A 10 MB photo can be 50 megapixels: bigger ones are shrunk after decoding.
const MAX_PIXELS: usize = 36_000_000;

// ---- the pictures of the conversation ----

#[derive(Clone, Debug)]
pub struct Picture {
    /// The number the agent uses (`#1`, `img view 1`).
    pub n: usize,
    /// Made by a command (`shot`, `img view`) rather than sent by the user.
    pub made: bool,
    pub name: String,
    pub bytes: Arc<Vec<u8>>,
    /// Millimetres per pixel, once `img scale` has been used.
    pub scale: Option<f64>,
}

#[derive(Default)]
struct Book {
    list: Vec<Picture>,
    next: usize,
}

/// The pictures of the open conversation. The chat registers what the user sends, the commands what they show.
#[derive(Default)]
pub struct Pictures(Mutex<Book>);

/// More than this and the oldest made pictures are forgotten.
const KEEP: usize = 60;

impl Pictures {
    fn book(&self) -> std::sync::MutexGuard<'_, Book> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Adds a picture and returns its number. The same picture sent twice by the user keeps one number.
    pub fn add(&self, made: bool, name: &str, bytes: Vec<u8>) -> usize {
        let mut b = self.book();
        if !made
            && let Some(p) = b
                .list
                .iter()
                .find(|p| !p.made && p.bytes.as_slice() == bytes.as_slice())
        {
            return p.n;
        }
        b.next += 1;
        let n = b.next;
        b.list.push(Picture {
            n,
            made,
            name: name.to_string(),
            bytes: Arc::new(bytes),
            scale: None,
        });
        while b.list.len() > KEEP {
            match b.list.iter().position(|p| p.made) {
                Some(i) => {
                    b.list.remove(i);
                }
                None => {
                    b.list.remove(0);
                }
            }
        }
        n
    }

    /// A new conversation: forget everything.
    pub fn clear(&self) {
        *self.book() = Book::default();
    }

    pub fn list(&self) -> Vec<Picture> {
        self.book().list.clone()
    }

    /// `3`, `#3` or `last` (the user's latest picture, else the latest) to a picture.
    pub fn pick(&self, r: Option<&str>) -> Result<Picture, String> {
        let b = self.book();
        if b.list.is_empty() {
            return Err("there are no pictures in this conversation".into());
        }
        let r = r.ok_or("say which picture: a number from `img ls`, or `last`")?;
        if r == "last" {
            return Ok(b
                .list
                .iter()
                .rev()
                .find(|p| !p.made)
                .or(b.list.last())
                .cloned()
                .unwrap());
        }
        let n: usize = r.trim_start_matches('#').parse().map_err(|_| {
            format!("the picture number must be a number from `img ls`, or `last`, got {r:?}")
        })?;
        b.list
            .iter()
            .find(|p| p.n == n)
            .cloned()
            .ok_or_else(|| format!("no picture #{n}; `img ls` lists {}", b.list.len()))
    }

    pub fn set_scale(&self, n: usize, mm_per_px: f64) {
        if let Some(p) = self.book().list.iter_mut().find(|p| p.n == n) {
            p.scale = Some(mm_per_px);
        }
    }
}

/// The one list of the app: the chat panel fills it, every agent connection reads it.
pub fn shared() -> Arc<Pictures> {
    static SHARED: OnceLock<Arc<Pictures>> = OnceLock::new();
    SHARED.get_or_init(Arc::default).clone()
}

// ---- decoding and encoding ----

pub fn decode(bytes: &[u8]) -> Result<Raster, String> {
    let img = image::load_from_memory(bytes)
        .map_err(|e| format!("this picture cannot be read: {e}"))?
        .to_rgba8();
    let r = Raster {
        w: img.width() as usize,
        h: img.height() as usize,
        data: img.into_raw(),
    };
    if r.w * r.h > MAX_PIXELS {
        let k = (MAX_PIXELS as f64 / (r.w * r.h) as f64).sqrt();
        return Ok(raster::resize(
            &r,
            (r.w as f64 * k).floor(),
            (r.h as f64 * k).floor(),
        ));
    }
    Ok(r)
}

pub fn encode(r: &Raster) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    if let Some(img) = image::RgbaImage::from_raw(r.w as u32, r.h as u32, r.data.clone()) {
        let _ = img.write_to(&mut out, image::ImageFormat::Png);
    }
    out.into_inner()
}

/// Width and height from the header, without decoding the picture.
pub fn size_of(bytes: &[u8]) -> Option<(usize, usize)> {
    let reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let (w, h) = reader.into_dimensions().ok()?;
    Some((w as usize, h as usize))
}

// ---- looking ----

#[derive(Clone, Debug, Default)]
pub struct ViewOptions {
    /// Original pixels: x, y, width, height.
    pub crop: Option<[f64; 4]>,
    pub grid: bool,
    pub enhance: bool,
    pub edges: bool,
    pub gray: bool,
    pub marks: Vec<(f64, f64)>,
    pub max: Option<f64>,
}

pub struct View {
    pub png: Vec<u8>,
    pub w: usize,
    pub h: usize,
    /// The part of the original that is shown: x, y, width, height.
    pub bx: [usize; 4],
    pub step: Option<f64>,
}

/// A picture to look at: a part of the original, at full detail, with optional grid, marks and filters.
pub fn view(bytes: &[u8], o: &ViewOptions) -> Result<View, String> {
    let full = decode(bytes)?;
    let mut bx = [0, 0, full.w, full.h];
    let mut r = full.clone();
    if let Some(c) = o.crop {
        let [x, y, w, h] = c.map(f64::round);
        let x0 = (x.max(0.0) as usize).min(full.w - 1);
        let y0 = (y.max(0.0) as usize).min(full.h - 1);
        bx = [
            x0,
            y0,
            (w.max(1.0) as usize).min(full.w - x0).max(1),
            (h.max(1.0) as usize).min(full.h - y0).max(1),
        ];
        r = raster::crop(&full, x0 as i64, y0 as i64, bx[2], bx[3]);
    }
    let r = raster::flatten(&r);
    let (mut img, _) = raster::fit(&r, o.max.unwrap_or(SHOW_MAX));
    // a small crop is enlarged so details are readable
    if o.crop.is_some() && img.w.max(img.h) < 640 {
        let k = 640.0 / img.w.max(img.h) as f64;
        img = raster::resize(&img, img.w as f64 * k, img.h as f64 * k);
    }
    let scale = img.w as f64 / bx[2] as f64;
    if o.enhance {
        img = raster::enhance(&img);
    }
    if o.gray {
        img = raster::to_gray(&img);
    }
    if o.edges {
        img = raster::edges(&img);
    }
    let origin = (bx[0] as f64, bx[1] as f64);
    let step = o.grid.then(|| raster::draw_grid(&mut img, origin, scale));
    if !o.marks.is_empty() {
        raster::draw_marks(&mut img, origin, scale, &o.marks);
    }
    Ok(View {
        png: encode(&img),
        w: img.w,
        h: img.h,
        bx,
        step,
    })
}

/// The piece's silhouette, found at the working size: the mask, the factor to the original, the flattened work picture.
struct Silhouette {
    seg: mask::MaskResult,
    factor: f64,
    work: Raster,
}

fn silhouette(r: &Raster, o: &MaskOptions) -> Silhouette {
    let (work, factor) = raster::fit(r, WORK_MAX);
    let seg = mask::segment(&work, o); // sees the transparency, if there is any
    Silhouette {
        seg,
        factor,
        work: raster::flatten(&work),
    }
}

pub struct MaskReport {
    pub png: Vec<u8>,
    pub threshold: f64,
    pub backdrop: Option<raster::Color>,
    /// x0, y0, x1, y1 in original pixels.
    pub bbox: Option<[usize; 4]>,
    pub area: usize,
}

/// The piece's silhouette, numbers in the original picture's pixels (y down).
pub fn mask_of(bytes: &[u8], o: &MaskOptions) -> Result<MaskReport, String> {
    let s = silhouette(&decode(bytes)?, o);
    let m = &s.seg.mask;
    let bb = mask::bounds(m)
        .map(|b| [b.x0, b.y0, b.x1, b.y1].map(|v| (v as f64 / s.factor).round() as usize));
    Ok(MaskReport {
        png: encode(&mask::preview(&s.work, m)),
        threshold: s.seg.threshold,
        backdrop: s.seg.backdrop,
        bbox: bb,
        area: (m.area() as f64 / s.factor.powi(2)).round() as usize,
    })
}

pub struct OutLoop {
    pub hole: bool,
    pub area: f64,
    pub points: Vec<Pt>,
}

/// Outlines of the piece as polylines in original pixels (y down): outer loops and holes.
pub fn contour(bytes: &[u8], o: &MaskOptions) -> Result<Vec<OutLoop>, String> {
    let r = decode(bytes)?;
    let s = silhouette(&r, o);
    let tol = (r.w.max(r.h) as f64 / 600.0).max(0.8);
    let total = s.seg.mask.data.len() as f64;
    Ok(mask::trace_loops(&s.seg.mask)
        .into_iter()
        .filter(|l| l.area >= total * (0.02 / 100.0))
        .map(|l| OutLoop {
            hole: l.hole,
            area: l.area / s.factor.powi(2),
            points: mask::simplify_loop(&mask::smooth(&l.points, 2), tol * s.factor)
                .into_iter()
                .map(|(x, y)| (x / s.factor, y / s.factor))
                .collect(),
        })
        .collect())
}

/// The main colours of the piece (or the whole picture): (hex, share).
pub fn colors(
    bytes: &[u8],
    o: &MaskOptions,
    count: usize,
    whole: bool,
) -> Result<Vec<(String, f64)>, String> {
    let s = silhouette(&decode(bytes)?, o);
    Ok(mask::dominant_colors(
        &s.work,
        (!whole).then_some(&s.seg.mask),
        count,
    ))
}

pub struct Compared {
    pub c: mask::Comparison,
    pub png: Vec<u8>,
}

/// Overlap of a reference picture's silhouette with a render of the model (on a plain backdrop).
pub fn compare(reference: &[u8], model: &[u8], o: &MaskOptions) -> Result<Compared, String> {
    let a = silhouette(&decode(reference)?, o);
    let b = silhouette(
        &decode(model)?,
        &MaskOptions {
            dust: Some(2.0),
            ..Default::default()
        },
    );
    let c = mask::compare(&a.seg.mask, &b.seg.mask, 8)?;
    let png = encode(&raster::resize(&c.image, 512.0, 512.0));
    Ok(Compared { c, png })
}

/// Least-squares circle through points (Kasa fit): centre, radius and the rms distance of the points from it.
pub fn fit_circle(pts: &[(f64, f64)]) -> Result<(f64, f64, f64, f64), String> {
    let n = pts.len() as f64;
    let mx = pts.iter().map(|p| p.0).sum::<f64>() / n;
    let my = pts.iter().map(|p| p.1).sum::<f64>() / n;
    let (mut suu, mut suv, mut svv, mut suuu, mut svvv, mut suvv, mut svuu) =
        (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for (x, y) in pts {
        let (u, v) = (x - mx, y - my);
        suu += u * u;
        suv += u * v;
        svv += v * v;
        suuu += u.powi(3);
        svvv += v.powi(3);
        suvv += u * v * v;
        svuu += v * u * u;
    }
    let det = suu * svv - suv * suv;
    if det.abs() < 1e-9 {
        return Err("the points are on a line, not a circle".into());
    }
    let b1 = (suuu + suvv) / 2.0;
    let b2 = (svvv + svuu) / 2.0;
    let uc = (b1 * svv - b2 * suv) / det;
    let vc = (suu * b2 - suv * b1) / det;
    let (cx, cy) = (uc + mx, vc + my);
    let r = (uc * uc + vc * vc + (suu + svv) / n).sqrt();
    let err = (pts
        .iter()
        .map(|(x, y)| ((x - cx).hypot(y - cy) - r).powi(2))
        .sum::<f64>()
        / n)
        .sqrt();
    Ok((cx, cy, r, err))
}

#[cfg(test)]
mod tests;
