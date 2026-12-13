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
//! | `.sculta`       | Sculta-Pipe, the pipe language of Sculta, a pure-Rust polyhedral kernel |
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
pub mod part_tests;
pub mod sculta;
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
        &sculta::Sculta,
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

/// Is `file` a unit test of a part (`ring.test.manifold.js` tests `ring.manifold.js`)? A test file is compiled by
/// no engine into the model: it only runs through [`part_tests`].
pub fn is_test_file(file: &str) -> bool {
    test_subject(file).is_some()
}

/// The file a test file tests: `ring.test.scad` -> `ring.scad`.
pub fn test_subject(file: &str) -> Option<String> {
    let chars: Vec<char> = file.chars().collect();
    let lower: Vec<char> = file.to_lowercase().chars().collect();
    if lower.len() != chars.len() {
        return None; // exotic letters that change length when lower-cased: not an engine file anyway
    }
    let ext = engine_for(file)?
        .extensions()
        .iter()
        .filter(|x| file.to_lowercase().ends_with(*x))
        .map(|x| x.chars().count())
        .max()?;
    let cut = chars.len() - ext;
    let marker = ".test".chars().count();
    let stem: String = lower[..cut].iter().collect();
    if cut <= marker || !stem.ends_with(".test") {
        return None;
    }
    Some(chars[..cut - marker].iter().chain(&chars[cut..]).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_files_are_told_apart() {
        assert!(is_test_file("ring.test.scad"));
        assert!(is_test_file("Ring.TEST.manifold.js"));
        assert!(!is_test_file("ring.scad"));
        assert!(!is_test_file("contest.scad"));
        assert!(!is_test_file(".test.scad"));
        assert!(!is_test_file("ring.test.js"));
        assert_eq!(test_subject("ring.test.occt.js").as_deref(), Some("ring.occt.js"));
        assert_eq!(test_subject("Ring.Test.SCAD").as_deref(), Some("Ring.SCAD"));
        assert_eq!(engine_for("ring.test.truck.js").unwrap().id(), "truck");
    }

    #[test]
    fn extension_picks_the_engine() {
        assert_eq!(engine_for("ring.scad").unwrap().id(), "scad");
        assert_eq!(engine_for("Stone.MANIFOLD.JS").unwrap().id(), "manifold");
        assert!(engine_for("notes.txt").is_none());
        assert!(engine_for("plain.js").is_none());
        assert!(engine_for(".scad").is_none());
    }
}
