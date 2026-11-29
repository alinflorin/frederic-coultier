//! `.occt.js`: JavaScript over OpenCASCADE (B-rep), through the `cadrum` crate (OCCT 8.0.1, precompiled).
//!
//! Shapes are lists of solids that live in an arena on the Rust side; wires are lists of edges. Angles in
//! scripts are degrees. Edges and faces to fillet, chamfer or shell are picked in JS from `shape.edges()`
//! and `shape.faces()`, which describe them, and passed back.

use std::cell::RefCell;
use std::rc::Rc;

use cadrum::{BSplineEnd, DVec3, Edge, Face, ProfileOrient, Solid, Tessellation};
use openrscad_geom::Mesh;
use rquickjs::{Ctx, Function};

use super::js::{self, throw};
use super::weld::welded;
use super::{Engine, Output};
use crate::render::RenderFailure;

pub struct OcctJs;

impl Engine for OcctJs {
    fn id(&self) -> &'static str {
        "occt"
    }
    fn name(&self) -> &'static str {
        "OpenCASCADE (JavaScript)"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &[".occt.js"]
    }

    fn render(&self, source: &str) -> Result<Output, RenderFailure> {
        let arena = Rc::new(RefCell::new(Arena::new()));
        let a = arena.clone();
        let (mesh, echoes) = js::run(source, PRELUDE, move |ctx| install(ctx, &a), {
            let arena = arena.clone();
            move |ctx, value| {
                let finish: Function = ctx.globals().get("__finish").map_err(|e| e.to_string())?;
                let id: i32 = finish.call((value,)).map_err(|e| match e {
                    rquickjs::Error::Exception => ctx
                        .catch()
                        .as_exception()
                        .and_then(|x| x.message())
                        .unwrap_or_else(|| "the script did not return a shape".into()),
                    e => e.to_string(),
                })?;
                let arena = arena.borrow();
                arena.mesh(id)
            }
        })?;
        Ok(Output { mesh, echoes, diagnostics: Vec::new() })
    }
}

struct Arena {
    shapes: Vec<Vec<Solid>>,
    wires: Vec<Vec<Edge>>,
    tess: Tessellation,
}

impl Arena {
    fn new() -> Self {
        // finer than the library default: pieces are small and printed
        let tess = Tessellation { deflection_linear: 0.001, deflection_angular: 0.2, relative_linear: true };
        Self { shapes: Vec::new(), wires: Vec::new(), tess }
    }
    fn shape(&self, id: i32) -> Result<&Vec<Solid>, String> {
        usize::try_from(id).ok().and_then(|i| self.shapes.get(i)).ok_or_else(|| "not a Shape".to_string())
    }
    fn wire(&self, id: i32) -> Result<&Vec<Edge>, String> {
        usize::try_from(id).ok().and_then(|i| self.wires.get(i)).ok_or_else(|| "not a Wire".to_string())
    }
    fn add(&mut self, s: Vec<Solid>) -> i32 {
        self.shapes.push(s);
        (self.shapes.len() - 1) as i32
    }
    fn add_wire(&mut self, w: Vec<Edge>) -> i32 {
        self.wires.push(w);
        (self.wires.len() - 1) as i32
    }
    fn mesh(&self, id: i32) -> Result<Mesh, String> {
        let solids = self.shape(id)?;
        if solids.is_empty() {
            return Ok(Mesh::new());
        }
        let m = Solid::mesh(solids.iter(), self.tess).map_err(|e| format!("could not mesh the shape: {e}"))?;
        let points: Vec<[f64; 3]> = m.vertices.iter().map(|v| [v.x, v.y, v.z]).collect();
        let tris: Vec<[usize; 3]> = m.indices.as_chunks::<3>().0.iter().map(|t| [t[0], t[1], t[2]]).collect();
        Ok(welded(&points, &tris))
    }
}

fn v3(a: f64, b: f64, c: f64) -> DVec3 {
    DVec3::new(a, b, c)
}

fn points3(flat: &[f64]) -> Vec<DVec3> {
    flat.as_chunks::<3>().0.iter().map(|p| v3(p[0], p[1], p[2])).collect()
}

