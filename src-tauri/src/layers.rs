//! Layer preview: the model cut at the heights a resin printer cuts it, the area of every layer and the
//! islands (pieces that start in mid-air). Ported from Owl's mesh/layers.ts.
//!
//! Everything stays in the model's own frame: the print's "up" is a unit vector there (`xform::up_of`), and
//! the printed height of a point is `scale * (up . p) + zoff`.

use std::collections::HashMap;

use openrscad_geom::Mesh;
use serde::Serialize;

use crate::supports::{self, PrintParams};
use crate::xform;

type V3 = [f64; 3];

/// How the print stands, in the model frame.
#[derive(Debug, Clone, Copy)]
pub struct LayerSpec {
    /// The print's vertical, in the model frame.
    pub up: V3,
    pub scale: f64,
    /// Printed height of the model's `up . p = 0` plane.
    pub zoff: f64,
    /// Layer height, mm.
    pub height: f64,
}

impl LayerSpec {
    /// The spec of the piece as `p` stands it (the mesh is already cut).
    pub fn of(mesh: &Mesh, p: &PrintParams, height: f64) -> Option<LayerSpec> {
        let (zoff, _) = supports::frame(mesh, p)?;
        Some(LayerSpec {
            up: xform::up_of(p.tilt, &p.xf),
            scale: p.xf.scale,
            zoff,
            height,
        })
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Island {
    pub layer: usize,
    /// Printed height of the layer, mm.
    pub z: f64,
    /// Where it is, model frame.
    pub at: V3,
    /// Its area in the print, mm².
    pub area: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerReport {
    /// Layers from the plate to the top of the model (the first ones are empty: the lift).
    pub layers: usize,
    /// The first layer that has any model in it.
    pub first: usize,
    pub height: f64,
    /// Cross-section area of each layer, mm² (index = layer).
    pub areas: Vec<f64>,
    /// Pieces that start in mid-air: no model under them and no support tip.
    pub islands: Vec<Island>,
}

/// A closed outline: points in the model frame.
type Loop = Vec<V3>;

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn unit(a: V3) -> V3 {
    let l = dot(a, a).sqrt();
    [a[0] / l, a[1] / l, a[2] / l]
}

/// Two unit vectors that, with `up`, make a frame.
fn basis(up: V3) -> (V3, V3) {
    let pick = if up[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let e1 = unit(cross(up, pick));
    (e1, cross(up, e1))
}

struct Seg {
    a: u64,
    b: u64,
    pa: V3,
    pb: V3,
}

/// The cut of triangle `t` by the plane `u = d`, as a segment whose ends are named by the edges they sit on.
fn cut_tri(m: &Mesh, u: &[f64], t: usize, d: f64, nv: u64) -> Option<Seg> {
    let ids = m.tris[t];
    let mut hit: Vec<(u64, V3)> = Vec::with_capacity(2);
    for k in 0..3 {
        let i = ids[k] as usize;
        let j = ids[(k + 1) % 3] as usize;
        if (u[i] >= d) == (u[j] >= d) {
            continue;
        }
        let f = (d - u[i]) / (u[j] - u[i]);
        let (pi, pj) = (m.verts[i], m.verts[j]);
        let key = i.min(j) as u64 * nv + i.max(j) as u64;
        hit.push((
            key,
            [
                pi[0] + f * (pj[0] - pi[0]),
                pi[1] + f * (pj[1] - pi[1]),
                pi[2] + f * (pj[2] - pi[2]),
            ],
        ));
    }
    if hit.len() != 2 {
        return None;
    }
    Some(Seg {
        a: hit[0].0,
        b: hit[1].0,
        pa: hit[0].1,
        pb: hit[1].1,
    })
}

/// Chains the segments of one layer into closed outlines.
fn chain(segs: &[Seg]) -> Vec<Loop> {
    let mut at: HashMap<u64, Vec<usize>> = HashMap::new();
    for (i, s) in segs.iter().enumerate() {
        at.entry(s.a).or_default().push(i);
        at.entry(s.b).or_default().push(i);
    }
    let mut used = vec![false; segs.len()];
    let mut loops = Vec::new();
    for s0 in 0..segs.len() {
        if used[s0] {
            continue;
        }
        let mut pts: Loop = Vec::new();
        let mut seg = s0;
        let mut key = segs[s0].a;
        loop {
            used[seg] = true;
            let s = &segs[seg];
            let (to, pt) = if s.a == key { (s.b, s.pb) } else { (s.a, s.pa) };
            pts.push(pt);
            key = to;
            match at
                .get(&key)
                .and_then(|l| l.iter().copied().find(|&i| !used[i]))
            {
                Some(next) => seg = next,
                None => break,
            }
        }
        if pts.len() >= 3 {
            loops.push(pts);
        }
    }
    loops
}

type Flat = Vec<[f64; 2]>;

fn flat(l: &Loop, e1: V3, e2: V3) -> Flat {
    l.iter().map(|&p| [dot(p, e1), dot(p, e2)]).collect()
}

fn area_of(q: &Flat) -> f64 {
    let n = q.len();
    let mut a = 0.0;
    for i in 0..n {
        let j = (i + 1) % n;
        a += q[i][0] * q[j][1] - q[j][0] * q[i][1];
    }
    a.abs() / 2.0
}

fn inside(x: f64, y: f64, q: &Flat) -> bool {
    let mut c = false;
    let n = q.len();
    let mut j = n - 1;
    for i in 0..n {
        let ([xi, yi], [xj, yj]) = (q[i], q[j]);
        if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            c = !c;
        }
        j = i;
    }
    c
}

/// Even-odd: is the point in the solid the outlines bound?
fn solid(x: f64, y: f64, loops: &[Flat]) -> bool {
    loops
        .iter()
        .fold(false, |c, q| if inside(x, y, q) { !c } else { c })
}

/// A few points spread along an outline (all of them when it is short).
fn samples(q: &Flat) -> impl Iterator<Item = [f64; 2]> + '_ {
    let step = (q.len() / 8).max(1);
    q.iter().step_by(step).copied()
}

fn dist_to_loop(x: f64, y: f64, q: &Flat) -> f64 {
    let mut best = f64::INFINITY;
    let n = q.len();
    for i in 0..n {
        let j = (i + 1) % n;
        let ([ax, ay], [bx, by]) = (q[i], q[j]);
        let (dx, dy) = (bx - ax, by - ay);
        let l2 = dx * dx + dy * dy;
        let t = if l2 > 0.0 {
            (((x - ax) * dx + (y - ay) * dy) / l2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        best = best.min((x - ax - t * dx).hypot(y - ay - t * dy));
    }
    best
}

/// Which loops are outer (an even number of loops around them) and which are holes.
fn nesting(flats: &[Flat]) -> Vec<bool> {
    flats
        .iter()
        .enumerate()
        .map(|(i, q)| {
            let [x, y] = q[0];
            let depth = flats
                .iter()
                .enumerate()
                .filter(|(j, o)| *j != i && inside(x, y, o))
                .count();
            depth % 2 == 0
        })
        .collect()
}

fn plane_of(s: &LayerSpec, layer: usize) -> f64 {
    ((layer as f64 + 0.5) * s.height - s.zoff) / s.scale
}

fn heights(m: &Mesh, up: V3) -> Vec<f64> {
    m.verts.iter().map(|&v| dot(v, up)).collect()
}

/// The outlines of the cut of the given triangles by the plane `u = d`.
fn outlines(m: &Mesh, u: &[f64], d: f64, tris: impl Iterator<Item = usize>) -> Vec<Loop> {
    let nv = m.verts.len() as u64;
    let segs: Vec<Seg> = tris.filter_map(|t| cut_tri(m, u, t, d, nv)).collect();
    chain(&segs)
}

/// Cross-section area of every layer, and the islands: an outline whose layer has no model under it and no
/// support tip near it, so the resin would hang in mid-air. `tips` are the support contacts (model frame).
pub fn layer_stack(m: &Mesh, s: &LayerSpec, tips: &[V3]) -> LayerReport {
    let empty = LayerReport {
        layers: 0,
        first: 0,
        height: s.height,
        areas: Vec::new(),
        islands: Vec::new(),
    };
    if m.tris.is_empty() || s.height.is_nan() || s.height <= 0.0 {
        return empty;
    }
    let u = heights(m, s.up);
    let (lo, hi) = u
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), &x| {
            (l.min(x), h.max(x))
        });
    if hi.is_nan() || lo.is_nan() || hi <= lo {
        return empty;
    }
    let first = ((s.scale * lo + s.zoff) / s.height).floor().max(0.0) as usize;
    let last = (((s.scale * hi + s.zoff) / s.height).floor().max(0.0) as usize).max(first);
    let count = last + 1;
    // triangles by the layers they cross
    let mut per_layer: Vec<Vec<usize>> = vec![Vec::new(); count];
    for (t, ids) in m.tris.iter().enumerate() {
        let h = [u[ids[0] as usize], u[ids[1] as usize], u[ids[2] as usize]];
        let (tl, th) = (h[0].min(h[1]).min(h[2]), h[0].max(h[1]).max(h[2]));
        if th <= tl {
            continue;
        }
        let k0 = ((s.scale * tl + s.zoff) / s.height - 0.5 - 1e-9)
            .ceil()
            .max(first as f64) as usize;
        let k1v = ((s.scale * th + s.zoff) / s.height - 0.5 + 1e-9).floor();
        if k1v < 0.0 {
            continue;
        }
        let k1 = (k1v as usize).min(last);
        for (k, bucket) in per_layer.iter_mut().enumerate().take(k1 + 1).skip(k0) {
            let d = plane_of(s, k);
            if tl < d && d <= th {
                bucket.push(t);
            }
        }
    }
    let (e1, e2) = basis(s.up);
    let tip_pts: Vec<(f64, f64, f64)> = tips
        .iter()
        .map(|&p| (dot(p, e1), dot(p, e2), dot(p, s.up)))
        .collect();
    let mut areas = vec![0.0; count];
    let mut islands = Vec::new();
    let mut prev: Vec<Flat> = Vec::new();
    let mut prev_outer: Vec<bool> = Vec::new();
    let reach = 4.0 * s.height;
    for k in first..=last {
        let d = plane_of(s, k);
        let loops = outlines(m, &u, d, per_layer[k].iter().copied());
        let flats: Vec<Flat> = loops.iter().map(|l| flat(l, e1, e2)).collect();
        let outer = nesting(&flats);
        let area: f64 = flats
            .iter()
            .zip(&outer)
            .map(|(q, &o)| if o { area_of(q) } else { -area_of(q) })
            .sum();
        areas[k] = area.max(0.0) * s.scale * s.scale;
        if k > first {
            for (i, q) in flats.iter().enumerate() {
                if !outer[i] {
                    continue;
                }
                let a = area_of(q);
                if a * s.scale * s.scale < 0.01 {
                    continue;
                }
                // model under it: a point of this outline over last layer's solid, or the other way round
                let under = samples(q).any(|[x, y]| solid(x, y, &prev))
                    || prev
                        .iter()
                        .enumerate()
                        .any(|(j, pq)| prev_outer[j] && samples(pq).any(|[x, y]| inside(x, y, q)));
                if under {
                    continue;
                }
                let held = tip_pts.iter().any(|&(x, y, h)| {
                    (h - d).abs() <= reach / s.scale
                        && (inside(x, y, q) || dist_to_loop(x, y, q) <= 0.6 / s.scale)
                });
                if held {
                    continue;
                }
                let l = &loops[i];
                let mut c = [0.0; 3];
                for p in l {
                    for r in 0..3 {
                        c[r] += p[r] / l.len() as f64;
                    }
                }
                islands.push(Island {
                    layer: k,
                    z: (k as f64 + 0.5) * s.height,
                    at: c,
                    area: a * s.scale * s.scale,
                });
            }
        }
        prev = flats;
        prev_outer = outer;
    }
    LayerReport {
        layers: count,
        first,
        height: s.height,
        areas,
        islands,
    }
}

/// The outline of one layer as closed loops of points in the model frame, for drawing it on the model.
pub fn layer_outline(m: &Mesh, s: &LayerSpec, layer: usize) -> Vec<Vec<V3>> {
    let u = heights(m, s.up);
    outlines(m, &u, plane_of(s, layer), 0..m.tris.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cuboid(x: f64, y: f64, z: f64, at: V3) -> Mesh {
        let c = |a: f64, b: f64, d: f64| [at[0] + a, at[1] + b, at[2] + d];
        let v = vec![
            c(0.0, 0.0, 0.0),
            c(x, 0.0, 0.0),
            c(x, y, 0.0),
            c(0.0, y, 0.0),
            c(0.0, 0.0, z),
            c(x, 0.0, z),
            c(x, y, z),
            c(0.0, y, z),
        ];
        let t = vec![
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ];
        Mesh { verts: v, tris: t }
    }

    fn concat(a: Mesh, b: Mesh) -> Mesh {
        let n = a.verts.len() as u32;
        let mut verts = a.verts;
        verts.extend(b.verts);
        let mut tris = a.tris;
        tris.extend(b.tris.into_iter().map(|t| [t[0] + n, t[1] + n, t[2] + n]));
        Mesh { verts, tris }
    }

    fn params(tilt: f64, scale: f64) -> PrintParams {
        PrintParams {
            tilt,
            lift: 2.0,
            tip: 0.4,
            base: 0.7,
            raft: 0.0,
            raft_radius: 3.0,
            brace_gap: 8.0,
            brace_radius: 0.35,
            tower_span: 8.0,
            xf: xform::Xf {
                scale,
                ..xform::Xf::default()
            },
            place: [0.0, 0.0],
            bed: [100.0, 100.0, 100.0],
            cut: None,
        }
    }

    fn report(m: &Mesh, p: &PrintParams, tips: &[V3]) -> LayerReport {
        layer_stack(m, &LayerSpec::of(m, p, 0.05).unwrap(), tips)
    }

    #[test]
    fn cuts_a_box_into_layers_of_its_footprint() {
        let m = cuboid(10.0, 4.0, 3.0, [0.0; 3]);
        let r = report(&m, &params(0.0, 1.0), &[]);
        assert!(r.first > 30);
        assert!(r.layers - r.first >= 59);
        assert!((r.areas[r.first + 3] - 40.0).abs() < 1e-3);
        assert!(r.islands.is_empty());
    }

    #[test]
    fn scale_grows_the_section() {
        let m = cuboid(10.0, 4.0, 3.0, [0.0; 3]);
        let r = report(&m, &params(0.0, 2.0), &[]);
        assert!((r.areas[r.first + 3] - 160.0).abs() < 1e-3);
    }

    #[test]
    fn flags_a_piece_hanging_in_mid_air_and_accepts_a_tip_under_it() {
        let m = concat(
            cuboid(10.0, 10.0, 1.0, [0.0; 3]),
            cuboid(2.0, 2.0, 1.0, [4.0, 4.0, 5.0]),
        );
        let r = report(&m, &params(0.0, 1.0), &[]);
        assert_eq!(r.islands.len(), 1);
        assert!((r.islands[0].area - 4.0).abs() < 1e-2);
        assert!((r.islands[0].at[2] - 5.0).abs() < 0.1);
        let held = report(&m, &params(0.0, 1.0), &[[5.0, 5.0, 5.0]]);
        assert!(held.islands.is_empty());
    }

    #[test]
    fn draws_the_outline_of_a_layer() {
        let m = cuboid(10.0, 4.0, 3.0, [0.0; 3]);
        let p = params(0.0, 1.0);
        let s = LayerSpec::of(&m, &p, 0.05).unwrap();
        let r = layer_stack(&m, &s, &[]);
        let loops = layer_outline(&m, &s, r.first + 2);
        assert_eq!(loops.len(), 1);
        assert!(loops[0].len() >= 4);
    }

    #[test]
    fn a_tilted_plate_is_still_one_piece() {
        let m = cuboid(10.0, 10.0, 4.0, [0.0; 3]);
        let r = report(&m, &params(30.0, 1.0), &[]);
        assert!(r.islands.is_empty());
    }
}
