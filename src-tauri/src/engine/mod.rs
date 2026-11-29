//! The compile engines. A project is a set of source files; the extension of each file picks the engine
//! that turns it into a mesh, and `render::render_files` unions the meshes into the one model.
//!
//! | extension       | engine                                                        |
//! |-----------------|---------------------------------------------------------------|
//! | `.scad`         | OpenSCAD language, the embedded openrscad                     |
//! | `.manifold.js`  | JavaScript (QuickJS) over the native Manifold mesh kernel     |
//! | `.occt.js`      | JavaScript (QuickJS) over OpenCASCADE, a B-rep kernel         |
//! | `.truck.js`     | JavaScript (QuickJS) over monstertruck, a B-rep kernel in Rust |
//! | `.brepkit.js`   | JavaScript (QuickJS) over brepkit, a B-rep kernel in Rust (AGPL, feature `brepkit`) |
//! | `.freecad.py`   | Python run by FreeCAD (`FreeCADCmd`), found on the machine (see `external`)  |
//! | `.blender.py`   | Python run by Blender in the background                      |
//! | `.rhino.py`     | Python run by Rhino (Windows, macOS)                          |

use openrscad_geom::Mesh;
use serde::{Deserialize, Serialize};

use crate::render::{Diagnostic, RenderFailure};

#[cfg(feature = "brepkit")]
pub mod brepkit;
pub mod external;
pub mod js;
pub mod manifold;
pub mod occt;
pub mod scad;
pub mod text;
pub mod truck;
pub mod weld;

/// One source file of a project, as it travels between the frontend, the agent and the project file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SourceFile {
    pub name: String,
    pub text: String,
}

/// What an engine made of one file.
pub struct Output {
    pub mesh: Mesh,
    pub echoes: Vec<String>,
    pub diagnostics: Vec<Diagnostic>,
}

pub trait Engine: Sync {
    fn id(&self) -> &'static str;
    #[allow(dead_code)] // for the docs and dialogs
    fn name(&self) -> &'static str;
    /// Lower-case file name endings this engine compiles, including the dot.
    fn extensions(&self) -> &'static [&'static str];
    /// Compiles one file. `assets` are reachable through `crate::assets`.
    fn render(&self, source: &str) -> Result<Output, RenderFailure>;
}

fn engines() -> &'static [&'static dyn Engine] {
    &[
        &scad::Scad,
        &manifold::ManifoldJs,
        &occt::OcctJs,
        &truck::TruckJs,
        &external::FREECAD,
        &external::BLENDER,
        &external::RHINO,
        #[cfg(feature = "brepkit")]
        &brepkit::BrepkitJs,
    ]
}

/// The engine that compiles `file`, by its name's ending (the longest ending wins).
pub fn engine_for(file: &str) -> Option<&'static dyn Engine> {
    let lower = file.to_lowercase();
    engines()
        .iter()
        .copied()
        .flat_map(|e| e.extensions().iter().map(move |x| (*x, e)))
        .filter(|(x, _)| lower.ends_with(x) && lower.len() > x.len())
        .max_by_key(|(x, _)| x.len())
        .map(|(_, e)| e)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_picks_the_engine() {
        assert_eq!(engine_for("ring.scad").unwrap().id(), "scad");
        assert_eq!(engine_for("Stone.MANIFOLD.JS").unwrap().id(), "manifold");
        assert!(engine_for("notes.txt").is_none());
        assert!(engine_for("plain.js").is_none());
        assert!(engine_for(".scad").is_none());
    }
}