/// `Solid` results of a boolean over the solids of two shapes: `op` 0 union, 1 difference, 2 intersection.
fn boolean(op: i32, a: &[Solid], b: &[Solid]) -> Result<Vec<Solid>, String> {
    if a.is_empty() || b.is_empty() {
        return Ok(match (op, a.is_empty()) {
            (0, true) => b.to_vec(),
            (0, false) | (1, false) => a.to_vec(),
            _ => Vec::new(),
        });
    }
    let all: Vec<&Solid> = a.iter().chain(b.iter()).collect();
    let na = a.len() as i64;
    let nb = b.len() as i64;
    let mut clauses: Vec<i64> = Vec::new();
    match op {
        0 => {
            for i in 1..=na + nb {
                clauses.extend([i, 0]);
            }
        }
        1 => {
            for i in 1..=na {
                clauses.push(i);
                clauses.extend((na + 1..=na + nb).map(|j| -j));
                clauses.push(0);
            }
        }
        _ => {
            for i in 1..=na {
                for j in na + 1..=na + nb {
                    clauses.extend([i, j, 0]);
                }
            }
        }
    }
    let expr = Solid::boolean(all, clauses);
    match expr.build_vec() {
        Ok(v) => Ok(v),
        // an empty result (disjoint intersection, or all cut away) is not an error
        Err(cadrum::Error::NotOne(0)) => Ok(Vec::new()),
        Err(e) => Err(format!("boolean failed: {e}")),
    }
}

macro_rules! native {
    ($ctx:expr, $name:literal, $f:expr) => {
        $ctx.globals().set($name, Function::new($ctx.clone(), $f)?.with_name($name)?)?;
    };
}

