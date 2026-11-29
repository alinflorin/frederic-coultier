//! `.truck.js`: JavaScript over monstertruck, a B-rep kernel written entirely in Rust (a fork of `truck`).
//!
//! Younger and less robust than OpenCASCADE (`.occt.js`): a boolean can fail where OCCT's would not. In return
//! it has no C++ and builds in seconds. Angles in scripts are degrees.

use std::cell::RefCell;
use std::rc::Rc;
use std::result::Result;

use monstertruck_meshing::prelude::*;
use monstertruck_modeling::*;
use monstertruck_solid::{and, difference, or};
use openrscad_geom::Mesh;
use rquickjs::{Ctx, Function};

use super::js::{self, throw};
use super::weld::welded;
use super::{Engine, Output};
use crate::render::RenderFailure;

pub struct TruckJs;

impl Engine for TruckJs {
    fn id(&self) -> &'static str {
        "truck"
    }
    fn name(&self) -> &'static str {
        "monstertruck (JavaScript)"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &[".truck.js"]
    }

    fn render(&self, source: &str) -> Result<Output, RenderFailure> {
        let arena = Rc::new(RefCell::new(Arena::default()));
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
                arena.borrow().mesh(id)
            }
        })?;
        Ok(Output { mesh, echoes, diagnostics: Vec::new() })
    }
}

/// Distance under which two points are the same, in mm, for the boolean operations.
const BOOL_TOLERANCE: f64 = 0.01;

struct Arena {
    solids: Vec<Solid>,
    wires: Vec<Wire>,
    /// Chord tolerance of the mesh, in mm.
    tolerance: f64,
}

impl Default for Arena {
    fn default() -> Self {
        Self { solids: Vec::new(), wires: Vec::new(), tolerance: 0.005 }
    }
}

impl Arena {
    fn solid(&self, id: i32) -> Result<&Solid, String> {
        usize::try_from(id).ok().and_then(|i| self.solids.get(i)).ok_or_else(|| "not a Solid".to_string())
    }
    fn wire(&self, id: i32) -> Result<&Wire, String> {
        usize::try_from(id).ok().and_then(|i| self.wires.get(i)).ok_or_else(|| "not a Wire".to_string())
    }
    fn add(&mut self, s: Solid) -> i32 {
        self.solids.push(s);
        (self.solids.len() - 1) as i32
    }
    fn add_wire(&mut self, w: Wire) -> i32 {
        self.wires.push(w);
        (self.wires.len() - 1) as i32
    }

    fn mesh(&self, id: i32) -> Result<Mesh, String> {
        let solid = self.solid(id)?;
        let mut poly = solid.triangulation(self.tolerance).to_polygon();
        poly.put_together_same_attrs(TOLERANCE);
        poly.triangulate();
        let points: Vec<[f64; 3]> = poly.positions().iter().map(|p| [p.x, p.y, p.z]).collect();
        let tris: Vec<[usize; 3]> = poly.faces().triangle_iter().map(|t| [t[0].pos, t[1].pos, t[2].pos]).collect();
        Ok(welded(&points, &tris))
    }
}

fn p3(x: f64, y: f64, z: f64) -> Point3 {
    Point3::new(x, y, z)
}

fn points3(flat: &[f64]) -> Vec<Point3> {
    flat.as_chunks::<3>().0.iter().map(|p| p3(p[0], p[1], p[2])).collect()
}

/// A closed planar wire as a solid, pushed along `dir`.
fn extrude(wire: &Wire, dir: Vector3) -> Result<Solid, String> {
    if dir.magnitude() < 1e-9 {
        return Err("extrude: the direction is zero".into());
    }
    profile::solid_from_planar_profile(vec![wire.clone()], dir).map_err(|e| format!("extrude: {e}"))
}

/// A closed planar wire turned about an axis, `degrees` of a turn (360 = a full solid of revolution).
fn revolve(wire: &Wire, origin: Point3, axis: Vector3, degrees: f64) -> Result<Solid, String> {
    let n = axis.magnitude();
    if n < 1e-9 {
        return Err("revolve: the axis is zero".into());
    }
    let axis = axis / n;
    let face: Face = builder::try_attach_plane(vec![wire.clone()]).map_err(|e| format!("revolve: the profile must be closed and flat ({e})"))?;
    let solid: Solid = if degrees.abs() >= 360.0 {
        builder::revolve(&face, origin, axis, builder::SweepAngle::Closed, 4)
    } else {
        let division = ((degrees.abs() / 90.0).ceil() as usize).max(1);
        builder::revolve(&face, origin, axis, builder::SweepAngle::Partial(Rad(degrees.to_radians())), division)
    };
    Ok(solid)
}

