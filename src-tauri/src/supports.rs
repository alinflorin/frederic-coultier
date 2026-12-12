//! Resin-print supports: print-orientation ranking, automatic contact-point
//! placement and baking supports + raft into a print-ready mesh.
//!
//! Contact points are stored in the model's own coordinates, so they stay put
//! when the tilt changes. The print frame is the model mirrored, turned about Z and scaled
//! (see [`Xf`]), rotated by `tilt` degrees about X, lifted `lift` mm above the plate and
//! moved by `place` on it.

use std::collections::HashMap;
use std::f64::consts::PI;

use openrscad_geom::Mesh;
use serde::{Deserialize, Serialize};

use crate::xform::{self, CutSpec, Xf};

/// Build volume used when a request names none (Phrozen Sonic Mini 8K S, the default printer), mm.
pub const BED: [f64; 3] = [165.792, 71.28, 170.0];

type V3 = [f64; 3];

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrintParams {
    pub tilt: f64,
    pub lift: f64,
    pub tip: f64,
    pub base: f64,
    /// Raft thickness, 0 = no raft. Must be thinner than `lift`.
    pub raft: f64,
    pub raft_radius: f64,
    /// Vertical distance between the levels of cross-bracing that tie the pillars into one scaffold, mm.
    /// 0 = free-standing pillars.
    #[serde(default = "default_brace_gap")]
    pub brace_gap: f64,
    /// Radius of the bracing struts, mm.
    #[serde(default = "default_brace_radius")]
    pub brace_radius: f64,
    /// Contacts closer than this to each other share one pillar (a "tower") through slanted
    /// branches, mm. 0 = every contact gets its own pillar.
    #[serde(default = "default_tower_span")]
    pub tower_span: f64,
    /// Turn about Z, scale and mirror, applied before the tilt.
    #[serde(flatten)]
    pub xf: Xf,
    /// Where the piece stands on the plate: offset in x and y, mm.
    #[serde(default)]
    pub place: [f64; 2],
    /// Build volume of the printer, mm.
    #[serde(default = "default_bed")]
    pub bed: [f64; 3],
    /// Plane cut: one side of the piece is left out of the print.
    #[serde(default)]
    pub cut: Option<CutSpec>,
}

fn default_bed() -> [f64; 3] {
    BED
}

fn default_tower_span() -> f64 {
    8.0
}

