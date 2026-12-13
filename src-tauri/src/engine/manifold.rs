//! `.manifold.js`: JavaScript over the native Manifold mesh kernel, with the API of the
//! `manifold-3d` npm package (`Manifold`, `CrossSection`), so scripts written for it run as they are.
//!
//! The solids live in an arena on the Rust side; the JS classes of the prelude hold their index.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use manifold_csg::{CrossSection, JoinType, Manifold};
use openrscad_geom::Mesh;
use rquickjs::{Ctx, Function};

use super::js::{self, throw};
use super::{Engine, Output};
use crate::render::RenderFailure;

pub struct ManifoldJs;

impl Engine for ManifoldJs {
    fn id(&self) -> &'static str {
        "manifold"
    }
    fn name(&self) -> &'static str {
        "Manifold (JavaScript)"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &[".manifold.js"]
    }

    fn render(&self, source: &str) -> Result<Output, RenderFailure> {
        let arena = Rc::new(RefCell::new(Arena::default()));
        let a = arena.clone();
        let result = js::run(
            source,
            PRELUDE,
            move |ctx| install(ctx, &a),
            {
                let arena = arena.clone();
                move |ctx, value| {
                    let finish: Function = ctx.globals().get("__finish").map_err(|e| e.to_string())?;
                    let id: i32 = finish
                        .call((value,))
                        .map_err(|e| match e {
                            rquickjs::Error::Exception => ctx
                                .catch()
                                .as_exception()
                                .and_then(|x| x.message())
                                .unwrap_or_else(|| "the script did not return a solid".into()),
                            e => e.to_string(),
                        })?;
                    let arena = arena.borrow();
                    let solid = arena.solid(id).map_err(|e| e.to_string())?;
                    Ok(to_mesh(solid))
                }
            },
        );
        manifold_csg::reset_to_circular_defaults();
        let (mesh, echoes) = result?;
        Ok(Output { mesh, echoes, diagnostics: Vec::new() })
    }
}

#[derive(Default)]
struct Arena {
    solids: Vec<Manifold>,
    sections: Vec<CrossSection>,
}

impl Arena {
    fn solid(&self, id: i32) -> Result<&Manifold, String> {
        usize::try_from(id)
            .ok()
            .and_then(|i| self.solids.get(i))
            .ok_or_else(|| "not a Manifold".to_string())
    }
    fn section(&self, id: i32) -> Result<&CrossSection, String> {
        usize::try_from(id)
            .ok()
            .and_then(|i| self.sections.get(i))
            .ok_or_else(|| "not a CrossSection".to_string())
    }
    fn add(&mut self, m: Manifold) -> i32 {
        self.solids.push(m);
        (self.solids.len() - 1) as i32
    }
    fn add_section(&mut self, c: CrossSection) -> i32 {
        self.sections.push(c);
        (self.sections.len() - 1) as i32
    }
}

fn to_mesh(m: &Manifold) -> Mesh {
    let (props, n, tris) = m.to_mesh_f64();
    let verts = if n >= 3 {
        props.chunks(n).map(|p| [p[0], p[1], p[2]]).collect()
    } else {
        Vec::new()
    };
    let tris = tris.chunks(3).map(|t| [t[0] as u32, t[1] as u32, t[2] as u32]).collect();
    Mesh { verts, tris }
}

/// Imported files already turned into solids. Parsing and checking a big mesh is most of what a script that imports one
/// costs, and it would be paid again on every edit; the solid is a cheap shared handle. The file's own `Arc` is held
/// with it, so the address that identifies it cannot be reused for other bytes while it is here.
fn imported_solid(bytes: &Arc<Vec<u8>>) -> Result<Manifold, String> {
    static SOLIDS: Mutex<Vec<(Arc<Vec<u8>>, Manifold)>> = Mutex::new(Vec::new());
    const KEEP: usize = 6;
    {
        let list = SOLIDS.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((_, solid)) = list.iter().find(|(held, _)| Arc::ptr_eq(held, bytes)) {
            return Ok(solid.clone());
        }
    }
    let solid = from_mesh(&Mesh::from_stl(bytes))?;
    let mut list = SOLIDS.lock().unwrap_or_else(|p| p.into_inner());
    if list.len() >= KEEP {
        list.remove(0);
    }
    list.push((bytes.clone(), solid.clone()));
    Ok(solid)
}