fn install<'js>(ctx: &Ctx<'js>, root: &Rc<RefCell<Arena>>) -> rquickjs::Result<()> {
    // new shape from a fallible constructor
    macro_rules! make {
        ($name:literal, |$c:ident, $a:ident $(, $arg:ident : $ty:ty)*| $body:expr) => {{
            let arena = root.clone();
            native!(ctx, $name, move |$c: Ctx<'js> $(, $arg: $ty)*| -> rquickjs::Result<i32> {
                let mut $a = arena.borrow_mut();
                let out: Result<Vec<Solid>, String> = (|| -> Result<Vec<Solid>, String> { $body })();
                let out = out.map_err(|e| throw(&$c, e))?;
                Ok($a.add(out))
            });
        }};
    }
    macro_rules! make_wire {
        ($name:literal, |$c:ident, $a:ident $(, $arg:ident : $ty:ty)*| $body:expr) => {{
            let arena = root.clone();
            native!(ctx, $name, move |$c: Ctx<'js> $(, $arg: $ty)*| -> rquickjs::Result<i32> {
                let mut $a = arena.borrow_mut();
                let out: Result<Vec<Edge>, String> = (|| -> Result<Vec<Edge>, String> { $body })();
                let out = out.map_err(|e| throw(&$c, e))?;
                Ok($a.add_wire(out))
            });
        }};
    }
    macro_rules! get {
        ($name:literal, $ret:ty, |$c:ident, $a:ident $(, $arg:ident : $ty:ty)*| $body:expr) => {{
            let arena = root.clone();
            native!(ctx, $name, move |$c: Ctx<'js> $(, $arg: $ty)*| -> rquickjs::Result<$ret> {
                let $a = arena.borrow();
                let out: Result<$ret, String> = (|| -> Result<$ret, String> { $body })();
                out.map_err(|e| throw(&$c, e))
            });
        }};
    }

    // --- primitives
    make!("o_box", |c, a, x0: f64, y0: f64, z0: f64, x1: f64, y1: f64, z1: f64| {
        let _ = &a;
        Ok(vec![Solid::cube(v3(x0, y0, z0), v3(x1, y1, z1))])
    });
    make!("o_sphere", |c, a, r: f64| {
        let _ = &a;
        if r <= 0.0 { Err("sphere: the radius must be positive".to_string()) } else { Ok(vec![Solid::sphere(r)]) }
    });
    make!("o_cylinder", |c, a, r: f64, x: f64, y: f64, z: f64| {
        let _ = &a;
        if r <= 0.0 { Err("cylinder: the radius must be positive".to_string()) } else { Ok(vec![Solid::cylinder(r, v3(x, y, z))]) }
    });
    make!("o_cone", |c, a, r1: f64, r2: f64, x: f64, y: f64, z: f64| {
        let _ = &a;
        Ok(vec![Solid::cone(r1, r2, v3(x, y, z))])
    });
    make!("o_torus", |c, a, r1: f64, r2: f64, x: f64, y: f64, z: f64| {
        let _ = &a;
        Ok(vec![Solid::torus(r1, r2, v3(x, y, z))])
    });
    make!("o_half_space", |c, a, ox: f64, oy: f64, oz: f64, nx: f64, ny: f64, nz: f64| {
        let _ = &a;
        Ok(vec![Solid::half_space(v3(ox, oy, oz), v3(nx, ny, nz))])
    });

    // --- wires (a wire is a list of edges)
    make_wire!("w_line", |c, a, x0: f64, y0: f64, z0: f64, x1: f64, y1: f64, z1: f64| {
        let _ = &a;
        Edge::line(v3(x0, y0, z0), v3(x1, y1, z1)).map(|e| vec![e]).map_err(|e| e.to_string())
    });
    make_wire!("w_arc", |c, a, p: Vec<f64>| {
        let _ = &a;
        let p = points3(&p);
        if p.len() != 3 { return Err("arc: three points are needed".to_string()); }
        Edge::arc_3pts(p[0], p[1], p[2]).map(|e| vec![e]).map_err(|e| e.to_string())
    });
    make_wire!("w_circle", |c, a, r: f64, x: f64, y: f64, z: f64| {
        let _ = &a;
        Edge::circle(r, v3(x, y, z)).map(|e| vec![e]).map_err(|e| e.to_string())
    });
    make_wire!("w_polygon", |c, a, p: Vec<f64>| {
        let _ = &a;
        Edge::polygon(&points3(&p)).map_err(|e| e.to_string())
    });
    make_wire!("w_bspline", |c, a, p: Vec<f64>, closed: bool| {
        let _ = &a;
        let end = if closed { BSplineEnd::Periodic } else { BSplineEnd::NotAKnot };
        Edge::bspline(&points3(&p), end).map(|e| vec![e]).map_err(|e| e.to_string())
    });
    make_wire!("w_helix", |c, a, p: Vec<f64>| {
        let _ = &a;
        if p.len() != 9 { return Err("helix: bad arguments".to_string()); }
        Edge::helix(p[0], p[1], p[2], v3(p[3], p[4], p[5]), v3(p[6], p[7], p[8])).map(|e| vec![e]).map_err(|e| e.to_string())
    });
    make_wire!("w_join", |c, a, ids: Vec<i32>| {
        let mut out = Vec::new();
        for id in ids {
            out.extend(a.wire(id)?.iter().cloned());
        }
        Ok(out)
    });
    make_wire!("w_translate", |c, a, id: i32, x: f64, y: f64, z: f64| {
        Ok(a.wire(id)?.iter().cloned().map(|e| e.translate(v3(x, y, z))).collect())
    });
    make_wire!("w_rotate", |c, a, id: i32, o: Vec<f64>, rad: f64| {
        Ok(a.wire(id)?.iter().cloned().map(|e| e.rotate(v3(o[0], o[1], o[2]), v3(o[3], o[4], o[5]), rad)).collect())
    });
    make_wire!("w_scale", |c, a, id: i32, cx: f64, cy: f64, cz: f64, f: f64| {
        Ok(a.wire(id)?.iter().cloned().map(|e| e.scale(v3(cx, cy, cz), f)).collect())
    });
    make_wire!("w_mirror", |c, a, id: i32, o: Vec<f64>| {
        Ok(a.wire(id)?.iter().cloned().map(|e| e.mirror(v3(o[0], o[1], o[2]), v3(o[3], o[4], o[5]))).collect())
    });
    get!("w_ends", Vec<f64>, |c, a, id: i32| {
        let w = a.wire(id)?;
        match (w.first(), w.last()) {
            (Some(f), Some(l)) => {
                let (s, e) = (f.start_point(), l.end_point());
                Ok(vec![s.x, s.y, s.z, e.x, e.y, e.z])
            }
            _ => Ok(Vec::new()),
        }
    });
    get!("w_closed", bool, |c, a, id: i32| Ok(cadrum::Edge::is_loop(a.wire(id)?.iter())));

    // --- solids from wires
    make!("o_extrude", |c, a, wire: i32, x: f64, y: f64, z: f64| {
        Solid::extrude(a.wire(wire)?.iter(), v3(x, y, z)).map(|s| vec![s]).map_err(|e| format!("extrude: {e}"))
    });
    make!("o_revolve", |c, a, wire: i32, ax: Vec<f64>, rad: f64| {
        Solid::revolve(a.wire(wire)?.iter(), v3(ax[0], ax[1], ax[2]), v3(ax[3], ax[4], ax[5]), rad)
            .map(|s| vec![s])
            .map_err(|e| format!("revolve: {e}"))
    });
    make!("o_sweep", |c, a, profile: i32, spine: i32, mode: i32, ux: f64, uy: f64, uz: f64| {
        let orient = match mode {
            1 => ProfileOrient::Torsion,
            2 => ProfileOrient::Up(v3(ux, uy, uz)),
            _ => ProfileOrient::Fixed,
        };
        Solid::sweep(a.wire(profile)?.iter(), a.wire(spine)?.iter(), orient).map(|s| vec![s]).map_err(|e| format!("sweep: {e}"))
    });
    make!("o_loft", |c, a, sections: Vec<i32>, ruled: bool| {
        let wires = sections.iter().map(|&i| a.wire(i).map(|w| w.iter())).collect::<Result<Vec<_>, _>>()?;
        Solid::loft(wires, ruled).map(|s| vec![s]).map_err(|e| format!("loft: {e}"))
    });

    // --- text: every letter an extruded face, kept as its own solid
    make!("o_text", |c, a, text: String, font: String, halign: String, valign: String, nums: Vec<f64>| {
        let _ = &a;
        let o = super::text::TextOptions { size: nums[0], font, halign, valign, spacing: nums[1], segments: nums[2] as u32 };
        let depth = nums[3];
        if !(depth.is_finite() && depth > 0.0) {
            return Err("text: the depth must be positive".to_string());
        }
        let ring = |p: &[[f64; 2]]| Edge::polygon(&p.iter().map(|q| v3(q[0], q[1], 0.0)).collect::<Vec<_>>()).map_err(|e| e.to_string());
        let mut solids = Vec::new();
        for (outer, holes) in super::text::pieces(super::text::contours(&text, &o)?) {
            let mut profile = ring(&outer)?;
            for h in &holes {
                profile.extend(ring(h)?);
            }
            solids.push(Solid::extrude(profile.iter(), v3(0.0, 0.0, depth)).map_err(|e| format!("text: {e}"))?);
        }
        Ok(solids)
    });

    // --- booleans
    make!("o_boolean", |c, a, op: i32, x: i32, y: i32| boolean(op, a.shape(x)?, a.shape(y)?));
    make!("o_union_all", |c, a, ids: Vec<i32>| {
        let mut acc: Vec<Solid> = Vec::new();
        for id in ids {
            let next = a.shape(id)?;
            acc = if acc.is_empty() { next.clone() } else { boolean(0, &acc, next)? };
        }
        Ok(acc)
    });

    // --- transforms
    make!("o_translate", |c, a, id: i32, x: f64, y: f64, z: f64| {
        Ok(a.shape(id)?.iter().cloned().map(|s| s.translate(v3(x, y, z))).collect())
    });
    make!("o_rotate", |c, a, id: i32, o: Vec<f64>, rad: f64| {
        Ok(a.shape(id)?.iter().cloned().map(|s| s.rotate(v3(o[0], o[1], o[2]), v3(o[3], o[4], o[5]), rad)).collect())
    });
    make!("o_scale", |c, a, id: i32, cx: f64, cy: f64, cz: f64, f: f64| {
        Ok(a.shape(id)?.iter().cloned().map(|s| s.scale(v3(cx, cy, cz), f)).collect())
    });
    make!("o_mirror", |c, a, id: i32, o: Vec<f64>| {
        Ok(a.shape(id)?.iter().cloned().map(|s| s.mirror(v3(o[0], o[1], o[2]), v3(o[3], o[4], o[5]))).collect())
    });
    make!("o_clean", |c, a, id: i32| {
        a.shape(id)?.iter().map(|s| s.clean().map_err(|e| format!("clean: {e}"))).collect()
    });

    // --- edge and face operations; `refs` index the edges (or faces) of all the solids of the shape, in order
    make!("o_fillet", |c, a, id: i32, radius: f64, refs: Vec<i32>| edge_op(&a, id, &refs, |s, es| s.fillet_edges(radius, es.iter().copied()).map_err(|e| format!("fillet: {e}"))));
    make!("o_chamfer", |c, a, id: i32, dist: f64, refs: Vec<i32>| edge_op(&a, id, &refs, |s, es| s.chamfer_edges(dist, es.iter().copied()).map_err(|e| format!("chamfer: {e}"))));
    make!("o_shell", |c, a, id: i32, thickness: f64, refs: Vec<i32>| face_op(&a, id, &refs, |s, fs| s.shell(thickness, fs.iter().copied()).map_err(|e| format!("shell: {e}"))));
    make!("o_offset", |c, a, id: i32, d: f64, refs: Vec<i32>| face_op(&a, id, &refs, |s, fs| s.offset(d, fs.iter().copied()).map_err(|e| format!("offset: {e}"))));

    // --- queries
    get!("o_edges", Vec<f64>, |c, a, id: i32| {
        // per edge: start (3), end (3), middle of the curve (3), closed flag
        let mut out = Vec::new();
        for s in a.shape(id)? {
            for e in s.iter_edge() {
                let (p, q) = (e.start_point(), e.end_point());
                let seg = e.approximation_segments(a.tess);
                let mid = if seg.is_empty() { (p + q) * 0.5 } else { seg[seg.len() / 2] };
                out.extend([p.x, p.y, p.z, q.x, q.y, q.z, mid.x, mid.y, mid.z, f64::from(u8::from(Edge::is_loop([e])))]);
            }
        }
        Ok(out)
    });
    get!("o_faces", Vec<f64>, |c, a, id: i32| {
        // per face: centre (3), area, axis (3, zero if not elementary), kind (1 plane, 2 cylinder, 3 cone, 4 sphere, 5 torus, 0 other), radius
        let mut out = Vec::new();
        for s in a.shape(id)? {
            for f in s.iter_face() {
                let ctr = f.center();
                let (axis, kind, radius) = match f.surface() {
                    Some(sf) => {
                        let (k, r) = match sf.kind {
                            cadrum::SurfaceKind::Plane => (1.0, 0.0),
                            cadrum::SurfaceKind::Cylinder { radius } => (2.0, radius),
                            cadrum::SurfaceKind::Cone { radius, .. } => (3.0, radius),
                            cadrum::SurfaceKind::Sphere { radius } => (4.0, radius),
                            cadrum::SurfaceKind::Torus { major_radius, .. } => (5.0, major_radius),
                        };
                        (sf.axis_z, k, r)
                    }
                    None => (DVec3::ZERO, 0.0, 0.0),
                };
                out.extend([ctr.x, ctr.y, ctr.z, f.area(), axis.x, axis.y, axis.z, kind, radius]);
            }
        }
        Ok(out)
    });
    get!("o_volume", f64, |c, a, id: i32| Ok(a.shape(id)?.iter().map(|s| s.volume()).sum()));
    get!("o_area", f64, |c, a, id: i32| Ok(a.shape(id)?.iter().map(|s| s.area()).sum()));
    get!("o_count", i32, |c, a, id: i32| Ok(a.shape(id)?.len() as i32));
    get!("o_center", Vec<f64>, |c, a, id: i32| {
        let s = a.shape(id)?;
        let vol: f64 = s.iter().map(|x| x.volume()).sum();
        if s.is_empty() || vol == 0.0 {
            return Ok(vec![0.0; 3]);
        }
        let ctr = s.iter().fold(DVec3::ZERO, |acc, x| acc + x.center() * x.volume()) / vol;
        Ok(vec![ctr.x, ctr.y, ctr.z])
    });
    get!("o_bbox", Vec<f64>, |c, a, id: i32| {
        let s = a.shape(id)?;
        if s.is_empty() {
            return Ok(Vec::new());
        }
        let mut lo = DVec3::splat(f64::INFINITY);
        let mut hi = DVec3::splat(f64::NEG_INFINITY);
        for x in s {
            let [l, h] = x.bounding_box();
            lo = lo.min(l);
            hi = hi.max(h);
        }
        Ok(vec![lo.x, lo.y, lo.z, hi.x, hi.y, hi.z])
    });
    get!("o_contains", bool, |c, a, id: i32, x: f64, y: f64, z: f64| Ok(a.shape(id)?.iter().any(|s| s.contains(v3(x, y, z)))));

    // mesh quality: linear deflection (relative to the feature size unless `relative` is false), angular in degrees
    {
        let arena = root.clone();
        native!(ctx, "o_set_tessellation", move |linear: f64, angular_deg: f64, relative: bool| {
            arena.borrow_mut().tess = Tessellation { deflection_linear: linear, deflection_angular: angular_deg.to_radians(), relative_linear: relative };
        });
    }
    Ok(())
}

