//! `.sculta`: Sculta-Pipe, the declarative pipe language of Sculta, a pure-Rust polyhedral modeling kernel
//! (`sculta-core` and `sculta-lang`, linked natively: no command line, no process).
//!
//! `box(4, 2, 0.4) | cut(cyl(0.5, 1))`: a script is a list of `name = expr | op | ...` lines, each a named part.
//! The model of a file is every part that is not an intermediate helper (a part another one consumed, or a name
//! that starts with `_`), with the placed instances, joined into one mesh. The unit is millimetres, Z is up.

use openrscad_geom::{Kernel as KernelTrait, Mesh};
use sculta_core::{PolyMesh, Scene, Unit};
use sculta_lang::{Dialect, eval_script_with_unit};

use super::weld::welded;
use super::{Engine, Output};
use crate::render::{Diagnostic, Kernel, RenderFailure};

pub struct Sculta;

impl Engine for Sculta {
    fn id(&self) -> &'static str {
        "sculta"
    }
    fn name(&self) -> &'static str {
        "Sculta (Sculta-Pipe)"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &[".sculta"]
    }

    fn render(&self, source: &str) -> Result<Output, RenderFailure> {
        let mut scene = Scene::new();
        let obs = eval_script_with_unit(&mut scene, Dialect::Pipe, source, Some(Unit::Millimeter)).map_err(failed)?;
        let echoes: Vec<String> = if obs.text.trim().is_empty() { Vec::new() } else { vec![obs.text.clone()] };
        let diagnostics = obs
            .warnings
            .iter()
            .map(|w| Diagnostic { severity: "warning", message: w.clone(), line: line_of(w), column: None, file: None })
            .collect();

        let parts: Vec<Mesh> = scene
            .placed_nodes()
            .filter(|n| !n.name.starts_with('_') && !scene.is_consumed_operand(n.name))
            .map(|n| to_mesh(&n.world_mesh()))
            .filter(|m| !m.tris.is_empty())
            .collect();
        let mesh = match parts.len() {
            0 => Mesh::new(),
            1 => parts.into_iter().next().unwrap_or_default(),
            _ => Kernel::new().union(parts).map_err(|e| RenderFailure::new(format!("could not join the parts: {e}")))?,
        };
        Ok(Output { mesh, echoes, diagnostics })
    }
}

/// A Sculta polygon mesh as the triangle mesh the rest of the app works on.
fn to_mesh(m: &PolyMesh) -> Mesh {
    let points: Vec<[f64; 3]> = m.verts.iter().map(|v| [v.x, v.y, v.z]).collect();
    let mut tris: Vec<[usize; 3]> = Vec::with_capacity(m.faces.len() * 2);
    for fi in 0..m.faces.len() {
        tris.extend(m.triangulate_face(fi));
    }
    welded(&points, &tris)
}

/// The failure of a script: the message, and the line it names (`line 3: ...`).
fn failed(message: String) -> RenderFailure {
    let line = line_of(&message);
    let message = match line {
        Some(_) => message.split_once(": ").map_or(message.clone(), |(_, rest)| rest.to_string()),
        None => message,
    };
    RenderFailure { message, line, column: None, file: None }
}

/// The `N` of a message that begins `line N:`.
fn line_of(message: &str) -> Option<usize> {
    message.strip_prefix("line ")?.split(':').next()?.trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn volume(m: &Mesh) -> f64 {
        m.tris
            .iter()
            .map(|t| {
                let (a, b, c) = (m.verts[t[0] as usize], m.verts[t[1] as usize], m.verts[t[2] as usize]);
                a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0])
            })
            .sum::<f64>()
            / 6.0
    }

    #[test]
    fn a_box_is_in_millimetres() {
        let out = Sculta.render("p = box(10, 20, 30)").unwrap();
        assert!((volume(&out.mesh).abs() - 6000.0).abs() < 1e-6, "{}", volume(&out.mesh));
    }

    #[test]
    fn a_cut_removes_volume() {
        let solid = Sculta.render("p = box(20, 20, 10)").unwrap();
        let holed = Sculta.render("p = box(20, 20, 10) | cut(cyl(3, 20))").unwrap();
        assert!(volume(&holed.mesh).abs() < volume(&solid.mesh).abs() - 100.0);
    }

    #[test]
    fn helpers_are_not_part_of_the_model() {
        let out = Sculta.render("_h = box(100, 100, 100)\np = box(1, 1, 1)").unwrap();
        assert!((volume(&out.mesh).abs() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn an_error_names_its_line() {
        let e = Sculta.render("p = box(1, 1, 1)\nq = nonsense(").err().unwrap();
        assert_eq!(e.line, Some(2), "{}", e.message);
    }
}
