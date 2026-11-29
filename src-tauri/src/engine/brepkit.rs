//! `.brepkit.js`: JavaScript over brepkit, a B-rep kernel in Rust.
//!
//! **License:** brepkit is AGPL-3.0-only. This engine is compiled only with `--features brepkit`; a build
//! that includes it is subject to the AGPL (or needs brepkit's commercial licence). Angles are degrees.

use std::cell::RefCell;
use std::rc::Rc;
use std::result::Result;

use brepkit_math::mat::Mat4;
use brepkit_math::vec::{Point3, Vec3};
use brepkit_operations::boolean::{BooleanOp, boolean};
use brepkit_operations::copy::copy_and_transform_solid;
use brepkit_operations::extrude::extrude;
use brepkit_operations::primitives::{make_box, make_cone, make_cylinder, make_sphere, make_torus};
use brepkit_operations::revolve::revolve;
use brepkit_operations::tessellate::tessellate_solid;
use brepkit_topology::Topology;
use brepkit_topology::builder::{make_circle_face, make_planar_face};
use brepkit_topology::face::FaceId;
use brepkit_topology::solid::SolidId;
use openrscad_geom::Mesh;
use rquickjs::{Ctx, Function};

use super::js::{self, throw};
use super::weld::welded;
use super::{Engine, Output};
use crate::render::RenderFailure;

pub struct BrepkitJs;

impl Engine for BrepkitJs {
    fn id(&self) -> &'static str {
        "brepkit"
    }
    fn name(&self) -> &'static str {
        "brepkit (JavaScript)"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &[".brepkit.js"]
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
                        .unwrap_or_else(|| "the script did not return a solid".into()),
                    e => e.to_string(),
                })?;
                arena.borrow().mesh(id)
            }
        })?;
        Ok(Output { mesh, echoes, diagnostics: Vec::new() })
    }
}

/// Points of a circle or sphere, per full turn.
const SEGMENTS: usize = 64;
const TOLERANCE: f64 = 1e-7;

struct Arena {
    topo: Topology,
    solids: Vec<SolidId>,
    faces: Vec<FaceId>,
    /// Chord tolerance of the mesh, in mm.
    deflection: f64,
}

impl Default for Arena {
    fn default() -> Self {
        Self { topo: Topology::new(), solids: Vec::new(), faces: Vec::new(), deflection: 0.005 }
    }
}

