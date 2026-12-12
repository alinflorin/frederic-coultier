//! Where the piece stands when printed, besides the tilt: turn about Z, scale, mirror, a cut by a plane
//! and the best turn for the plate. Ported from Owl's mesh/xform.ts and the plane cut and arrange of
//! mesh/boolean.ts and mesh/api.ts.
//!
//! The printed frame of a model point is: mirror (x to -x), then turn about Z by `spin`, then scale
//! (all this is [`Xf`]), then the tilt about X (supports.rs), then the lift, then the placing offset.

use std::borrow::Cow;

use openrscad_geom::Mesh;
use serde::{Deserialize, Serialize};

use crate::supports::{self, PrintParams};

type V3 = [f64; 3];

fn one() -> f64 {
    1.0
}

/// The turn about Z, uniform scale and mirror the piece gets before it is tilted onto the plate.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Xf {
    /// Degrees about Z.
    #[serde(default)]
    pub spin: f64,
    #[serde(default = "one")]
    pub scale: f64,
    /// Left/right mirror (x to -x), done before the turn.
    #[serde(default)]
    pub mirror: bool,
}

impl Default for Xf {
    fn default() -> Self {
        Xf { spin: 0.0, scale: 1.0, mirror: false }
    }
}

impl Xf {
    pub fn is_identity(&self) -> bool {
        self.spin == 0.0 && self.scale == 1.0 && !self.mirror
    }

    fn cs(&self) -> (f64, f64) {
        let (s, c) = self.spin.to_radians().sin_cos();
        (c, s)
    }

    /// Raw model frame to printed frame (before the tilt).
    pub fn fwd_point(&self, p: V3) -> V3 {
        let (c, s) = self.cs();
        let px = if self.mirror { -p[0] } else { p[0] };
        [
            self.scale * (px * c - p[1] * s),
            self.scale * (px * s + p[1] * c),
            self.scale * p[2],
        ]
    }

    /// And back.
    #[cfg(test)]
    pub fn back_point(&self, p: V3) -> V3 {
        let (c, s) = self.cs();
        let (a, b, d) = (p[0] / self.scale, p[1] / self.scale, p[2] / self.scale);
        let px = a * c + b * s;
        [if self.mirror { -px } else { px }, -a * s + b * c, d]
    }
}

/// The direction the print builds upwards, in the model's frame: mirrored left/right, turned about Z by
/// `spin`, then tilted about X.
pub fn up_of(tilt: f64, xf: &Xf) -> V3 {
    let (s, c) = tilt.to_radians().sin_cos();
    let x = xf.spin.to_radians().sin() * s;
    [if xf.mirror { -x } else { x }, xf.spin.to_radians().cos() * s, c]
}

/// The mesh with the corners of every triangle swapped when `xf` mirrors, so that its vertices (already in
/// the printed frame) still face outwards. Without a mirror the mesh is borrowed as it is.
pub fn oriented<'a>(mesh: &'a Mesh, xf: &Xf) -> Cow<'a, Mesh> {
    if !xf.mirror {
        return Cow::Borrowed(mesh);
    }
    Cow::Owned(Mesh {
        verts: mesh.verts.clone(),
        tris: mesh.tris.iter().map(|t| [t[0], t[2], t[1]]).collect(),
    })
}

/// The whole mesh in the printed frame before the tilt (a mirror turns the inside out: corners are swapped).
pub fn fwd_mesh(mesh: &Mesh, xf: &Xf) -> Mesh {
    if xf.is_identity() {
        return mesh.clone();
    }
    let verts = mesh.verts.iter().map(|&v| xf.fwd_point(v)).collect();
    Mesh { verts, tris: oriented(mesh, xf).tris.clone() }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    X,
    Y,
    Z,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Keep {
    Low,
    High,
}

/// Keeps one side of a plane through the piece, in the model frame.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CutSpec {
    pub axis: Axis,
    pub at: f64,
    pub keep: Keep,
}