fn default_brace_gap() -> f64 {
    8.0
}
fn default_brace_radius() -> f64 {
    0.35
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Support {
    pub id: u32,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    /// "auto" or "manual"
    pub source: String,
    #[serde(default)]
    pub tip: Option<f64>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoParams {
    /// Faces pointing down within this many degrees of horizontal need support.
    pub angle: f64,
    /// Largest distance one support may serve, mm.
    pub spacing: f64,
    /// Surface sampling resolution, mm.
    pub step: f64,
    /// Prefer inner surfaces by up to this many mm of height.
    pub bias: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoStats {
    pub overhang_faces: usize,
    pub samples: usize,
    pub added: usize,
    pub kept: usize,
    pub blocked: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoResult {
    pub supports: Vec<Support>,
    pub next_id: u32,
    pub stats: AutoStats,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TiltRow {
    pub tilt: f64,
    pub overhang: f64,
    pub flat: f64,
    pub size: [f64; 3],
    pub fits: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Frame {
    pub size: [f64; 3],
    pub fits: bool,
}

// --- small vector helpers ---

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn len(a: V3) -> f64 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

/// Rotates a model-frame point into the print frame (without the lift).
fn tilt_point(p: V3, tilt_deg: f64) -> V3 {
    let (s, c) = (tilt_deg * PI / 180.0).sin_cos();
    [p[0], p[1] * c - p[2] * s, p[1] * s + p[2] * c]
}

fn tilt_mesh(mesh: &Mesh, tilt: f64) -> Vec<V3> {
    mesh.verts.iter().map(|&v| tilt_point(v, tilt)).collect()
}

/// A model-frame point in the print frame, without the lift: mirror, spin and scale, then the tilt, then the placing offset.
pub fn print_point(p: V3, pp: &PrintParams) -> V3 {
    let q = tilt_point(pp.xf.fwd_point(p), pp.tilt);
    [q[0] + pp.place[0], q[1] + pp.place[1], q[2]]
}

/// The inverse of [`print_point`] (a point of the print frame minus the lift, back to the model frame).
pub fn unprint_point(q: V3, pp: &PrintParams) -> V3 {
    let (s, c) = (pp.tilt * PI / 180.0).sin_cos();
    let (y, z) = (q[1] - pp.place[1], q[2]);
    pp.xf.back_point([q[0] - pp.place[0], y * c + z * s, -y * s + z * c])
}

/// Every vertex of the model in the print frame (without the lift).
pub fn print_verts(mesh: &Mesh, pp: &PrintParams) -> Vec<V3> {
    mesh.verts.iter().map(|&v| print_point(v, pp)).collect()
}

pub fn bounds(verts: &[V3]) -> Option<(V3, V3)> {
    let mut it = verts.iter();
    let first = *it.next()?;
    let (mut lo, mut hi) = (first, first);
    for v in it {
        for k in 0..3 {
            lo[k] = lo[k].min(v[k]);
            hi[k] = hi[k].max(v[k]);
        }
    }
    Some((lo, hi))
}

/// Size of the tilted, lifted model (z includes the lift), and whether it fits the plate.
pub fn frame(mesh: &Mesh, p: &PrintParams) -> Option<(f64, Frame)> {
    let v = print_verts(mesh, p);
    let (lo, hi) = bounds(&v)?;
    let size = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2] + p.lift];
    let fits = size[0] <= p.bed[0] && size[1] <= p.bed[1] && size[2] <= p.bed[2];
    Some((p.lift - lo[2], Frame { size, fits }))
}

/// Unit normal and area of a triangle (None when degenerate).
fn tri_normal(a: V3, b: V3, c: V3) -> Option<(V3, f64)> {
    let n = cross(sub(b, a), sub(c, a));
    let l = len(n);
    if l < 1e-12 {
        None
    } else {
        Some(([n[0] / l, n[1] / l, n[2] / l], l / 2.0))
    }
}

// --- print orientation ---

/// Ranks tilts about X from `min` to `max`: overhanging area (needs supports)
/// plus 3x the flat area lying on the plate, best first. The piece is mirrored, turned and scaled as `pp`
/// says first (and cut); `pp.tilt` itself is not used.
pub fn rank_tilts(
    mesh: &Mesh,
    min: f64,
    max: f64,
    step: f64,
    angle: f64,
    pp: &PrintParams,
) -> Vec<TiltRow> {
    let lift = pp.lift;
    let mesh = &xform::fwd_mesh(mesh, &pp.xf);
    let ct = (angle * PI / 180.0).cos();
    let tris: Vec<(V3, f64, [usize; 3])> = mesh
        .tris
        .iter()
        .filter_map(|t| {
            let [a, b, c] = t.map(|i| mesh.verts[i as usize]);
            tri_normal(a, b, c).map(|(n, area)| (n, area, t.map(|i| i as usize)))
        })
        .collect();

    let mut rows = Vec::new();
    let mut tilt = min;
    while tilt <= max + 1e-9 {
        let (s, c) = (tilt * PI / 180.0).sin_cos();
        let v = tilt_mesh(mesh, tilt);
        if let Some((lo, hi)) = bounds(&v) {
            let (mut over, mut flat) = (0.0, 0.0);
            for (n, area, idx) in &tris {
                let nz = n[1] * s + n[2] * c;
                if nz < -ct {
                    over += area;
                }
                if nz < -0.995 {
                    let zc = (v[idx[0]][2] + v[idx[1]][2] + v[idx[2]][2]) / 3.0;
                    if zc - lo[2] < 0.05 {
                        flat += area;
                    }
                }
            }
            let size = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2] + lift];
            let fits = size[0] <= pp.bed[0] && size[1] <= pp.bed[1] && size[2] <= pp.bed[2];
            rows.push(TiltRow {
                tilt,
                overhang: over,
                flat,
                size,
                fits,
            });
        }
        tilt += step;
    }
    let score = |r: &TiltRow| {
        if r.fits {
            r.overhang + 3.0 * r.flat
        } else {
            1e12 + r.overhang
        }
    };
    rows.sort_by(|a, b| score(a).total_cmp(&score(b)));
    rows
}

// --- automatic placement ---

/// Triangles bucketed on an XY grid, to answer "is anything below this point?".
struct XyGrid {
    x0: f64,
    y0: f64,
    cell: f64,
    nx: usize,
    ny: usize,
    cells: HashMap<usize, Vec<u32>>,
}

impl XyGrid {
    fn new(v: &[V3], tris: &[[u32; 3]], tri_box: &[[f64; 6]]) -> Self {
        let (lo, hi) = bounds(v).unwrap_or(([0.0; 3], [1.0; 3]));
        let span = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(1.0);
        let cell = (span / 128.0).max(0.25);
        let nx = ((hi[0] - lo[0]) / cell) as usize + 1;
        let ny = ((hi[1] - lo[1]) / cell) as usize + 1;
        let mut g = XyGrid {
            x0: lo[0],
            y0: lo[1],
            cell,
            nx,
            ny,
            cells: HashMap::new(),
        };
        for (t, b) in tri_box.iter().enumerate().take(tris.len()) {
            let (ix0, ix1) = (g.ix(b[0]), g.ix(b[3]));
            let (iy0, iy1) = (g.iy(b[1]), g.iy(b[4]));
            for ix in ix0..=ix1 {
                for iy in iy0..=iy1 {
                    g.cells.entry(ix * ny + iy).or_default().push(t as u32);
                }
            }
        }
        g
    }
    fn ix(&self, x: f64) -> usize {
        (((x - self.x0) / self.cell).floor().max(0.0) as usize).min(self.nx - 1)
    }
    fn iy(&self, y: f64) -> usize {
        (((y - self.y0) / self.cell).floor().max(0.0) as usize).min(self.ny - 1)
    }
}

/// The model in the print frame, to ask "is there anything below this point?" (a closed mesh has
/// surface below every point inside it, so this also answers "is this point inside the model?").
struct Occluder<'a> {
    mesh: &'a Mesh,
    v: &'a [V3],
    tri_box: Vec<[f64; 6]>,
    grid: XyGrid,
}

impl<'a> Occluder<'a> {
    fn new(mesh: &'a Mesh, v: &'a [V3]) -> Self {
        let tri_box: Vec<[f64; 6]> = mesh
            .tris
            .iter()
            .map(|t| {
                let p = t.map(|i| v[i as usize]);
                let mut b = [f64::MAX, f64::MAX, f64::MAX, f64::MIN, f64::MIN, f64::MIN];
                for q in p {
                    for k in 0..3 {
                        b[k] = b[k].min(q[k]);
                        b[k + 3] = b[k + 3].max(q[k]);
                    }
                }
                b
            })
            .collect();
        let grid = XyGrid::new(v, &mesh.tris, &tri_box);
        Occluder { mesh, v, tri_box, grid }
    }

    /// Does the model have a surface more than `tol` below `p`?
    fn blocked(&self, p: V3, tol: f64) -> bool {
        let grid = &self.grid;
        let Some(list) = grid.cells.get(&(grid.ix(p[0]) * grid.ny + grid.iy(p[1]))) else {
            return false;
        };
        for &t in list {
            let b = &self.tri_box[t as usize];
            if p[0] < b[0] || p[0] > b[3] || p[1] < b[1] || p[1] > b[4] || b[2] > p[2] - tol {
                continue;
            }
            let [a0, a1, a2] = self.mesh.tris[t as usize].map(|i| self.v[i as usize]);
            let (v0x, v0y, v1x, v1y) = (a1[0] - a0[0], a1[1] - a0[1], a2[0] - a0[0], a2[1] - a0[1]);
            let (v2x, v2y) = (p[0] - a0[0], p[1] - a0[1]);
            let den = v0x * v1y - v1x * v0y;
            if den.abs() < 1e-12 {
                continue;
            }
            let u = (v2x * v1y - v1x * v2y) / den;
            let w = (v0x * v2y - v2x * v0y) / den;
            if u < -1e-9 || w < -1e-9 || u + w > 1.0 + 1e-9 {
                continue;
            }
            let zh = a0[2] + u * (a1[2] - a0[2]) + w * (a2[2] - a0[2]);
            if zh < p[2] - tol {
                return true;
            }
        }
        false
    }
}

/// Places as few supports as possible under overhanging faces.
///
/// `manual` supports are kept and count towards coverage. The result lists the
/// kept manual supports followed by the new automatic ones.
pub fn auto_supports(
    mesh: &Mesh,
    print: &PrintParams,
    auto: &AutoParams,
    manual: &[Support],
    mut next_id: u32,
) -> Option<AutoResult> {
    let mesh = &*xform::oriented(mesh, &print.xf);
    let (zoff, _) = frame(mesh, print)?;
    let v: Vec<V3> = print_verts(mesh, print)
        .into_iter()
        .map(|p| [p[0], p[1], p[2] + zoff])
        .collect();
    let tol = 0.3;

    let occ = Occluder::new(mesh, &v);
    let blocked = |p: V3| occ.blocked(p, tol);

    // area-weighted centre of the surface: faces looking at it are "inner" faces
    let (mut centre, mut asum) = ([0.0; 3], 0.0);
    for t in &mesh.tris {
        let [a, b, c] = t.map(|i| v[i as usize]);
        let l = len(cross(sub(b, a), sub(c, a)));
        for k in 0..3 {
            centre[k] += l * (a[k] + b[k] + c[k]) / 3.0;
        }
        asum += l;
    }
    if asum > 0.0 {
        centre = centre.map(|x| x / asum);
    }

    // samples on overhanging faces
    let ct = (auto.angle * PI / 180.0).cos();
    let step = auto.step.max(0.05);
    let (mut overhang_faces, mut samples): (usize, Vec<(f64, V3)>) = (0, Vec::new());
    for t in &mesh.tris {
        let [a, b, c] = t.map(|i| v[i as usize]);
        let cr = cross(sub(b, a), sub(c, a));
        let l = len(cr);
        if l < 1e-12 || cr[2] / l >= -ct {
            continue;
        }
        overhang_faces += 1;
        let (e1, e2) = (sub(b, a), sub(c, a));
        let m = len(e1).max(len(e2)).max(len(sub(c, b)));
        let n = ((m / step) as usize + 1).min(40);
        for a1 in 0..n {
            for b1 in 0..(n - a1) {
                let (u, w) = (
                    (a1 as f64 + 1.0 / 3.0) / n as f64,
                    (b1 as f64 + 1.0 / 3.0) / n as f64,
                );
                let p = [
                    a[0] + u * e1[0] + w * e2[0],
                    a[1] + u * e1[1] + w * e2[1],
                    a[2] + u * e1[2] + w * e2[2],
                ];
                let d = sub(p, centre);
                let dd = len(d);
                let o = if dd > 1e-9 {
                    (d[0] * cr[0] + d[1] * cr[1] + d[2] * cr[2]) / (dd * l)
                } else {
                    0.0
                };
                samples.push((p[2] + auto.bias * (o + 1.0) / 2.0, p));
            }
        }
    }
    samples.sort_by(|a, b| a.0.total_cmp(&b.0));

    // existing manual supports, in the print frame
    let mut placed: Vec<V3> = manual
        .iter()
        .map(|s| {
            let p = print_point([s.x, s.y, s.z], print);
            [p[0], p[1], p[2] + zoff]
        })
        .collect();
    let kept = manual.len();
    let sp2 = auto.spacing * auto.spacing;

    let mut out: Vec<Support> = manual.to_vec();
    let (mut added, mut blocked_n) = (0, 0);
    for (_, p) in &samples {
        if placed.iter().any(|q| {
            let d = sub(*p, *q);
            d[0] * d[0] + d[1] * d[1] + d[2] * d[2] < sp2
        }) {
            continue;
        }
        if blocked(*p) {
            blocked_n += 1;
            continue;
        }
        placed.push(*p);
        added += 1;
        // back to the model frame
        let m = unprint_point([p[0], p[1], p[2] - zoff], print);
        out.push(Support {
            id: next_id,
            x: m[0],
            y: m[1],
            z: m[2],
            source: "auto".into(),
            tip: None,
        });
        next_id += 1;
    }
    Some(AutoResult {
        supports: out,
        next_id,
        stats: AutoStats {
            overhang_faces,
            samples: samples.len(),
            added,
            kept,
            blocked: blocked_n,
        },
    })
}

// --- geometry ---

fn append(into: &mut Mesh, verts: Vec<V3>, tris: Vec<[u32; 3]>) {
    let base = into.verts.len() as u32;
    into.verts.extend(verts);
    into.tris
        .extend(tris.into_iter().map(|t| t.map(|i| i + base)));
}

/// Closed prism over a convex polygon (counter-clockwise seen from +Z).
fn prism(poly: &[[f64; 2]], z0: f64, z1: f64) -> (Vec<V3>, Vec<[u32; 3]>) {
    let n = poly.len() as u32;
    let mut v: Vec<V3> = poly.iter().map(|p| [p[0], p[1], z0]).collect();
    v.extend(poly.iter().map(|p| [p[0], p[1], z1]));
    let mut t = Vec::new();
    for i in 1..n - 1 {
        t.push([0, i + 1, i]); // bottom faces down
        t.push([n, n + i, n + i + 1]); // top faces up
    }
    for i in 0..n {
        let j = (i + 1) % n;
        t.push([i, j, n + j]);
        t.push([i, n + j, n + i]);
    }
    (v, t)
}

fn circle(cx: f64, cy: f64, r: f64, n: usize) -> Vec<[f64; 2]> {
    (0..n)
        .map(|i| {
            let a = 2.0 * PI * i as f64 / n as f64;
            [cx + r * a.cos(), cy + r * a.sin()]
        })
        .collect()
}

/// Stadium (hull of two discs) around the segment p-q.
fn stadium(p: [f64; 2], q: [f64; 2], r: f64) -> Vec<[f64; 2]> {
    let ang = (q[1] - p[1]).atan2(q[0] - p[0]);
    let half = 12;
    let mut poly = Vec::new();
    for i in 0..=half {
        let a = ang - PI / 2.0 + PI * i as f64 / half as f64;
        poly.push([q[0] + r * a.cos(), q[1] + r * a.sin()]);
    }
    for i in 0..=half {
        let a = ang + PI / 2.0 + PI * i as f64 / half as f64;
        poly.push([p[0] + r * a.cos(), p[1] + r * a.sin()]);
    }
    poly
}

/// Tapered pillar from `(x, y, z0)` with radius `r0` up to `(x, y, z1)` with radius `r1`.
fn pillar(x: f64, y: f64, z0: f64, r0: f64, z1: f64, r1: f64) -> (Vec<V3>, Vec<[u32; 3]>) {
    const N: usize = 16;
    let mut v: Vec<V3> = circle(x, y, r0, N)
        .into_iter()
        .map(|p| [p[0], p[1], z0])
        .collect();
    v.extend(circle(x, y, r1, N).into_iter().map(|p| [p[0], p[1], z1]));
    let n = N as u32;
    let mut t = Vec::new();
    for i in 1..n - 1 {
        t.push([0, i + 1, i]);
        t.push([n, n + i, n + i + 1]);
    }
    for i in 0..n {
        let j = (i + 1) % n;
        t.push([i, j, n + j]);
        t.push([i, n + j, n + i]);
    }
    (v, t)
}

/// Length of the conical tip at the top of a pillar, mm.
const TIP_LEN: f64 = 1.6;
/// Struts are hexagonal prisms: plenty round for a few tenths of a millimetre.
const STRUT_SIDES: usize = 6;
/// Upper bound on bracing struts; the level spacing is widened to stay below it.
const MAX_STRUTS: usize = 40_000;

/// Closed prism along the axis a-b.
fn strut(a: V3, b: V3, r: f64) -> Option<Mesh> {
    cone(a, r, b, r)
}

/// Closed truncated cone from `a` (radius `ra`) to `b` (radius `rb`).
fn cone(a: V3, ra: f64, b: V3, rb: f64) -> Option<Mesh> {
    let d = sub(b, a);
    let l = len(d);
    if l < 1e-6 {
        return None;
    }
    let w = [d[0] / l, d[1] / l, d[2] / l];
    let h = if w[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
    let u0 = cross(w, h);
    let ul = len(u0);
    let u = [u0[0] / ul, u0[1] / ul, u0[2] / ul];
    let vv = cross(w, u);
    let n = STRUT_SIDES;
    let ring = |c: V3, r: f64| -> Vec<V3> {
        (0..n)
            .map(|i| {
                let t = 2.0 * PI * i as f64 / n as f64;
                let (s, co) = t.sin_cos();
                [0, 1, 2].map(|k| c[k] + r * (co * u[k] + s * vv[k]))
            })
            .collect()
    };
    let mut verts = ring(a, ra);
    verts.extend(ring(b, rb));
    let n = n as u32;
    let mut tris = Vec::new();
    for i in 1..n - 1 {
        tris.push([0, i + 1, i]);
        tris.push([n, n + i, n + i + 1]);
    }
    for i in 0..n {
        let j = (i + 1) % n;
        tris.push([i, j, n + j]);
        tris.push([i, n + j, n + i]);
    }
    Some(Mesh { verts, tris })
}

/// Which pillars are tied together: the relative-neighbourhood graph of their plan positions
/// (planar, contains the minimum spanning tree, gives a square grid on a regular layout),
/// limited to `reach` mm.
fn links(xy: &[[f64; 2]], reach: f64) -> Vec<(usize, usize)> {
    let cell = reach.max(0.1);
    let key = |p: [f64; 2]| ((p[0] / cell).floor() as i64, (p[1] / cell).floor() as i64);
    let mut hash: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (i, &p) in xy.iter().enumerate() {
        hash.entry(key(p)).or_default().push(i);
    }
    let d2 = |a: usize, b: usize| (xy[a][0] - xy[b][0]).powi(2) + (xy[a][1] - xy[b][1]).powi(2);
    let mut out = Vec::new();
    for (i, &pi) in xy.iter().enumerate() {
        let (kx, ky) = key(pi);
        let mut near: Vec<usize> = Vec::new();
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(l) = hash.get(&(kx + dx, ky + dy)) {
                    near.extend(l.iter().copied().filter(|&j| j != i));
                }
            }
        }
        for &j in &near {
            let dij = d2(i, j);
            if j < i || dij > reach * reach {
                continue;
            }
            // dropped when a third pillar is closer to both than they are to each other
            if !near.iter().any(|&k| k != j && d2(i, k) < dij - 1e-9 && d2(j, k) < dij - 1e-9) {
                out.push((i, j));
            }
        }
    }
    out
}