/// Runs `f` on each solid of a shape with the edges of `refs` that belong to it.
fn edge_op(
    a: &Arena,
    id: i32,
    refs: &[i32],
    f: impl Fn(&Solid, &[&Edge]) -> Result<Solid, String>,
) -> Result<Vec<Solid>, String> {
    let solids = a.shape(id)?;
    let mut base = 0usize;
    let mut out = Vec::with_capacity(solids.len());
    let total: usize = solids.iter().map(|s| s.iter_edge().count()).sum();
    if let Some(bad) = refs.iter().find(|&&r| r < 0 || r as usize >= total) {
        return Err(format!("edge {bad} does not belong to this shape (it has {total} edges); pick edges from shape.edges()"));
    }
    for s in solids {
        let edges: Vec<&Edge> = s.iter_edge().collect();
        let picked: Vec<&Edge> = refs
            .iter()
            .filter_map(|&r| (r as usize).checked_sub(base).and_then(|i| edges.get(i).copied()))
            .collect();
        out.push(if picked.is_empty() { s.clone() } else { f(s, &picked)? });
        base += edges.len();
    }
    Ok(out)
}

fn face_op(
    a: &Arena,
    id: i32,
    refs: &[i32],
    f: impl Fn(&Solid, &[&Face]) -> Result<Solid, String>,
) -> Result<Vec<Solid>, String> {
    let solids = a.shape(id)?;
    let mut base = 0usize;
    let mut out = Vec::with_capacity(solids.len());
    let total: usize = solids.iter().map(|s| s.iter_face().count()).sum();
    if let Some(bad) = refs.iter().find(|&&r| r < 0 || r as usize >= total) {
        return Err(format!("face {bad} does not belong to this shape (it has {total} faces); pick faces from shape.faces()"));
    }
    for s in solids {
        let faces: Vec<&Face> = s.iter_face().collect();
        let picked: Vec<&Face> = refs
            .iter()
            .filter_map(|&r| (r as usize).checked_sub(base).and_then(|i| faces.get(i).copied()))
            .collect();
        // a shell with no open face hollows the solid; an offset without faces grows all of it
        out.push(f(s, &picked)?);
        base += faces.len();
    }
    Ok(out)
}