/// One side of the piece cut by a plane; the cut face is closed.
pub fn cut_mesh(mesh: &Mesh, c: &CutSpec) -> Result<Mesh, String> {
    let i = match c.axis {
        Axis::X => 0,
        Axis::Y => 1,
        Axis::Z => 2,
    };
    let high = c.keep == Keep::High;
    let mut n = [0.0; 3];
    n[i] = if high { 1.0 } else { -1.0 };
    let w = mesh.welded(1e-6);
    let props: Vec<f64> = w.verts.iter().flatten().copied().collect();
    let tris: Vec<u64> = w.tris.iter().flatten().map(|&i| u64::from(i)).collect();
    let man = manifold_csg::Manifold::from_mesh_f64(&props, 3, &tris)
        .map_err(|e| format!("cannot cut: the piece is not a closed solid ({e})"))?;
    let r = man.trim_by_plane(n, if high { c.at } else { -c.at });
    let (p, k, t) = r.to_mesh_f64();
    let verts = if k >= 3 { p.chunks(k).map(|q| [q[0], q[1], q[2]]).collect() } else { Vec::new() };
    let tris: Vec<[u32; 3]> = t.chunks(3).map(|q| [q[0] as u32, q[1] as u32, q[2] as u32]).collect();
    if tris.is_empty() {
        return Err("the cut plane leaves nothing of the piece: it lies beyond the side that is kept".into());
    }
    Ok(Mesh { verts, tris })
}