/// Cross-bracing between neighbouring pillars: at every level a horizontal strut and, between
/// two levels, an X of diagonals. Together with the pillars this is a ladder-like scaffold, so a
/// tall pillar is no longer a free-standing needle. `pts` are the contact points (print frame) with
/// their tip radius, `z0` is where the pillars start. Struts that would run through the model are dropped.
fn scaffold(occ: &Occluder, pts: &[(V3, f64)], p: &PrintParams, z0: f64) -> Vec<(V3, V3)> {
    if p.brace_gap <= 0.0 || p.brace_radius <= 0.0 || pts.len() < 2 {
        return Vec::new();
    }
    let xy: Vec<[f64; 2]> = pts.iter().map(|(q, _)| [q[0], q[1]]).collect();
    // reach: a bit under twice the usual distance to the nearest pillar, so a regular layout links
    // to its grid neighbours (and the diagonal ones are dropped by the graph), a stray one to none
    let mut nn: Vec<f64> = (0..xy.len())
        .map(|i| {
            (0..xy.len())
                .filter(|&j| j != i)
                .map(|j| ((xy[i][0] - xy[j][0]).powi(2) + (xy[i][1] - xy[j][1]).powi(2)).sqrt())
                .fold(f64::MAX, f64::min)
        })
        .collect();
    nn.sort_by(|a, b| a.total_cmp(b));
    let reach = (1.9 * nn[nn.len() / 2]).min(30.0);
    let edges = links(&xy, reach);

    let bottom = z0 + 1.0;
    let top_of = |i: usize, j: usize| pts[i].0[2].min(pts[j].0[2]) - TIP_LEN - 0.3;
    let count = |gap: f64| -> usize {
        edges
            .iter()
            .map(|&(i, j)| {
                let h = top_of(i, j) - bottom;
                if h < 1.0 { 0 } else { let l = (h / gap) as usize + 2; 3 * l - 2 }
            })
            .sum()
    };
    let mut gap = p.brace_gap;
    while count(gap) > MAX_STRUTS && gap < 1000.0 {
        gap *= 1.5;
    }

    let r = p.brace_radius;
    let free = |a: V3, b: V3| -> bool {
        [0.15, 0.5, 0.85].iter().all(|&t| {
            let m = [0, 1, 2].map(|k| a[k] + t * (b[k] - a[k]));
            !occ.blocked(m, r + 0.1)
        })
    };
    let mut out = Vec::new();
    for &(i, j) in &edges {
        let top = top_of(i, j);
        if top - bottom < 1.0 {
            continue;
        }
        let mut zs = vec![bottom];
        let mut z = bottom + gap;
        while z < top - 0.4 * gap {
            zs.push(z);
            z += gap;
        }
        zs.push(top);
        let at = |k: usize, z: f64| [xy[k][0], xy[k][1], z];
        for (n, &z) in zs.iter().enumerate() {
            let (a, b) = (at(i, z), at(j, z));
            if free(a, b) {
                out.push((a, b));
            }
            if n > 0 {
                let zp = zs[n - 1];
                for (p0, p1) in [(at(i, zp), at(j, z)), (at(j, zp), at(i, z))] {
                    if free(p0, p1) {
                        out.push((p0, p1));
                    }
                }
            }
        }
    }
    out
}

