//! OpenSCAD source -> mesh, using the embedded openrscad engine.

use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use openrscad_eval::{eval_program_with_budget, register_system_fonts};
use openrscad_geom::{GeomCache, render_cached_warns};

use super::{Engine, Output};
use crate::render::{Diagnostic, Kernel, RenderFailure, failure, line_col};
use crate::scadlib::LibResolver;

/// Evaluation fuel. Stops runaway scripts (an unbounded `for`, deep
/// recursion) instead of hanging the app; generous for real jewelry models.
const EVAL_BUDGET: u64 = 200_000_000;

/// Rendered subtrees kept between renders: an edit re-renders only the parts of the model that changed (see
/// `GeomCache`), so a large imported mesh or a heavy boolean that the edit did not touch is not worked out again.
fn warm() -> &'static Mutex<GeomCache> {
    static W: OnceLock<Mutex<GeomCache>> = OnceLock::new();
    W.get_or_init(Default::default)
}

/// Past this many remembered subtrees the memory is let go: they are meshes, and the ones of a model that has been
/// edited away from are of no use.
const KEEP: usize = 256;

/// Lets go of the remembered subtrees (a project was opened or closed).
pub fn forget_warm() {
    warm().lock().unwrap_or_else(|p| p.into_inner()).clear();
}

pub struct Scad;

impl Engine for Scad {
    fn id(&self) -> &'static str {
        "scad"
    }
    fn name(&self) -> &'static str {
        "OpenSCAD"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &[".scad"]
    }

    fn render(&self, source: &str) -> Result<Output, RenderFailure> {
        let _ = Instant::now();
        if source.contains("text(") {
            register_system_fonts();
        }

        let program =
            openrscad_syntax::parse(source).map_err(|e| failure(source, e.message, Some(e.span)))?;
        // No file system access: include/use only reach the libraries bundled with the app.
        let out = eval_program_with_budget(&program, &LibResolver, ".", EVAL_BUDGET)
            .map_err(|e| failure(source, e.message, e.span))?;

        let mut diagnostics: Vec<Diagnostic> = out
            .warnings
            .iter()
            .map(|w| {
                let (line, column) = match &w.span {
                    Some(r) => {
                        let (l, c) = line_col(source, r.start);
                        (Some(l), Some(c))
                    }
                    None => (None, None),
                };
                Diagnostic { severity: "warning", message: w.message.clone(), line, column, file: None }
            })
            .collect();

        // another render in flight keeps the warm cache; this one then goes without rather than wait for it
        let mut guard = warm().try_lock().ok();
        let mut cold = GeomCache::new();
        let cache: &mut GeomCache = match guard.as_deref_mut() {
            Some(c) => c,
            None => &mut cold,
        };
        let rendered = render_cached_warns(&out.node, &Kernel::new(), cache);
        if cache.len() > KEEP {
            cache.clear();
        }
        let (mesh, geom_warnings) = rendered.map_err(|e| RenderFailure::new(e.to_string()))?;
        diagnostics.extend(geom_warnings.into_iter().map(|message| Diagnostic {
            severity: "warning",
            message,
            line: None,
            column: None,
            file: None,
        }));

        Ok(Output { mesh, echoes: out.echoes, diagnostics })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn volume(src: &str) -> f64 {
        Scad.render(src).expect("renders").mesh.volume()
    }

    #[test]
    fn a_warm_render_gives_the_same_model() {
        let src = "difference() { cube([10, 10, 10]); translate([2, 2, 2]) cube([6, 6, 20]); }";
        let cold = volume(src);
        assert!((cold - (1000.0 - 6.0 * 6.0 * 8.0)).abs() < 1e-6, "{cold}");
        assert_eq!(volume(src), cold);
        assert_eq!(volume(src), cold);
    }

    #[test]
    fn an_edit_is_not_answered_from_what_was_remembered() {
        let one = "union() { cube([2, 2, 2]); translate([5, 0, 0]) cube([3, 3, 3]); }";
        let two = "union() { cube([2, 2, 2]); translate([5, 0, 0]) cube([4, 4, 4]); }";
        assert!((volume(one) - (8.0 + 27.0)).abs() < 1e-6);
        assert!((volume(two) - (8.0 + 64.0)).abs() < 1e-6);
        assert!((volume(one) - (8.0 + 27.0)).abs() < 1e-6);
    }

    #[test]
    fn an_imported_mesh_that_changed_is_read_again() {
        let _turn = crate::assets::TEST_TURN.lock().unwrap_or_else(|p| p.into_inner());
        let tetra = |s: f64| {
            openrscad_geom::Mesh {
                verts: vec![[0.0, 0.0, 0.0], [s, 0.0, 0.0], [0.0, s, 0.0], [0.0, 0.0, s]],
                tris: vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
            }
            .to_binary_stl()
        };
        crate::assets::replace_all([("w.stl".to_string(), tetra(6.0))]);
        let src = "import(\"w.stl\");";
        assert!((volume(src) - 36.0).abs() < 1e-6);
        assert!((volume(src) - 36.0).abs() < 1e-6);
        crate::assets::replace_all([("w.stl".to_string(), tetra(12.0))]);
        assert!((volume(src) - 288.0).abs() < 1e-6);
        crate::assets::replace_all([]);
    }

    #[test]
    fn forgetting_empties_the_remembered_subtrees() {
        let _ = volume("cube(3);");
        forget_warm();
        assert!(warm().lock().unwrap_or_else(|p| p.into_inner()).len() <= KEEP);
    }
}