fn from_mesh(mesh: &Mesh) -> Result<Manifold, String> {
    let props: Vec<f64> = mesh.verts.iter().flatten().copied().collect();
    let tris: Vec<u64> = mesh.tris.iter().flatten().map(|&i| u64::from(i)).collect();
    Manifold::from_mesh_f64(&props, 3, &tris).map_err(|e| e.to_string())
}

fn points2(flat: &[f64]) -> Vec<[f64; 2]> {
    flat.as_chunks::<2>().0.iter().map(|p| [p[0], p[1]]).collect()
}

macro_rules! native {
    ($ctx:expr, $name:literal, $f:expr) => {
        $ctx.globals().set($name, Function::new($ctx.clone(), $f)?.with_name($name)?)?;
    };
}

fn install<'js>(ctx: &Ctx<'js>, root: &Rc<RefCell<Arena>>) -> rquickjs::Result<()> {
    // a closure per function, each with its own handle on the arena
    macro_rules! solid_fn {
        ($name:literal, |$a:ident $(, $arg:ident : $ty:ty)*| $body:expr) => {{
            let arena = root.clone();
            native!(ctx, $name, move |$($arg: $ty),*| -> i32 {
                let mut $a = arena.borrow_mut();
                $body
            });
        }};
    }
    // reads of one solid; `$ctx` is available to throw
    macro_rules! solid_get {
        ($name:literal, $ret:ty, |$m:ident $(, $arg:ident : $ty:ty)*| $body:expr) => {{
            let arena = root.clone();
            native!(ctx, $name, move |c: Ctx<'js>, id: i32 $(, $arg: $ty)*| -> rquickjs::Result<$ret> {
                let a = arena.borrow();
                let $m = a.solid(id).map_err(|e| throw(&c, e))?;
                Ok($body)
            });
        }};
    }
    // a solid made of one solid
    macro_rules! solid_map {
        ($name:literal, |$m:ident $(, $arg:ident : $ty:ty)*| $body:expr) => {{
            let arena = root.clone();
            native!(ctx, $name, move |c: Ctx<'js>, id: i32 $(, $arg: $ty)*| -> rquickjs::Result<i32> {
                let mut a = arena.borrow_mut();
                let out = {
                    let $m = a.solid(id).map_err(|e| throw(&c, e))?;
                    $body
                };
                Ok(a.add(out))
            });
        }};
    }
    macro_rules! section_map {
        ($name:literal, |$m:ident $(, $arg:ident : $ty:ty)*| $body:expr) => {{
            let arena = root.clone();
            native!(ctx, $name, move |c: Ctx<'js>, id: i32 $(, $arg: $ty)*| -> rquickjs::Result<i32> {
                let mut a = arena.borrow_mut();
                let out = {
                    let $m = a.section(id).map_err(|e| throw(&c, e))?;
                    $body
                };
                Ok(a.add_section(out))
            });
        }};
    }

    // --- solids
    solid_fn!("m_cube", |a, x: f64, y: f64, z: f64, center: bool| a.add(Manifold::cube(x, y, z, center)));
    solid_fn!("m_sphere", |a, r: f64, segs: i32| a.add(Manifold::sphere(r, segs)));
    solid_fn!("m_cylinder", |a, h: f64, r0: f64, r1: f64, segs: i32, center: bool| {
        a.add(Manifold::cylinder(h, r0, r1, segs, center))
    });
    solid_fn!("m_tetrahedron", |a| a.add(Manifold::tetrahedron()));
    solid_fn!("m_empty", |a| a.add(Manifold::empty()));

    // extrusions of a cross-section
    {
        let arena = root.clone();
        native!(ctx, "m_extrude", move |c: Ctx<'js>, sec: i32, h: f64, slices: i32, twist: f64, sx: f64, sy: f64| -> rquickjs::Result<i32> {
            let mut a = arena.borrow_mut();
            let out = Manifold::extrude_with_options(a.section(sec).map_err(|e| throw(&c, e))?, h, slices, twist, sx, sy);
            Ok(a.add(out))
        });
        let arena = root.clone();
        native!(ctx, "m_revolve", move |c: Ctx<'js>, sec: i32, segs: i32, deg: f64| -> rquickjs::Result<i32> {
            let mut a = arena.borrow_mut();
            let out = Manifold::revolve(a.section(sec).map_err(|e| throw(&c, e))?, segs, deg);
            Ok(a.add(out))
        });
    }

    // booleans
    {
        let arena = root.clone();
        native!(ctx, "m_boolean", move |c: Ctx<'js>, op: i32, a_id: i32, b_id: i32| -> rquickjs::Result<i32> {
            let mut a = arena.borrow_mut();
            let out = {
                let x = a.solid(a_id).map_err(|e| throw(&c, e))?;
                let y = a.solid(b_id).map_err(|e| throw(&c, e))?;
                match op {
                    0 => x.union(y),
                    1 => x.difference(y),
                    _ => x.intersection(y),
                }
            };
            Ok(a.add(out))
        });
        let arena = root.clone();
        native!(ctx, "m_batch", move |c: Ctx<'js>, op: i32, ids: Vec<i32>| -> rquickjs::Result<i32> {
            let mut a = arena.borrow_mut();
            let list = ids
                .iter()
                .map(|&i| a.solid(i).cloned())
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| throw(&c, e))?;
            let out = match op {
                0 => Manifold::batch_union(&list),
                1 => Manifold::batch_difference(&list),
                2 => list.iter().skip(1).fold(list.first().cloned().unwrap_or_else(Manifold::empty), |acc, m| acc.intersection(m)),
                3 => Manifold::compose(&list),
                _ => Manifold::batch_hull(&list),
            };
            Ok(a.add(out))
        });
        let arena = root.clone();
        native!(ctx, "m_hull_points", move |pts: Vec<f64>| -> i32 {
            let pts: Vec<[f64; 3]> = pts.as_chunks::<3>().0.iter().map(|p| [p[0], p[1], p[2]]).collect();
            arena.borrow_mut().add(Manifold::hull_pts(&pts))
        });
        let arena = root.clone();
        native!(ctx, "m_decompose", move |c: Ctx<'js>, id: i32| -> rquickjs::Result<Vec<i32>> {
            let mut a = arena.borrow_mut();
            let parts = a.solid(id).map_err(|e| throw(&c, e))?.decompose();
            Ok(parts.into_iter().map(|p| a.add(p)).collect())
        });
        let arena = root.clone();
        native!(ctx, "m_import", move |c: Ctx<'js>, name: String| -> rquickjs::Result<i32> {
            let bytes = crate::assets::get(&name)
                .ok_or_else(|| throw(&c, format!("importStl: no imported mesh named \"{name}\"")))?;
            let solid = imported_solid(&bytes)
                .map_err(|e| throw(&c, format!("importStl: \"{name}\" is not a closed manifold mesh ({e}). Repair it first.")))?;
            Ok(arena.borrow_mut().add(solid))
        });
    }

    // transforms and other solid-to-solid operations
    solid_map!("m_translate", |m, x: f64, y: f64, z: f64| m.translate(x, y, z));
    solid_map!("m_scale", |m, x: f64, y: f64, z: f64| m.scale(x, y, z));
    solid_map!("m_rotate", |m, x: f64, y: f64, z: f64| m.rotate(x, y, z));
    solid_map!("m_mirror", |m, x: f64, y: f64, z: f64| m.mirror([x, y, z]));
    solid_map!("m_transform", |m, mat: Vec<f64>| {
        // a 4x4 column-major matrix; the last row is dropped
        let mut t = [0.0; 12];
        for col in 0..4 {
            for row in 0..3 {
                t[col * 3 + row] = mat.get(col * 4 + row).copied().unwrap_or(0.0);
            }
        }
        m.transform(&t)
    });
    solid_map!("m_hull", |m| m.hull());
    solid_map!("m_refine", |m, n: i32| m.refine(n));
    solid_map!("m_simplify", |m, tol: f64| m.simplify(tol));
    solid_map!("m_trim_by_plane", |m, x: f64, y: f64, z: f64, off: f64| m.trim_by_plane([x, y, z], off));
    solid_map!("m_set_tolerance", |m, t: f64| m.set_tolerance(t));
    {
        let arena = root.clone();
        native!(ctx, "m_minkowski", move |c: Ctx<'js>, add: bool, a_id: i32, b_id: i32| -> rquickjs::Result<i32> {
            let mut a = arena.borrow_mut();
            let out = {
                let x = a.solid(a_id).map_err(|e| throw(&c, e))?;
                let y = a.solid(b_id).map_err(|e| throw(&c, e))?;
                if add { x.minkowski_sum(y) } else { x.minkowski_difference(y) }
            };
            Ok(a.add(out))
        });
        let arena = root.clone();
        native!(ctx, "m_project", move |c: Ctx<'js>, id: i32| -> rquickjs::Result<i32> {
            let mut a = arena.borrow_mut();
            let polys = a.solid(id).map_err(|e| throw(&c, e))?.project();
            Ok(a.add_section(CrossSection::from_polygons(&polys)))
        });
        let arena = root.clone();
        native!(ctx, "m_slice", move |c: Ctx<'js>, id: i32, z: f64| -> rquickjs::Result<i32> {
            let mut a = arena.borrow_mut();
            let s = a.solid(id).map_err(|e| throw(&c, e))?.slice_to_cross_section(z);
            Ok(a.add_section(s))
        });
    }

    // measurements
    solid_get!("m_volume", f64, |m| m.volume());
    solid_get!("m_surface_area", f64, |m| m.surface_area());
    solid_get!("m_is_empty", bool, |m| m.is_empty());
    solid_get!("m_num_vert", i32, |m| m.num_vert() as i32);
    solid_get!("m_num_tri", i32, |m| m.num_tri() as i32);
    solid_get!("m_num_edge", i32, |m| m.num_edge() as i32);
    solid_get!("m_genus", i32, |m| m.genus());
    solid_get!("m_bbox", Vec<f64>, |m| {
        m.bounding_box().map_or_else(Vec::new, |b| {
            let (lo, hi) = (b.min(), b.max());
            vec![lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]]
        })
    });
    {
        let arena = root.clone();
        native!(ctx, "m_min_gap", move |c: Ctx<'js>, a_id: i32, b_id: i32, len: f64| -> rquickjs::Result<f64> {
            let a = arena.borrow();
            let x = a.solid(a_id).map_err(|e| throw(&c, e))?;
            let y = a.solid(b_id).map_err(|e| throw(&c, e))?;
            Ok(x.min_gap(y, len))
        });
    }

    // --- cross-sections
    {
        let arena = root.clone();
        native!(ctx, "c_square", move |x: f64, y: f64, center: bool| -> i32 {
            arena.borrow_mut().add_section(CrossSection::square(x, y, center))
        });
        let arena = root.clone();
        native!(ctx, "c_circle", move |r: f64, segs: i32| -> i32 { arena.borrow_mut().add_section(CrossSection::circle(r, segs)) });
        let arena = root.clone();
        // contours as flat [x0, y0, x1, y1, ...] arrays; fill rule: 0 positive, 1 even-odd, 2 non-zero, 3 negative
        native!(ctx, "c_polygons", move |contours: Vec<Vec<f64>>, rule: i32| -> i32 {
            let polys: Vec<Vec<[f64; 2]>> = contours.iter().map(|c| points2(c)).collect();
            let rule = match rule {
                1 => manifold_csg::FillRule::EvenOdd,
                2 => manifold_csg::FillRule::NonZero,
                3 => manifold_csg::FillRule::Negative,
                _ => manifold_csg::FillRule::Positive,
            };
            arena.borrow_mut().add_section(CrossSection::from_polygons_with_fill_rule(&polys, rule))
        });
        let arena = root.clone();
        native!(ctx, "c_boolean", move |c: Ctx<'js>, op: i32, a_id: i32, b_id: i32| -> rquickjs::Result<i32> {
            let mut a = arena.borrow_mut();
            let out = {
                let x = a.section(a_id).map_err(|e| throw(&c, e))?;
                let y = a.section(b_id).map_err(|e| throw(&c, e))?;
                match op {
                    0 => x.union(y),
                    1 => x.difference(y),
                    _ => x.intersection(y),
                }
            };
            Ok(a.add_section(out))
        });
        let arena = root.clone();
        native!(ctx, "c_batch", move |c: Ctx<'js>, op: i32, ids: Vec<i32>| -> rquickjs::Result<i32> {
            let mut a = arena.borrow_mut();
            let list = ids
                .iter()
                .map(|&i| a.section(i).cloned())
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| throw(&c, e))?;
            let out = match op {
                0 => CrossSection::batch_union(&list),
                1 => list.iter().skip(1).fold(list.first().cloned().unwrap_or_default(), |acc, s| acc.difference(s)),
                2 => list.iter().skip(1).fold(list.first().cloned().unwrap_or_default(), |acc, s| acc.intersection(s)),
                3 => CrossSection::compose(&list),
                _ => CrossSection::batch_hull(&list),
            };
            Ok(a.add_section(out))
        });
        let arena = root.clone();
        native!(ctx, "c_decompose", move |c: Ctx<'js>, id: i32| -> rquickjs::Result<Vec<i32>> {
            let mut a = arena.borrow_mut();
            let parts = a.section(id).map_err(|e| throw(&c, e))?.decompose();
            Ok(parts.into_iter().map(|p| a.add_section(p)).collect())
        });
    }
    {
        let arena = root.clone();
        // the outlines of a string as one cross-section; `nums` = [size, spacing, segments]
        native!(ctx, "c_text", move |c: Ctx<'js>, text: String, font: String, halign: String, valign: String, nums: Vec<f64>| -> rquickjs::Result<i32> {
            let o = super::text::TextOptions { size: nums[0], font, halign, valign, spacing: nums[1], segments: nums[2] as u32 };
            let polys = super::text::contours(&text, &o).map_err(|e| throw(&c, e))?;
            Ok(arena.borrow_mut().add_section(CrossSection::from_polygons_with_fill_rule(&polys, manifold_csg::FillRule::EvenOdd)))
        });
    }
    section_map!("c_translate", |s, x: f64, y: f64| s.translate(x, y));
    section_map!("c_rotate", |s, deg: f64| s.rotate(deg));
    section_map!("c_scale", |s, x: f64, y: f64| s.scale(x, y));
    section_map!("c_mirror", |s, x: f64, y: f64| s.mirror(x, y));
    section_map!("c_hull", |s| s.hull());
    section_map!("c_simplify", |s, eps: f64| s.simplify(eps));
    section_map!("c_offset", |s, delta: f64, join: i32, miter: f64, segs: i32| {
        let join = match join {
            1 => JoinType::Square,
            2 => JoinType::Miter,
            _ => JoinType::Round,
        };
        s.offset(delta, join, miter, segs)
    });
    {
        let arena = root.clone();
        native!(ctx, "c_area", move |c: Ctx<'js>, id: i32| -> rquickjs::Result<f64> {
            Ok(arena.borrow().section(id).map_err(|e| throw(&c, e))?.area())
        });
        let arena = root.clone();
        native!(ctx, "c_is_empty", move |c: Ctx<'js>, id: i32| -> rquickjs::Result<bool> {
            Ok(arena.borrow().section(id).map_err(|e| throw(&c, e))?.is_empty())
        });
        let arena = root.clone();
        native!(ctx, "c_num_vert", move |c: Ctx<'js>, id: i32| -> rquickjs::Result<i32> {
            Ok(arena.borrow().section(id).map_err(|e| throw(&c, e))?.num_vert() as i32)
        });
        let arena = root.clone();
        native!(ctx, "c_bounds", move |c: Ctx<'js>, id: i32| -> rquickjs::Result<Vec<f64>> {
            let a = arena.borrow();
            let b = a.section(id).map_err(|e| throw(&c, e))?.bounds_rect2();
            Ok(vec![b.min_x, b.min_y, b.max_x, b.max_y])
        });
        let arena = root.clone();
        native!(ctx, "c_to_polygons", move |c: Ctx<'js>, id: i32| -> rquickjs::Result<Vec<Vec<f64>>> {
            let a = arena.borrow();
            let polys = a.section(id).map_err(|e| throw(&c, e))?.to_polygons();
            Ok(polys.into_iter().map(|p| p.into_iter().flatten().collect()).collect())
        });
        let arena = root.clone();
        native!(ctx, "c_extrude_simple", move |c: Ctx<'js>, id: i32, h: f64| -> rquickjs::Result<i32> {
            let mut a = arena.borrow_mut();
            let out = a.section(id).map_err(|e| throw(&c, e))?.extrude(h);
            Ok(a.add(out))
        });
    }

    // global quality settings
    native!(ctx, "g_set_circular_segments", |n: i32| manifold_csg::set_circular_segments(n));
    native!(ctx, "g_set_min_circular_angle", |d: f64| manifold_csg::set_min_circular_angle(d));
    native!(ctx, "g_set_min_circular_edge_length", |l: f64| manifold_csg::set_min_circular_edge_length(l));
    Ok(())
}