const PRELUDE: &str = include_str!("occt_prelude.js");

#[cfg(test)]
mod tests {
    use super::*;

    fn run(src: &str) -> Result<Output, RenderFailure> {
        OcctJs.render(src)
    }

    #[test]
    fn a_box_meshes_to_a_watertight_solid() {
        let o = run("return Shape.box([2, 3, 4]);").unwrap();
        assert!((o.mesh.volume() - 24.0).abs() < 1e-6, "{}", o.mesh.volume());
        assert_eq!(o.mesh.verts.len(), 8);
        assert_eq!(o.mesh.tris.len(), 12);
    }

    #[test]
    fn cylinder_cut_from_a_box() {
        let o = run("return Shape.box([10, 10, 10], true).cut(Shape.cylinder(2, 20, [0, 0, 1]).translate([0, 0, -10]));").unwrap();
        let expect = 1000.0 - std::f64::consts::PI * 4.0 * 10.0;
        assert!((o.mesh.volume() - expect).abs() < 0.5, "{} vs {expect}", o.mesh.volume());
    }

    #[test]
    fn fillet_a_box_edges() {
        let o = run(
            "const b = Shape.box([10, 10, 10]);
             const vertical = b.edges().filter((e) => Math.abs(e.start[2] - e.end[2]) > 5);
             return b.fillet(1, vertical);",
        )
        .unwrap();
        // four rounded corners lose (1 - pi/4) * r^2 * h each
        let expect = 1000.0 - 4.0 * (1.0 - std::f64::consts::FRAC_PI_4) * 10.0;
        assert!((o.mesh.volume() - expect).abs() < 0.5, "{} vs {expect}", o.mesh.volume());
    }

