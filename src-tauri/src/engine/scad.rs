//! OpenSCAD source -> mesh, using the embedded openrscad engine.

use std::time::Instant;

use openrscad_eval::{eval_program_with_budget, register_system_fonts};
use openrscad_geom::{GeomCache, render_cached_warns};

use super::{Engine, Output};
use crate::render::{Diagnostic, Kernel, RenderFailure, failure, line_col};
use crate::scadlib::LibResolver;

/// Evaluation fuel. Stops runaway scripts (an unbounded `for`, deep
/// recursion) instead of hanging the app; generous for real jewelry models.
const EVAL_BUDGET: u64 = 200_000_000;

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

        let mut cache = GeomCache::new();
        let (mesh, geom_warnings) = render_cached_warns(&out.node, &Kernel::new(), &mut cache)
            .map_err(|e| RenderFailure::new(e.to_string()))?;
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