/// What `plan_towers` decided.
struct Towers {
    /// Does contact i get a pillar of its own?
    stands: Vec<bool>,
    /// How many other contacts hang on pillar i.
    load: Vec<usize>,
    /// Slanted branches: (contact, contact tip radius, point on the host pillar).
    branches: Vec<(V3, f64, V3)>,
}

/// Merges contacts that are close in plan into towers: one of them (the most central) keeps its
/// pillar, the others drop theirs and reach it with a short slanted branch, at least ~30 degrees
/// below horizontal so it prints without help. A contact stays on its own pillar when the branch
/// would be too flat, run into the model, or end below the raft. Manual supports never merge.
fn plan_towers(occ: &Occluder, pts: &[(V3, f64)], manual: &[bool], p: &PrintParams, z0: f64) -> Towers {
    let n = pts.len();
    let mut t = Towers { stands: vec![true; n], load: vec![0; n], branches: Vec::new() };
    if p.tower_span <= 0.0 {
        return t;
    }
    let cell = p.tower_span;
    let mut cells: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (i, (q, _)) in pts.iter().enumerate().filter(|(i, _)| !manual[*i]) {
        cells.entry(((q[0] / cell).floor() as i64, (q[1] / cell).floor() as i64)).or_default().push(i);
    }
    let dist = |a: usize, b: usize| (pts[a].0[0] - pts[b].0[0]).hypot(pts[a].0[1] - pts[b].0[1]);
    let r = p.brace_radius;
    let mut keys: Vec<_> = cells.keys().copied().collect();
    keys.sort_unstable();
    for k in keys {
        let members = &cells[&k];
        if members.len() < 2 {
            continue;
        }
        let host = *members
            .iter()
            .min_by(|&&a, &&b| {
                let s = |x: usize| members.iter().map(|&m| dist(x, m)).sum::<f64>();
                s(a).total_cmp(&s(b))
            })
            .unwrap();
        // the host's shaft ends where its tip cone starts; branches meet it below that
        let top = pts[host].0[2] - TIP_LEN - 0.3;
        for &m in members.iter().filter(|&&m| m != host) {
            let (qm, tm) = pts[m];
            let d = dist(m, host);
            let zb = (qm[2] - d - 0.5).min(top);
            if zb < z0 + 1.5 || qm[2] - zb < 0.6 * d {
                continue;
            }
            let a = [qm[0], qm[1], qm[2] + 0.3 * tm];
            let b = [pts[host].0[0], pts[host].0[1], zb];
            let clear = [0.2, 0.4, 0.6, 0.8].iter().all(|&s| {
                let q = [0, 1, 2].map(|c| a[c] + s * (b[c] - a[c]));
                !occ.blocked(q, r + 0.1)
            });
            if clear {
                t.stands[m] = false;
                t.load[host] += 1;
                t.branches.push((a, tm, b));
            }
        }
    }
    t
}