impl Arena {
    fn solid(&self, id: i32) -> Result<SolidId, String> {
        usize::try_from(id).ok().and_then(|i| self.solids.get(i).copied()).ok_or_else(|| "not a Solid".to_string())
    }
    fn face(&self, id: i32) -> Result<FaceId, String> {
        usize::try_from(id).ok().and_then(|i| self.faces.get(i).copied()).ok_or_else(|| "not a Profile".to_string())
    }
    fn add(&mut self, s: SolidId) -> i32 {
        self.solids.push(s);
        (self.solids.len() - 1) as i32
    }
    fn add_face(&mut self, f: FaceId) -> i32 {
        self.faces.push(f);
        (self.faces.len() - 1) as i32
    }
    fn mesh(&self, id: i32) -> Result<Mesh, String> {
        let m = tessellate_solid(&self.topo, self.solid(id)?, self.deflection).map_err(|e| format!("could not mesh the solid: {e}"))?;
        let points: Vec<[f64; 3]> = m.positions.iter().map(|p| [p.x(), p.y(), p.z()]).collect();
        let tris: Vec<[usize; 3]> = m.indices.as_chunks::<3>().0.iter().map(|t| [t[0] as usize, t[1] as usize, t[2] as usize]).collect();
        Ok(welded(&points, &tris))
    }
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
                let out: Result<SolidId, String> = (|| -> Result<SolidId, String> { $body })();
                let out = out.map_err(|e| throw(&$c, e))?;
                Ok($a.add(out))
            });
        }};
    }
    macro_rules! make_face {
        ($name:literal, |$c:ident, $a:ident $(, $arg:ident : $ty:ty)*| $body:expr) => {{
            let arena = root.clone();
            native!(ctx, $name, move |$c: Ctx<'js> $(, $arg: $ty)*| -> rquickjs::Result<i32> {
                let mut $a = arena.borrow_mut();
                let out: Result<FaceId, String> = (|| -> Result<FaceId, String> { $body })();
                let out = out.map_err(|e| throw(&$c, e))?;
                Ok($a.add_face(out))
            });
        }};
    }

    make!("k_box", |c, a, x: f64, y: f64, z: f64| make_box(&mut a.topo, x, y, z).map_err(|e| e.to_string()));
    make!("k_cylinder", |c, a, r: f64, h: f64| make_cylinder(&mut a.topo, r, h).map_err(|e| e.to_string()));
    make!("k_cone", |c, a, r1: f64, r2: f64, h: f64| make_cone(&mut a.topo, r1, r2, h).map_err(|e| e.to_string()));
    make!("k_sphere", |c, a, r: f64| make_sphere(&mut a.topo, r, SEGMENTS).map_err(|e| e.to_string()));
    make!("k_torus", |c, a, r1: f64, r2: f64| make_torus(&mut a.topo, r1, r2, SEGMENTS).map_err(|e| e.to_string()));

    make_face!("kp_polygon", |c, a, pts: Vec<f64>| {
        let pts: Vec<Point3> = pts.as_chunks::<3>().0.iter().map(|p| Point3::new(p[0], p[1], p[2])).collect();
        make_planar_face(&mut a.topo, &pts, TOLERANCE).map_err(|e| format!("profile: {e}"))
    });
    make_face!("kp_circle", |c, a, r: f64| make_circle_face(&mut a.topo, r, SEGMENTS, TOLERANCE).map_err(|e| format!("profile: {e}")));

    make!("k_extrude", |c, a, face: i32, x: f64, y: f64, z: f64| {
        let dir = Vec3::new(x, y, z);
        let len = (x * x + y * y + z * z).sqrt();
        let f = a.face(face)?;
        extrude(&mut a.topo, f, dir, len).map_err(|e| format!("extrude: {e}"))
    });
    make!("k_revolve", |c, a, face: i32, o: Vec<f64>, deg: f64| {
        let f = a.face(face)?;
        revolve(&mut a.topo, f, Point3::new(o[0], o[1], o[2]), Vec3::new(o[3], o[4], o[5]), deg.to_radians()).map_err(|e| format!("revolve: {e}"))
    });

    make!("k_boolean", |c, a, op: i32, x: i32, y: i32| {
        let (s, t) = (a.solid(x)?, a.solid(y)?);
        let op = match op {
            0 => BooleanOp::Fuse,
            1 => BooleanOp::Cut,
            _ => BooleanOp::Intersect,
        };
        boolean(&mut a.topo, op, s, t).map_err(|e| format!("boolean failed: {e}"))
    });

    {
        // a transform builds a moved copy: the original stays as it was
        let arena = root.clone();
        native!(ctx, "k_transform", move |c: Ctx<'js>, id: i32, m: Vec<f64>| -> rquickjs::Result<i32> {
            let mut a = arena.borrow_mut();
            let s = a.solid(id).map_err(|e| throw(&c, e))?;
            if m.len() != 16 {
                return Err(throw(&c, "transform: a 4x4 matrix is needed"));
            }
            let moved = copy_and_transform_solid(&mut a.topo, s, &mat_from(&m)).map_err(|e| throw(&c, format!("transform: {e}")))?;
            Ok(a.add(moved))
        });
        let arena = root.clone();
        native!(ctx, "k_set_deflection", move |d: f64| {
            arena.borrow_mut().deflection = d.max(1e-4);
        });
    }
    Ok(())
}

/// A row-major 4x4 from 16 numbers.
fn mat_from(m: &[f64]) -> Mat4 {
    Mat4([
        [m[0], m[1], m[2], m[3]],
        [m[4], m[5], m[6], m[7]],
        [m[8], m[9], m[10], m[11]],
        [m[12], m[13], m[14], m[15]],
    ])
}

const PRELUDE: &str = include_str!("brepkit_prelude.js");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_and_a_cut() {
        let o = BrepkitJs.render("return Solid.box([10, 10, 10]).cut(Solid.cylinder(2, 10).translate([5, 5, 0]));").unwrap();
        let expect = 1000.0 - std::f64::consts::PI * 4.0 * 10.0;
        assert!((o.mesh.volume() - expect).abs() < 2.0, "{}", o.mesh.volume());
    }
}