const PRELUDE: &str = include_str!("manifold_prelude.js");

#[cfg(test)]
mod tests {
    use super::*;

    fn run(src: &str) -> Result<Output, RenderFailure> {
        ManifoldJs.render(src)
    }

    #[test]
    fn cube_has_the_right_volume() {
        let o = run("return Manifold.cube([2, 3, 4]);").unwrap();
        assert!((o.mesh.volume() - 24.0).abs() < 1e-9, "{}", o.mesh.volume());
    }

    #[test]
    fn booleans_and_transforms() {
        let o = run(
            "const a = Manifold.cube([10, 10, 10], true);
             const b = Manifold.cylinder(20, 2, 2, 64, true);
             return a.subtract(b).translate([5, 0, 0]);",
        )
        .unwrap();
        let (lo, hi) = o.mesh.bbox().unwrap();
        assert!((lo[0] - 0.0).abs() < 1e-6 && (hi[0] - 10.0).abs() < 1e-6, "{lo:?} {hi:?}");
        assert!((o.mesh.volume() - (1000.0 - std::f64::consts::PI * 4.0 * 10.0)).abs() < 2.0, "{}", o.mesh.volume());
    }

    #[test]
    fn extrude_and_revolve() {
        let o = run("return Manifold.extrude(CrossSection.square([4, 2]), 3);").unwrap();
        assert!((o.mesh.volume() - 24.0).abs() < 1e-9);
        let ring = run(
            "const profile = CrossSection.circle(1, 32).translate([5, 0]);
             return Manifold.revolve(profile, 64);",
        )
        .unwrap();
        // torus: 2 * pi^2 * R * r^2, slightly under for the polygonal approximation
        assert!((ring.mesh.volume() - 2.0 * std::f64::consts::PI.powi(2) * 5.0).abs() < 3.0, "{}", ring.mesh.volume());
    }