/// Pillars, cross-bracing and raft, in the print frame. `model` (the untilted model) lets the
/// bracing keep clear of the piece; without it the pillars stand free.
pub fn support_parts(model: Option<&Mesh>, supports: &[Support], p: &PrintParams, zoff: f64) -> Vec<Mesh> {
    let mut parts: Vec<Mesh> = Vec::new();
    let pts: Vec<(V3, f64)> = supports
        .iter()
        .map(|s| {
            let q = print_point([s.x, s.y, s.z], p);
            ([q[0], q[1], q[2] + zoff], s.tip.unwrap_or(p.tip))
        })
        .collect();
    let manual: Vec<bool> = supports.iter().map(|s| s.source == "manual").collect();

    let raft_top = p.raft.min(p.lift - 0.05).max(0.0);
    let z0 = if raft_top > 0.0 { raft_top - 0.1 } else { 0.0 };

    let model = model.map(|m| xform::oriented(m, &p.xf));
    let model = model.as_deref();
    let verts: Vec<V3> = model
        .map(|m| print_verts(m, p).into_iter().map(|q| [q[0], q[1], q[2] + zoff]).collect())
        .unwrap_or_default();
    let occ = model.map(|m| Occluder::new(m, &verts));
    let towers = match &occ {
        Some(occ) => plan_towers(occ, &pts, &manual, p, z0),
        None => Towers { stands: vec![true; pts.len()], load: vec![0; pts.len()], branches: Vec::new() },
    };

    for (i, (q, tip)) in pts.iter().enumerate().filter(|(i, _)| towers.stands[*i]) {
        // a tower carries its branches: thicker the more hang on it
        let shaft = (p.base * (1.0 + 0.12 * towers.load[i] as f64)).min(p.base * 1.8);
        let z1 = q[2] + 0.3 * tip; // the tip sinks slightly into the surface
        let h = z1 - z0;
        if h <= 0.2 {
            continue;
        }
        if h <= 2.0 * TIP_LEN {
            let (v, t) = pillar(q[0], q[1], z0, shaft, z1, *tip);
            parts.push(Mesh { verts: v, tris: t });
        } else {
            // constant-width shaft under a short cone: the shaft is what the bracing stiffens
            let zc = z1 - TIP_LEN;
            let (v, t) = pillar(q[0], q[1], z0, shaft, zc + 0.05, shaft);
            parts.push(Mesh { verts: v, tris: t });
            let (v, t) = pillar(q[0], q[1], zc, shaft, z1, *tip);
            parts.push(Mesh { verts: v, tris: t });
        }
    }
    for &(a, tip, b) in &towers.branches {
        parts.extend(cone(a, tip, b, p.brace_radius.max(tip)));
    }

    // the raft and the cross-bracing only concern the pillars that stand on the plate
    let pts: Vec<(V3, f64)> = pts.into_iter().enumerate().filter(|(i, _)| towers.stands[*i]).map(|(_, x)| x).collect();
    if let Some(occ) = occ.as_ref().filter(|_| p.brace_gap > 0.0) {
        for (a, b) in scaffold(occ, &pts, p, z0) {
            parts.extend(strut(a, b, p.brace_radius));
        }
    }

    if raft_top > 0.0 && !pts.is_empty() {
        // shortest links between supports (Prim's tree): one connected raft, little resin
        let xy: Vec<[f64; 2]> = pts.iter().map(|(q, _)| [q[0], q[1]]).collect();
        let n = xy.len();
        let (mut used, mut d, mut par) = (vec![false; n], vec![f64::MAX; n], vec![usize::MAX; n]);
        d[0] = 0.0;
        for _ in 0..n {
            let b = (0..n)
                .filter(|&i| !used[i])
                .min_by(|&a, &b| d[a].total_cmp(&d[b]))
                .unwrap();
            used[b] = true;
            let poly = if par[b] == usize::MAX {
                circle(xy[b][0], xy[b][1], p.raft_radius, 32)
            } else {
                stadium(xy[b], xy[par[b]], p.raft_radius)
            };
            let (v, t) = prism(&poly, 0.0, raft_top);
            parts.push(Mesh { verts: v, tris: t });
            for i in 0..n {
                if !used[i] {
                    let e = (xy[i][0] - xy[b][0]).powi(2) + (xy[i][1] - xy[b][1]).powi(2);
                    if e < d[i] {
                        d[i] = e;
                        par[i] = b;
                    }
                }
            }
        }
    }
    parts
}