    #[test]
    fn extrude_and_revolve_profiles() {
        let o = run("return Shape.extrude(Wire.polygon([[0, 0, 0], [4, 0, 0], [4, 3, 0], [0, 3, 0]]), [0, 0, 2]);").unwrap();
        assert!((o.mesh.volume() - 24.0).abs() < 1e-6);
        // a ring: a circle of radius 1 at x = 5, turned about the Z axis
        let t = run("return Shape.revolve(Wire.circle(1, [0, 1, 0]).translate([5, 0, 0]), [0, 0, 0], [0, 0, 1], 360);").unwrap();
        let expect = 2.0 * std::f64::consts::PI.powi(2) * 5.0;
        assert!((t.mesh.volume() - expect).abs() < 0.5, "{} vs {expect}", t.mesh.volume());
    }

    #[test]
    fn text_is_extruded_with_holes() {
        let o = run("return Shape.text('O', 3, { size: 10 });").unwrap();
        let (lo, hi) = o.mesh.bbox().unwrap();
        assert!((hi[2] - lo[2] - 3.0).abs() < 1e-6, "{lo:?} {hi:?}");
        // a ring, not a disc: the volume is well under that of the outline's box times the depth
        assert!(o.mesh.volume() < 0.6 * (hi[0] - lo[0]) * (hi[1] - lo[1]) * 3.0, "{}", o.mesh.volume());
    }