    #[test]
    fn arrays_are_joined_and_console_is_echoed() {
        let o = run("console.log('hi', 1); return [Manifold.cube(1), Manifold.cube(1).translate([5, 0, 0])];").unwrap();
        assert_eq!(o.echoes, vec!["hi 1".to_string()]);
        assert!((o.mesh.volume() - 2.0).abs() < 1e-9);
    }

    #[test]
    fn text_becomes_geometry() {
        let o = run("return Manifold.text('Hi', 2, { size: 10 });").unwrap();
        let (lo, hi) = o.mesh.bbox().unwrap();
        assert!(hi[2] - lo[2] > 1.99 && hi[0] - lo[0] > 5.0 && o.mesh.volume() > 10.0, "{lo:?} {hi:?} {}", o.mesh.volume());
    }

    #[test]
    fn errors_carry_the_line() {
        let e = run("const a = 1;\nconst b = 2;\nreturn Manifold.cube('x');").err().unwrap();
        assert_eq!(e.line, Some(3), "{e:?}");
        let e = run("return 5;").err().unwrap();
        assert!(e.message.contains("Manifold"), "{}", e.message);
        let e = run("syntax error here").err().unwrap();
        assert!(!e.message.is_empty());
    }


    /// A closed tetrahedron of the given size as STL bytes.
    fn tetra(s: f64) -> Vec<u8> {
        Mesh {
            verts: vec![[0.0, 0.0, 0.0], [s, 0.0, 0.0], [0.0, s, 0.0], [0.0, 0.0, s]],
            tris: vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
        }
        .to_binary_stl()
    }

    #[test]
    fn an_imported_file_gives_the_same_solid_again_and_follows_a_replacement() {
        let _turn = crate::assets::TEST_TURN.lock().unwrap_or_else(|p| p.into_inner());
        crate::assets::replace_all([("t.stl".to_string(), tetra(6.0))]);
        let volume = || run("return importStl('t.stl');").unwrap().mesh.volume();
        let (a, b) = (volume(), volume());
        assert!((a - 36.0).abs() < 1e-6, "{a}"); // 6^3 / 6
        assert_eq!(a, b);
        // the same name with other bytes is another file: the remembered solid must not be served
        crate::assets::replace_all([("t.stl".to_string(), tetra(12.0))]);
        assert!((volume() - 288.0).abs() < 1e-6);
        crate::assets::replace_all([]);
    }
}