/// The mesh with the cut of `p` applied (borrowed when there is none).
pub fn cut_for<'a>(mesh: &'a Mesh, p: &PrintParams) -> Result<Cow<'a, Mesh>, String> {
    match &p.cut {
        Some(c) => Ok(Cow::Owned(cut_mesh(mesh, c)?)),
        None => Ok(Cow::Borrowed(mesh)),
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Arranged {
    /// Best turn about Z, degrees.
    pub spin: f64,
    /// Printed size (x, y, z including the lift).
    pub size: V3,
    pub fits: bool,
    /// Offset that puts the piece's footprint at the plate centre, mm.
    pub place: [f64; 2],
}

/// The turn about Z (0 to 175 degrees in steps of 5) that fits the plate best; ties prefer a quarter turn.
/// Also the offset that centres the footprint on the plate centre.
pub fn arrange(mesh: &Mesh, p: &PrintParams) -> Option<Arranged> {
    let mut best: Option<(f64, f64, V3, bool, [f64; 2])> = None;
    let mut spin = 0.0;
    while spin < 180.0 {
        let q = PrintParams { xf: Xf { spin, ..p.xf }, place: [0.0, 0.0], ..*p };
        let (_, fr) = supports::frame(mesh, &q)?;
        let v = supports::print_verts(mesh, &q);
        let (lo, hi) = supports::bounds(&v)?;
        let place = [-(lo[0] + hi[0]) / 2.0, -(lo[1] + hi[1]) / 2.0];
        let score = (fr.size[0] / p.bed[0]).max(fr.size[1] / p.bed[1]) * if spin % 90.0 == 0.0 { 0.95 } else { 1.0 };
        if best.as_ref().is_none_or(|b| score < b.1 - 1e-9) {
            best = Some((spin, score, fr.size, fr.fits, place));
        }
        spin += 5.0;
    }
    best.map(|(spin, _, size, fits, place)| Arranged { spin, size, fits, place })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cuboid(x: f64, y: f64, z: f64) -> Mesh {
        let v = vec![
            [0.0, 0.0, 0.0],
            [x, 0.0, 0.0],
            [x, y, 0.0],
            [0.0, y, 0.0],
            [0.0, 0.0, z],
            [x, 0.0, z],
            [x, y, z],
            [0.0, y, z],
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

    fn params() -> PrintParams {
        PrintParams {
            tilt: 0.0,
            lift: 1.0,
            tip: 0.4,
            base: 0.7,
            raft: 0.0,
            raft_radius: 3.0,
            brace_gap: 8.0,
            brace_radius: 0.35,
            tower_span: 8.0,
            xf: Xf::default(),
            place: [0.0, 0.0],
            bed: [100.0, 40.0, 100.0],
            cut: None,
        }
    }

    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-6, "{a} vs {b}");
    }

    #[test]
    fn spin_and_scale_round_trip_points() {
        let x = Xf { spin: 37.0, scale: 1.4, mirror: false };
        let p = x.back_point(x.fwd_point([3.0, -2.0, 5.0]));
        near(p[0], 3.0);
        near(p[1], -2.0);
        near(p[2], 5.0);
        let m = Xf { spin: 30.0, scale: 1.5, mirror: true };
        let p = m.back_point(m.fwd_point([3.0, -2.0, 5.0]));
        near(p[0], 3.0);
        near(p[1], -2.0);
    }

    #[test]
    fn a_quarter_turn_swaps_the_footprint_and_scale_grows_it() {
        let m = cuboid(20.0, 4.0, 4.0);
        let size = |xf: Xf| supports::frame(&m, &PrintParams { xf, ..params() }).unwrap().1.size;
        near(size(Xf::default())[0], 20.0);
        let b = size(Xf { spin: 90.0, ..Xf::default() });
        near(b[0], 4.0);
        near(b[1], 20.0);
        near(size(Xf { scale: 2.0, ..Xf::default() })[0], 40.0);
    }

    #[test]
    fn mirror_keeps_the_solid_valid() {
        let m = cuboid(10.0, 4.0, 4.0);
        let mm = fwd_mesh(&m, &Xf { mirror: true, ..Xf::default() });
        let (lo, hi) = mm.bbox().unwrap();
        near(lo[0], -10.0);
        near(hi[0], 0.0);
        near(mm.signed_volume(), m.signed_volume());
        let x = Xf { mirror: true, spin: 30.0, scale: 1.5 };
        near(fwd_mesh(&m, &x).signed_volume(), m.signed_volume() * 1.5f64.powi(3));
    }

    #[test]
    fn overhang_follows_the_spin() {
        let a = Xf { spin: 90.0, ..Xf::default() };
        near(up_of(30.0, &a)[0], 0.5);
        near(up_of(30.0, &Xf { mirror: true, ..a })[0], -0.5);
        near(up_of(30.0, &Xf::default())[1], 0.5);
    }

    #[test]
    fn cut_keeps_one_side_and_closes_the_face() {
        let m = cuboid(10.0, 10.0, 10.0);
        let hi = cut_mesh(&m, &CutSpec { axis: Axis::Z, at: 4.0, keep: Keep::High }).unwrap();
        near(hi.signed_volume(), 600.0);
        near(hi.bbox().unwrap().0[2], 4.0);
        let lo = cut_mesh(&m, &CutSpec { axis: Axis::X, at: 3.0, keep: Keep::Low }).unwrap();
        near(lo.signed_volume(), 300.0);
        near(lo.bbox().unwrap().1[0], 3.0);
    }

    #[test]
    fn arrange_turns_a_long_piece_along_the_wide_side() {
        let p = params();
        let r = arrange(&cuboid(4.0, 80.0, 4.0), &p).unwrap();
        assert_eq!(r.spin, 90.0);
        assert!(r.fits);
        assert_eq!(arrange(&cuboid(80.0, 4.0, 4.0), &p).unwrap().spin, 0.0);
        // the footprint is centred on the plate centre
        let q = PrintParams { xf: Xf { spin: r.spin, ..p.xf }, place: r.place, ..p };
        let v = supports::print_verts(&cuboid(4.0, 80.0, 4.0), &q);
        let (lo, hi) = supports::bounds(&v).unwrap();
        near(lo[0] + hi[0], 0.0);
        near(lo[1] + hi[1], 0.0);
    }
}