    #[test]
    fn replicad_style_sketch_and_finders() {
        // a 20 x 10 plate, 4 high, with its vertical edges rounded
        let o = run(
            "const plate = drawRectangle(20, 10).sketchOnPlane('XY').extrude(4);
             return plate.fillet(1.5, (e) => e.inDirection('Z'));",
        )
        .unwrap();
        let expect = 20.0 * 10.0 * 4.0 - 4.0 * (1.0 - std::f64::consts::FRAC_PI_4) * 1.5 * 1.5 * 4.0;
        assert!((o.mesh.volume() - expect).abs() < 0.6, "{} vs {expect}", o.mesh.volume());
    }

    #[test]
    fn replicad_style_draw_and_revolve() {
        // a washer: the L-shaped half profile in the XZ plane turned about Z
        let o = run(
            "const profile = draw([5, 0]).hLine(3).vLine(2).hLine(-3).close();
             return profile.sketchOnPlane('XZ').revolve([0, 1]);",
        )
        .unwrap();
        let expect = std::f64::consts::PI * (8.0 * 8.0 - 5.0 * 5.0) * 2.0;
        assert!((o.mesh.volume() - expect).abs() < 0.8, "{} vs {expect}", o.mesh.volume());
    }

    #[test]
    fn replicad_style_primitives_and_shell() {
        let o = run(
            "const cyl = makeCylinder(3, 10, [0, 0, 0], [1, 0, 0]);
             return cyl.cut(makeSphere(1).translate(5, 0, 0)).translateZ(2).rotate(0);",
        )
        .unwrap();
        let (lo, hi) = o.mesh.bbox().unwrap();
        assert!((hi[0] - lo[0] - 10.0).abs() < 1e-6 && (lo[2] - -1.0).abs() < 1e-6, "{lo:?} {hi:?}");
        let h = run("return makeBaseBox(10, 10, 10).shell({ thickness: 1, filter: (f) => f.inPlane('XY', 10) });").unwrap();
        assert!((h.mesh.volume() - (1000.0 - 8.0 * 8.0 * 9.0)).abs() < 1.0, "{}", h.mesh.volume());
    }

    #[test]
    fn errors_are_reported_with_the_line() {
        let e = run("const a = 1;\nreturn Shape.sphere(-1);").err().unwrap();
        assert_eq!(e.line, Some(2), "{e:?}");
        assert!(e.message.contains("radius"), "{}", e.message);
    }

    #[test]
    fn joins_with_other_engines() {
        let r = crate::render::render_plain_files(vec![
            crate::engine::SourceFile { name: "a.occt.js".into(), text: "return Shape.box([2, 2, 2]);".into() },
            crate::engine::SourceFile { name: "b.manifold.js".into(), text: "return Manifold.cube([2, 2, 2]).translate([5, 0, 0]);".into() },
        ])
        .unwrap();
        assert!((r.mesh.volume() - 16.0).abs() < 1e-6, "{}", r.mesh.volume());
    }
}