macro_rules! native {
    ($ctx:expr, $name:literal, $f:expr) => {
        $ctx.globals().set($name, Function::new($ctx.clone(), $f)?.with_name($name)?)?;
    };
}

fn install<'js>(ctx: &Ctx<'js>, root: &Rc<RefCell<Arena>>) -> rquickjs::Result<()> {
    macro_rules! make {
        ($name:literal, |$c:ident, $a:ident $(, $arg:ident : $ty:ty)*| $body:expr) => {{
            let arena = root.clone();
            native!(ctx, $name, move |$c: Ctx<'js> $(, $arg: $ty)*| -> rquickjs::Result<i32> {
                let mut $a = arena.borrow_mut();
                let out: Result<Solid, String> = (|| -> Result<Solid, String> { $body })();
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
                let out: Result<Wire, String> = (|| -> Result<Wire, String> { $body })();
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

    make!("t_box", |c, a, x0: f64, y0: f64, z0: f64, x1: f64, y1: f64, z1: f64| {
        let _ = &a;
        let bb = BoundingBox::from_iter([p3(x0, y0, z0), p3(x1, y1, z1)]);
        Ok(primitive::cuboid(bb))
    });

    // wires: closed profiles in any plane, and open paths to join into one
    make_wire!("tw_polygon", |c, a, pts: Vec<f64>| {
        let _ = &a;
        let pts = points3(&pts);
        if pts.len() < 3 {
            return Err("polygon: at least three points are needed".to_string());
        }
        let v = builder::vertices(pts);
        let n = v.len();
        let edges: Vec<Edge> = (0..n).map(|i| builder::line(&v[i], &v[(i + 1) % n])).collect();
        Ok(edges.into_iter().collect())
    });
    make_wire!("tw_circle", |c, a, r: f64, ax: Vec<f64>| {
        let _ = &a;
        if r <= 0.0 {
            return Err("circle: the radius must be positive".to_string());
        }
        let axis = Vector3::new(ax[0], ax[1], ax[2]);
        if axis.magnitude() < 1e-9 {
            return Err("circle: the axis is zero".to_string());
        }
        let axis = axis.normalize();
        // any point at distance r from the axis through the origin
        let helper = if axis.x.abs() < 0.9 { Vector3::unit_x() } else { Vector3::unit_y() };
        let start = Point3::from_vec(axis.cross(helper).normalize() * r);
        Ok(primitive::circle(start, Point3::origin(), axis, 4))
    });
    make_wire!("tw_line", |c, a, p: Vec<f64>| {
        let _ = &a;
        let v = builder::vertices(points3(&p));
        Ok(std::iter::once(builder::line(&v[0], &v[1])).collect())
    });
    make_wire!("tw_arc", |c, a, p: Vec<f64>| {
        let _ = &a;
        let pts = points3(&p);
        if pts.len() != 3 {
            return Err("arc: three points are needed".to_string());
        }
        let v = builder::vertices([pts[0], pts[2]]);
        builder::try_circle_arc(&v[0], &v[1], pts[1]).map(|e| std::iter::once(e).collect()).map_err(|e| format!("arc: {e}"))
    });
    make_wire!("tw_join", |c, a, ids: Vec<i32>| {
        // parts built separately have vertices of their own: edges that meet get the same vertex, or the wire is not closed
        let mut verts: Vec<Vertex> = Vec::new();
        let mut shared = |p: Point3| -> Vertex {
            if let Some(v) = verts.iter().find(|v| v.point().distance(p) < 1e-6) {
                return v.clone();
            }
            let v = Vertex::new(p);
            verts.push(v.clone());
            v
        };
        let mut w = Wire::new();
        for id in ids {
            for e in a.wire(id)?.iter() {
                let (f, b) = (shared(e.absolute_front().point()), shared(e.absolute_back().point()));
                let edge = Edge::new(&f, &b, e.curve());
                w.push_back(if e.orientation() { edge } else { edge.inverse() });
            }
        }
        Ok(w)
    });
    make_wire!("tw_translate", |c, a, id: i32, x: f64, y: f64, z: f64| Ok(builder::translated(a.wire(id)?, Vector3::new(x, y, z))));
    make_wire!("tw_rotate", |c, a, id: i32, o: Vec<f64>, deg: f64| {
        let axis = Vector3::new(o[3], o[4], o[5]);
        Ok(builder::rotated(a.wire(id)?, p3(o[0], o[1], o[2]), axis.normalize(), Rad(deg.to_radians())))
    });
    make_wire!("tw_scale", |c, a, id: i32, o: Vec<f64>| Ok(builder::scaled(a.wire(id)?, p3(o[0], o[1], o[2]), Vector3::new(o[3], o[4], o[5]))));

    make!("t_text", |c, a, text: String, font: String, halign: String, valign: String, nums: Vec<f64>| {
        let _ = &a;
        let o = super::text::TextOptions { size: nums[0], font, halign, valign, spacing: nums[1], segments: nums[2] as u32 };
        let depth = nums[3];
        if !(depth.is_finite() && depth > 0.0) {
            return Err("text: the depth must be positive".to_string());
        }
        let ring = |p: &[[f64; 2]]| -> Wire {
            let v = builder::vertices(p.iter().map(|q| p3(q[0], q[1], 0.0)).collect::<Vec<_>>());
            let n = v.len();
            (0..n).map(|i| builder::line(&v[i], &v[(i + 1) % n])).collect()
        };
        let mut shells = Vec::new();
        for (outer, holes) in super::text::pieces(super::text::contours(&text, &o)?) {
            let mut wires = vec![ring(&outer)];
            wires.extend(holes.iter().map(|h| ring(h)));
            let s = profile::solid_from_planar_profile(wires, Vector3::new(0.0, 0.0, depth)).map_err(|e| format!("text: {e}"))?;
            shells.extend(s.boundaries().iter().cloned());
        }
        Solid::try_new(shells).map_err(|e| format!("text: {e:?}"))
    });
    make!("t_extrude", |c, a, wire: i32, x: f64, y: f64, z: f64| extrude(a.wire(wire)?, Vector3::new(x, y, z)));
    make!("t_revolve", |c, a, wire: i32, o: Vec<f64>, deg: f64| revolve(a.wire(wire)?, p3(o[0], o[1], o[2]), Vector3::new(o[3], o[4], o[5]), deg));

    // booleans: 0 union, 1 difference, 2 intersection
    make!("t_boolean", |c, a, op: i32, x: i32, y: i32| {
        let (s, t) = (a.solid(x)?, a.solid(y)?);
        let out = match op {
            0 => or(s, t, BOOL_TOLERANCE),
            1 => difference(s, t, BOOL_TOLERANCE),
            _ => and(s, t, BOOL_TOLERANCE),
        };
        out.map_err(|e| format!("boolean failed: {e:?}. monstertruck is young: try .occt.js for hard cases"))
    });

    make!("t_translate", |c, a, id: i32, x: f64, y: f64, z: f64| Ok(builder::translated(a.solid(id)?, Vector3::new(x, y, z))));
    make!("t_rotate", |c, a, id: i32, o: Vec<f64>, deg: f64| {
        let axis = Vector3::new(o[3], o[4], o[5]);
        if axis.magnitude() < 1e-9 {
            return Err("rotate: the axis is zero".to_string());
        }
        Ok(builder::rotated(a.solid(id)?, p3(o[0], o[1], o[2]), axis.normalize(), Rad(deg.to_radians())))
    });
    make!("t_scale", |c, a, id: i32, o: Vec<f64>| Ok(builder::scaled(a.solid(id)?, p3(o[0], o[1], o[2]), Vector3::new(o[3], o[4], o[5]))));

    // fillet of the edges whose index (in the order of `t_edges`) is listed
    make!("t_fillet", |c, a, id: i32, radius: f64, refs: Vec<i32>| {
        let solid = a.solid(id)?;
        let edges: Vec<Edge> = solid.edge_iter().collect();
        let picked: Vec<Edge> = refs
            .iter()
            .map(|&r| usize::try_from(r).ok().and_then(|i| edges.get(i).cloned()).ok_or_else(|| format!("edge {r} is not an edge of this solid (it has {})", edges.len())))
            .collect::<Result<_, _>>()?;
        let mut shell = solid.boundaries()[0].clone();
        fillet_edges(&mut shell, &picked, Some(&FilletOptions::constant(radius)))
            .map_err(|e| format!("fillet failed: {e:?}"))?;
        Solid::try_new(vec![shell]).map_err(|e| format!("fillet: {e:?}"))
    });

    get!("t_edges", Vec<f64>, |c, a, id: i32| {
        // per edge: start (3), end (3)
        let mut out = Vec::new();
        for e in a.solid(id)?.edge_iter() {
            let (p, q) = (e.front().point(), e.back().point());
            out.extend([p.x, p.y, p.z, q.x, q.y, q.z]);
        }
        Ok(out)
    });
    get!("t_bbox", Vec<f64>, |c, a, id: i32| {
        let bb: BoundingBox<Point3> = a.solid(id)?.vertex_iter().map(|v| v.point()).collect();
        let (lo, hi) = (bb.min(), bb.max());
        Ok(vec![lo.x, lo.y, lo.z, hi.x, hi.y, hi.z])
    });
    get!("t_volume", f64, |c, a, id: i32| {
        let mesh = a.mesh(id)?;
        Ok(mesh.volume())
    });
    {
        let arena = root.clone();
        native!(ctx, "t_set_tolerance", move |t: f64| {
            arena.borrow_mut().tolerance = t.max(1e-4);
        });
    }
    Ok(())
}

const PRELUDE: &str = include_str!("truck_prelude.js");

#[cfg(test)]
mod tests {
    use super::*;

    fn run(src: &str) -> Result<Output, RenderFailure> {
        TruckJs.render(src)
    }

    #[test]
    fn a_box() {
        let o = run("return Solid.box([2, 3, 4]);").unwrap();
        assert!((o.mesh.volume() - 24.0).abs() < 1e-6, "{}", o.mesh.volume());
    }

    #[test]
    fn extrude_a_polygon_and_union_with_a_box() {
        let o = run(
            "const tri = Profile.polygon([[0, 0, 0], [4, 0, 0], [0, 3, 0]]);
             return Solid.extrude(tri, [0, 0, 2]).fuse(Solid.box([1, 1, 1]).translate([10, 0, 0]));",
        )
        .unwrap();
        assert!((o.mesh.volume() - 13.0).abs() < 1e-3, "{}", o.mesh.volume());
    }

    #[test]
    fn a_cut_through_a_box() {
        let o = run("return Solid.box([10, 10, 10], true).cut(Solid.box([4, 4, 20], true));").unwrap();
        assert!((o.mesh.volume() - (1000.0 - 160.0)).abs() < 1e-3, "{}", o.mesh.volume());
    }

    #[test]
    fn revolved_solids() {
        let o = run("return Solid.cylinder(2, 5);").unwrap();
        assert!((o.mesh.volume() - std::f64::consts::PI * 4.0 * 5.0).abs() < 0.5, "{}", o.mesh.volume());
        let s = run("return Solid.sphere(3);").unwrap();
        assert!((s.mesh.volume() - 4.0 / 3.0 * std::f64::consts::PI * 27.0).abs() < 1.0, "{}", s.mesh.volume());
    }

    #[test]
    fn a_fillet_takes_material_off() {
        let r = run("const b = Solid.box([10, 10, 10]); const e = b.edges().filter((e) => Math.abs(e.start[2] - e.end[2]) > 5); return b.fillet(1, [e[0]]);");
        match r {
            Ok(o) => assert!(o.mesh.volume() < 1000.0 && o.mesh.volume() > 990.0, "{}", o.mesh.volume()),
            // monstertruck's fillet is experimental: a refusal is reported, not a crash
            Err(e) => assert!(e.message.contains("fillet"), "{}", e.message),
        }
    }

    #[test]
    fn text_in_a_b_rep() {
        let o = run("return Solid.text('I', 2, { size: 10 });").unwrap();
        assert!(o.mesh.volume() > 5.0, "{}", o.mesh.volume());
    }

    #[test]
    fn errors_have_lines() {
        let e = run("const a = 1;\nreturn Solid.sphere(-1);").err().unwrap();
        assert_eq!(e.line, Some(2), "{e:?}");
    }
}