/// Pillars and raft as one mesh (overlapping shells, for display).
pub fn support_mesh(model: Option<&Mesh>, supports: &[Support], p: &PrintParams, zoff: f64) -> Mesh {
    let mut m = Mesh::new();
    for part in support_parts(model, supports, p, zoff) {
        append(&mut m, part.verts, part.tris);
    }
    m
}

/// The model in the print frame (tilted, lifted).
pub fn tilted_model(mesh: &Mesh, p: &PrintParams, zoff: f64) -> Mesh {
    Mesh {
        verts: print_verts(mesh, p)
            .into_iter()
            .map(|q| [q[0], q[1], q[2] + zoff])
            .collect(),
        tris: xform::oriented(mesh, &p.xf).tris.clone(),
    }
}

/// Print-ready mesh: tilted model fused with the supports and raft.
pub fn bake(mesh: &Mesh, supports: &[Support], p: &PrintParams) -> Option<Mesh> {
    let (zoff, _) = frame(mesh, p)?;
    let mut parts = vec![tilted_model(mesh, p, zoff)];
    parts.extend(support_parts(Some(mesh), supports, p, zoff));
    Some(crate::hollow::fuse(parts))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ring-like overhang: a flat plate sitting 5 mm above z=0 on a pole.
    fn mushroom() -> Mesh {
        let mut m = Mesh::new();
        let (v, t) = prism(&circle(0.0, 0.0, 5.0, 24), 5.0, 6.0);
        append(&mut m, v, t);
        let (v, t) = prism(&circle(0.0, 0.0, 1.0, 12), 0.0, 5.0);
        append(&mut m, v, t);
        m
    }

    fn params(tilt: f64) -> PrintParams {
        PrintParams {
            tilt,
            lift: 3.0,
            tip: 0.2,
            base: 0.8,
            raft: 1.0,
            raft_radius: 3.0,
            brace_gap: 5.0,
            brace_radius: 0.35,
            tower_span: 0.0,
            xf: Xf::default(),
            place: [0.0, 0.0],
            bed: BED,
            cut: None,
        }
    }
    const AUTO: AutoParams = AutoParams {
        angle: 45.0,
        spacing: 4.0,
        step: 1.0,
        bias: 3.0,
    };

    #[test]
    fn prism_is_closed_and_positive() {
        let (v, t) = prism(&circle(0.0, 0.0, 2.0, 16), 0.0, 3.0);
        let m = Mesh { verts: v, tris: t };
        assert!(m.signed_volume() > 0.0);
        assert!((m.volume() - 3.0 * 2.0 * 2.0 * 16.0 / 2.0 * (2.0 * PI / 16.0).sin()).abs() < 1e-6);
    }

    #[test]
    fn plate_overhang_gets_supports_under_it() {
        let m = mushroom();
        let r = auto_supports(&m, &params(0.0), &AUTO, &[], 1).unwrap();
        assert!(r.stats.added >= 2, "{:?}", r.stats);
        // contacts sit on downward faces only: the plate underside (z = 5) or the pole's foot (z = 0)
        for s in &r.supports {
            assert!(s.z.abs() < 0.1 || (s.z - 5.0).abs() < 0.1, "{s:?}");
        }
        assert!(r.supports.iter().any(|s| (s.z - 5.0).abs() < 0.1));
    }

    #[test]
    fn manual_supports_are_kept_and_count_for_coverage() {
        let m = mushroom();
        let manual = vec![Support {
            id: 1,
            x: 0.0,
            y: 0.0,
            z: 5.0,
            source: "manual".into(),
            tip: None,
        }];
        let with = auto_supports(&m, &params(0.0), &AUTO, &manual, 2).unwrap();
        let without = auto_supports(&m, &params(0.0), &AUTO, &[], 1).unwrap();
        assert_eq!(with.supports[0].source, "manual");
        assert!(with.stats.added <= without.stats.added);
    }

    #[test]
    fn bake_adds_geometry_and_sits_on_the_plate() {
        let m = mushroom();
        let r = auto_supports(&m, &params(0.0), &AUTO, &[], 1).unwrap();
        let baked = bake(&m, &r.supports, &params(0.0)).unwrap();
        assert!(baked.tris.len() > m.tris.len());
        let (lo, _) = baked.bbox().unwrap();
        assert!(lo[2].abs() < 1e-9, "raft rests on z=0, got {}", lo[2]);
    }

    /// A wide plate 20 mm up on a thin pole: tall pillars, with the pole in the middle of the way.
    fn tall_plate() -> Mesh {
        let mut m = Mesh::new();
        let (v, t) = prism(&circle(0.0, 0.0, 9.0, 32), 20.0, 21.0);
        append(&mut m, v, t);
        let (v, t) = prism(&circle(0.0, 0.0, 1.0, 12), 0.0, 20.0);
        append(&mut m, v, t);
        m
    }

    #[test]
    fn strut_is_a_closed_positive_prism() {
        let s = strut([0.0, 0.0, 0.0], [3.0, 4.0, 5.0], 0.4).unwrap();
        assert!(s.signed_volume() > 0.0);
        let want = PI * 0.4 * 0.4 * 50f64.sqrt();
        assert!((s.volume() - want).abs() < 0.25 * want, "{} vs {want}", s.volume());
    }

    #[test]
    fn pillars_are_tied_into_a_scaffold_that_avoids_the_model() {
        let m = tall_plate();
        let p = params(0.0);
        let auto = AutoParams { spacing: 3.0, ..AUTO };
        let sup = auto_supports(&m, &p, &auto, &[], 1).unwrap().supports;
        assert!(sup.len() > 6, "{}", sup.len());
        let (zoff, _) = frame(&m, &p).unwrap();
        let v = tilt_mesh(&m, 0.0).into_iter().map(|q| [q[0], q[1], q[2] + zoff]).collect::<Vec<_>>();
        let occ = Occluder::new(&m, &v);
        let pts: Vec<(V3, f64)> = sup.iter().map(|s| ([s.x, s.y, s.z + zoff], 0.2)).collect();
        let struts = scaffold(&occ, &pts, &p, 0.9);
        assert!(struts.len() > sup.len(), "{} struts for {} pillars", struts.len(), sup.len());
        // every strut stays between the plate and the contacts, and out of the pole and the plate
        for (a, b) in &struts {
            for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let q: V3 = [0, 1, 2].map(|k| a[k] + t * (b[k] - a[k]));
                assert!(q[2] >= 0.9 && q[2] < 20.0 + zoff, "{q:?}");
                assert!(!(q[0].hypot(q[1]) < 1.0 && q[2] < 20.0 + zoff - 0.5) || q[2] > 20.0 + zoff, "{q:?} in the pole");
            }
        }
        // a pair of neighbours gets horizontal and crossing diagonal struts
        assert!(struts.iter().any(|(a, b)| (a[2] - b[2]).abs() < 1e-9));
        assert!(struts.iter().any(|(a, b)| (a[2] - b[2]).abs() > 1.0));
    }

    /// Writes the scaffold of a slab tilted 45 degrees (like the SatelLite screenshot) to $SCAFFOLD_STL.
    #[test]
    fn dump_tilted_slab() {
        let Ok(path) = std::env::var("SCAFFOLD_STL") else { return };
        let mut m = Mesh::new();
        let poly = [[-30.0, -20.0], [30.0, -20.0], [30.0, 20.0], [-30.0, 20.0]];
        let (v, t) = prism(&poly, 0.0, 4.0);
        append(&mut m, v, t);
        let mut p = params(45.0);
        p.tower_span = 8.0;
        p.brace_gap = 8.0;
        let auto = AutoParams { spacing: 2.5, angle: 60.0, ..AUTO };
        let sup = auto_supports(&m, &p, &auto, &[], 1).unwrap();
        let (zoff, _) = frame(&m, &p).unwrap();
        let t0 = std::time::Instant::now();
        let mesh = support_mesh(Some(&m), &sup.supports, &p, zoff);
        eprintln!("{} supports, {} tris in {:?}", sup.supports.len(), mesh.tris.len(), t0.elapsed());
        let mut all = tilted_model(&m, &p, zoff);
        append(&mut all, mesh.verts, mesh.tris);
        std::fs::write(path, all.to_binary_stl()).unwrap();
    }

    #[test]
    fn close_contacts_share_a_tower_through_slanted_branches() {
        let m = tall_plate();
        let mut p = params(0.0);
        let auto = AutoParams { spacing: 2.5, ..AUTO };
        let sup = auto_supports(&m, &p, &auto, &[], 1).unwrap().supports;
        let (zoff, _) = frame(&m, &p).unwrap();
        let own = support_parts(Some(&m), &sup, &p, zoff).len();
        p.tower_span = 8.0;
        let v: Vec<V3> = tilt_mesh(&m, 0.0).into_iter().map(|q| [q[0], q[1], q[2] + zoff]).collect();
        let occ = Occluder::new(&m, &v);
        let pts: Vec<(V3, f64)> = sup.iter().map(|s| ([s.x, s.y, s.z + zoff], 0.2)).collect();
        let t = plan_towers(&occ, &pts, &vec![false; pts.len()], &p, 0.9);
        let standing = t.stands.iter().filter(|&&s| s).count();
        assert!(standing < pts.len() / 2, "{standing} of {}", pts.len());
        assert_eq!(t.branches.len(), pts.len() - standing);
        assert_eq!(t.load.iter().sum::<usize>(), t.branches.len());
        for (a, _, b) in &t.branches {
            let drop = a[2] - b[2];
            let d = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt();
            assert!(drop >= 0.6 * d - 1e-9 && b[2] >= 0.9 + 1.5 - 1e-9, "{a:?} -> {b:?}");
        }
        let towered = support_parts(Some(&m), &sup, &p, zoff).len();
        assert!(towered < own, "{towered} parts vs {own}");
        // manual supports never merge
        let man: Vec<Support> = sup.iter().map(|s| Support { source: "manual".into(), ..s.clone() }).collect();
        let t = plan_towers(&occ, &pts, &vec![true; man.len()], &p, 0.9);
        assert!(t.branches.is_empty() && t.stands.iter().all(|&s| s));
    }

    #[test]
    fn bracing_can_be_switched_off() {
        let m = tall_plate();
        let mut p = params(0.0);
        let auto = AutoParams { spacing: 3.0, ..AUTO };
        let sup = auto_supports(&m, &p, &auto, &[], 1).unwrap().supports;
        let (zoff, _) = frame(&m, &p).unwrap();
        let braced = support_parts(Some(&m), &sup, &p, zoff).len();
        p.brace_gap = 0.0;
        let free = support_parts(Some(&m), &sup, &p, zoff).len();
        assert!(braced > free, "{braced} vs {free}");
    }

    #[test]
    fn tilt_ranking_prefers_fewer_overhangs() {
        let rows = rank_tilts(&mushroom(), 0.0, 60.0, 15.0, 45.0, &params(0.0));
        assert_eq!(rows.len(), 5);
        assert!(rows[0].overhang <= rows.last().unwrap().overhang);
    }

    #[test]
    fn supports_follow_spin_scale_mirror_and_place() {
        let m = mushroom();
        let mut p = params(20.0);
        p.xf = Xf { spin: 37.0, scale: 1.3, mirror: true };
        p.place = [4.0, -3.0];
        let r = auto_supports(&m, &p, &AUTO, &[], 1).unwrap();
        assert!(!r.supports.is_empty());
        let (zoff, _) = frame(&m, &p).unwrap();
        for s in &r.supports {
            // back in the model frame: under the 5 mm cap of the mushroom (radius 5)
            assert!(s.x.hypot(s.y) < 5.2, "{s:?}");
            let q = print_point([s.x, s.y, s.z], &p);
            let back = unprint_point(q, &p);
            assert!((back[0] - s.x).abs() < 1e-9 && (back[1] - s.y).abs() < 1e-9 && (back[2] - s.z).abs() < 1e-9);
            // the contact is on the piece, above the plate
            assert!(q[2] + zoff > 0.0);
        }
        // the baked piece is a valid solid sitting on the plate
        let baked = bake(&m, &r.supports, &p).unwrap();
        assert!(baked.signed_volume() > 0.0);
        assert!(baked.bbox().unwrap().0[2] >= -1e-6);
    }

    #[test]
    fn tilt_keeps_the_model_in_the_frame() {
        let (zoff, f) = frame(&mushroom(), &params(30.0)).unwrap();
        assert!(zoff.is_finite() && f.fits);
    }
}
