//! OpenSCAD source -> mesh, using the embedded openrscad engine.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use crate::engine::{self, SourceFile};
use crate::shade;
use openrscad_geom::{Kernel as KernelTrait, Mesh};
use serde::Serialize;

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub use openrscad_geom::ManifoldKernel as Kernel;
#[cfg(any(target_os = "android", target_os = "ios"))]
pub use openrscad_geom::RustManifoldKernel as Kernel;

/// Recursive libraries nest the evaluator deeply, hence a big stack.
pub(crate) const STACK_BYTES: usize = 256 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct Diagnostic {
    pub severity: &'static str, // "error" | "warning"
    pub message: String,
    pub line: Option<usize>,
    pub column: Option<usize>,
    /// The project file the message is about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

/// A render that produced no geometry because of an error in the source.
#[derive(Debug, Clone, Serialize)]
pub struct RenderFailure {
    pub message: String,
    pub line: Option<usize>,
    pub column: Option<usize>,
    /// The project file that failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

impl RenderFailure {
    pub fn new(message: String) -> Self {
        Self { message, line: None, column: None, file: None }
    }
}

pub struct Rendered {
    pub mesh: Arc<Mesh>,
    /// The mesh of each file that made geometry, in file order: only when there is more than one (to colour the parts apart).
    pub parts: Vec<(String, Arc<Mesh>)>,
    pub echoes: Vec<String>,
    pub diagnostics: Vec<Diagnostic>,
    pub ms: u64,
}

/// Last rendered mesh, so exporting right after previewing doesn't evaluate twice. It also counts the renders asked for
/// by the preview, so one that a newer request has overtaken can stop early (see `render_files_latest`).
#[derive(Default, Clone)]
pub struct RenderCache(Arc<Mutex<CachedMesh>>, Arc<AtomicU64>);

/// Set `FC_PERF=1` to have the renderer print how long each stage took.
fn perf() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("FC_PERF").is_some())
}

/// A small least-recently-used memory of results, bounded by how many there are and by their weight (triangles), so
/// that remembering big meshes cannot grow without limit.
pub(crate) struct Lru<V> {
    items: Vec<(u64, Arc<V>, usize)>,
    cap: usize,
    budget: usize,
}

impl<V> Lru<V> {
    pub(crate) const fn new(cap: usize, budget: usize) -> Self {
        Lru { items: Vec::new(), cap, budget }
    }

    pub(crate) fn get(&mut self, key: u64) -> Option<Arc<V>> {
        let at = self.items.iter().position(|(k, ..)| *k == key)?;
        let item = self.items.remove(at);
        let value = item.1.clone();
        self.items.push(item);
        Some(value)
    }

    pub(crate) fn put(&mut self, key: u64, value: Arc<V>, weight: usize) {
        self.items.retain(|(k, ..)| *k != key);
        self.items.push((key, value, weight));
        while self.items.len() > 1 && (self.items.len() > self.cap || self.items.iter().map(|i| i.2).sum::<usize>() > self.budget) {
            self.items.remove(0);
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.items.len()
    }
}

/// What an engine made of one file.
struct FileOut {
    mesh: Arc<Mesh>,
    echoes: Vec<String>,
    diagnostics: Vec<Diagnostic>,
}

/// Triangles kept in either memory below.
const KEEP_TRIS: usize = 8_000_000;

/// The result of each file's engine, by the file's name, text and the imported meshes it can see: an edit to one file
/// does not run the engines of the others again (for Blender or FreeCAD that is a process started each time).
fn file_memory() -> &'static Mutex<Lru<FileOut>> {
    static M: OnceLock<Mutex<Lru<FileOut>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(Lru::new(32, KEEP_TRIS)))
}

/// The union of the files' meshes, by the files it was made of.
fn union_memory() -> &'static Mutex<Lru<Mesh>> {
    static M: OnceLock<Mutex<Lru<Mesh>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(Lru::new(4, KEEP_TRIS)))
}

fn file_key(f: &SourceFile) -> u64 {
    let mut h = DefaultHasher::new();
    f.name.hash(&mut h);
    f.text.hash(&mut h);
    crate::assets::fingerprint().hash(&mut h);
    h.finish()
}

fn locked<T>(m: &'static Mutex<T>) -> std::sync::MutexGuard<'static, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The source hash and the mesh it produced.
type CachedMesh = Option<(u64, Arc<Mesh>)>;

fn hash(files: &[SourceFile]) -> u64 {
    let mut h = DefaultHasher::new();
    // test files make no part: editing one must not look like a change of the model
    for f in files.iter().filter(|f| !engine::is_test_file(&f.name)) {
        f.name.hash(&mut h);
        f.text.hash(&mut h);
    }
    crate::assets::fingerprint().hash(&mut h);
    h.finish()
}

/// 1-based line and column of a byte offset.
pub(crate) fn line_col(source: &str, offset: usize) -> (usize, usize) {
    let offset = offset.min(source.len());
    let before = source.get(..offset).unwrap_or_else(|| {
        // offset fell inside a multi-byte character; back up to a boundary
        let mut o = offset;
        while !source.is_char_boundary(o) {
            o -= 1;
        }
        &source[..o]
    });
    let line = before.matches('\n').count() + 1;
    let col = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
    (line, col)
}

pub(crate) fn failure(source: &str, message: String, span: Option<std::ops::Range<usize>>) -> RenderFailure {
    let (line, column) = match span {
        Some(r) => {
            let (l, c) = line_col(source, r.start);
            (Some(l), Some(c))
        }
        None => (None, None),
    };
    RenderFailure { message, line, column, file: None }
}

/// The failure a render gives when a newer request has taken its place.
const SUPERSEDED: &str = "superseded by a newer render";

fn render_files_now(files: &[SourceFile], stale: &dyn Fn() -> bool) -> Result<Rendered, RenderFailure> {
    let started = Instant::now();
    let mut meshes: Vec<(u64, Arc<Mesh>)> = Vec::new();
    let mut names = Vec::new();
    let mut echoes = Vec::new();
    let mut diagnostics = Vec::new();
    for f in files {
        let Some(engine) = engine::engine_for(&f.name) else { continue };
        if engine::is_test_file(&f.name) || f.text.trim().is_empty() {
            continue;
        }
        if stale() {
            return Err(RenderFailure::new(SUPERSEDED.into()));
        }
        let key = file_key(f);
        let remembered = locked(file_memory()).get(key);
        let out = match remembered {
            Some(out) => {
                if perf() {
                    eprintln!("[perf] {}: remembered", f.name);
                }
                out
            }
            None => {
                let at = Instant::now();
                let made = engine.render(&f.text).map_err(|mut e| {
                    e.file = Some(f.name.clone());
                    e
                })?;
                if perf() {
                    eprintln!("[perf] {}: {} ms, {} triangles", f.name, at.elapsed().as_millis(), made.mesh.tris.len());
                }
                let weight = made.mesh.tris.len() + 1;
                let out = Arc::new(FileOut { mesh: Arc::new(made.mesh), echoes: made.echoes, diagnostics: made.diagnostics });
                locked(file_memory()).put(key, out.clone(), weight);
                out
            }
        };
        echoes.extend(out.echoes.iter().cloned());
        diagnostics.extend(out.diagnostics.iter().cloned().map(|mut d| {
            d.file = Some(f.name.clone());
            d
        }));
        if !out.mesh.is_empty() {
            meshes.push((key, out.mesh.clone()));
            names.push(f.name.clone());
        }
    }
    let parts: Vec<(String, Arc<Mesh>)> = if meshes.len() > 1 {
        names.into_iter().zip(meshes.iter().map(|(_, m)| m.clone())).collect()
    } else {
        Vec::new()
    };
    let mesh = match meshes.len() {
        0 => Arc::new(Mesh::new()),
        1 => meshes[0].1.clone(),
        _ => {
            let mut h = DefaultHasher::new();
            for (k, _) in &meshes {
                k.hash(&mut h);
            }
            let key = h.finish();
            let remembered = locked(union_memory()).get(key);
            match remembered {
                Some(m) => m,
                None => {
                    if stale() {
                        return Err(RenderFailure::new(SUPERSEDED.into()));
                    }
                    let at = Instant::now();
                    let joined = Kernel::new()
                        .union(meshes.iter().map(|(_, m)| (**m).clone()).collect())
                        .map_err(|e| RenderFailure::new(format!("could not join the files into one model: {e}")))?;
                    if perf() {
                        eprintln!("[perf] union of {} files: {} ms", meshes.len(), at.elapsed().as_millis());
                    }
                    let weight = joined.tris.len() + 1;
                    let joined = Arc::new(joined);
                    locked(union_memory()).put(key, joined.clone(), weight);
                    joined
                }
            }
        }
    };
    Ok(Rendered {
        mesh,
        parts,
        echoes,
        diagnostics,
        ms: started.elapsed().as_millis() as u64,
    })
}

/// Renders every file that has an engine (see `engine`) on a thread with a large stack and unions the
/// results into one mesh; a panic in an engine becomes an error instead of taking the app down.
/// What each engine made of a file is remembered (see `file_memory`), so only the files that changed are worked out again.
pub fn render_plain_files(files: Vec<SourceFile>) -> Result<Rendered, RenderFailure> {
    render_on_stack(files, Arc::new(|| false))
}

fn render_on_stack(files: Vec<SourceFile>, stale: Arc<dyn Fn() -> bool + Send + Sync>) -> Result<Rendered, RenderFailure> {
    let handle = std::thread::Builder::new()
        .stack_size(STACK_BYTES)
        .spawn(move || render_files_now(&files, &*stale))
        .map_err(|e| RenderFailure::new(e.to_string()))?;
    handle
        .join()
        .unwrap_or_else(|_| Err(RenderFailure::new("the renderer crashed on this model".into())))
}

/// Like `render_plain_files`, remembering the mesh so an export right after doesn't evaluate twice.
pub fn render_files(files: Vec<SourceFile>, cache: &RenderCache) -> Result<Rendered, RenderFailure> {
    let key = hash(&files);
    let rendered = render_plain_files(files)?;
    *cache.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((key, rendered.mesh.clone()));
    Ok(rendered)
}

/// Like `render_files`, for the preview: when another preview render is asked for while this one runs, this one gives
/// up at the next file (with the failure "superseded by a newer render") instead of finishing work nobody will look at.
pub fn render_files_latest(files: Vec<SourceFile>, cache: &RenderCache) -> Result<Rendered, RenderFailure> {
    let turn = cache.1.fetch_add(1, Ordering::SeqCst) + 1;
    let counter = cache.1.clone();
    let key = hash(&files);
    let rendered = render_on_stack(files, Arc::new(move || counter.load(Ordering::SeqCst) != turn))?;
    *cache.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((key, rendered.mesh.clone()));
    Ok(rendered)
}

/// What a model was shaded into (see `encode_model`), by the files it came from and the cut applied to it, so a piece that is
/// only turned on the plate can be carried from this instead of being shaded again (see `shade::transform`).
fn encoded_memory() -> &'static Mutex<Lru<Vec<u8>>> {
    static M: OnceLock<Mutex<Lru<Vec<u8>>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(Lru::new(2, 300_000_000)))
}

/// A key for the files of a project (what `mesh_for` goes by).
pub fn files_key(files: &[SourceFile]) -> u64 {
    hash(files)
}

/// The key of the model made from files `files_key` with this cut (`"None"` for none, as `Debug` prints it).
pub fn base_key(files_key: u64, cut: &str) -> u64 {
    let mut h = DefaultHasher::new();
    files_key.hash(&mut h);
    cut.hash(&mut h);
    h.finish()
}

/// The shaded payload of `mesh`, from memory when this model was shaded lately.
pub fn encoded_model(key: u64, mesh: &Mesh) -> Arc<Vec<u8>> {
    if let Some(done) = locked(encoded_memory()).get(key) {
        return done;
    }
    let at = Instant::now();
    let done = Arc::new(encode_model(mesh));
    if perf() {
        eprintln!("[perf] shading {} triangles: {} ms", mesh.tris.len(), at.elapsed().as_millis());
    }
    let weight = done.len();
    locked(encoded_memory()).put(key, done.clone(), weight);
    done
}

/// The mesh for `files`, from the cache if it is the model last rendered.
pub fn mesh_for(files: &[SourceFile], cache: &RenderCache) -> Result<Arc<Mesh>, RenderFailure> {
    if let Some((key, mesh)) = cache.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref()
        && *key == hash(files) {
            return Ok(mesh.clone());
        }
    render_files(files.to_vec(), cache).map(|r| r.mesh)
}

/// One OpenSCAD source as a project of its own (tests, and the places that only know a single model).
#[cfg(test)]
pub fn scad_file(source: &str) -> Vec<SourceFile> {
    vec![SourceFile { name: "model.scad".into(), text: source.into() }]
}

#[cfg(test)]
pub fn render_plain(source: String) -> Result<Rendered, RenderFailure> {
    render_plain_files(scad_file(&source))
}

#[cfg(test)]
pub fn render_on_big_stack(source: String, cache: &RenderCache) -> Result<Rendered, RenderFailure> {
    render_files(scad_file(&source), cache)
}

/// Preview payload of a model: smooth normals and feature edges precomputed (see `shade`).
pub fn encode_model(mesh: &Mesh) -> Vec<u8> {
    shade::encode(
        mesh,
        &shade::Shading::Creased { crease: 35f64.to_radians(), edge_angle: 28f64.to_radians() },
    )
}

/// Preview payload of supports and sprue, which are drawn faceted.
pub fn encode_flat(mesh: &Mesh) -> Vec<u8> {
    shade::encode(mesh, &shade::Shading::Flat)
}

pub fn encode(format: &str, mesh: &Mesh, name: &str) -> Option<Vec<u8>> {
    match format {
        "stl-bin" => Some(mesh.to_binary_stl()),
        "stl-ascii" => Some(mesh.to_ascii_stl(name).into_bytes()),
        "obj" => Some(mesh.to_obj().into_bytes()),
        "3mf" => Some(mesh.to_3mf()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RING: &str = include_str!("../../src/sample.scad");

    #[test]
    fn model_encoding_has_the_documented_layout() {
        let mesh = Mesh {
            verts: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 2.0, 0.0]],
            tris: vec![[0, 1, 2]],
        };
        let b = encode_model(&mesh);
        let u = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
        assert_eq!((u(0), u(4), u(8), u(12)), (3, 1, 1, 6)); // one open triangle: 3 boundary edges
        assert_eq!(b.len(), shade::HEADER + 3 * 12 + 3 * 12 + 12 + 6 * 12);
        assert_eq!(f32::from_le_bytes(b[shade::HEADER + 28..shade::HEADER + 32].try_into().unwrap()), 2.0);
        let flat = encode_flat(&mesh);
        assert_eq!(flat.len(), shade::HEADER + 3 * 12 * 2);
    }

    #[test]
    fn renders_the_sample_ring() {
        let r = render_on_big_stack(RING.into(), &RenderCache::default()).expect("render");
        let (min, max) = r.mesh.bbox().expect("non-empty");
        let size = [max[0] - min[0], max[1] - min[1], max[2] - min[2]];
        // 17.3 mm inner diameter + 2 * 1.6 band, 2.4 wide band, stone on top
        assert!((size[0] - 20.5).abs() < 0.3, "x {size:?}");
        assert!(size[1] > 2.0 && size[1] < 6.0, "y {size:?}");
        assert!(size[2] > 20.0, "z {size:?}");
        assert!(r.mesh.volume() > 50.0);
        assert!(r.mesh.to_binary_stl().len() > 84);
    }

    #[test]
    fn sample_ring_survives_the_whole_pipeline() {
        use crate::{hollow, meshtools, supports};
        let r = render_on_big_stack(RING.into(), &RenderCache::default()).unwrap();
        let t = std::time::Instant::now();
        let spec = hollow::HollowSpec {
            wall: 0.8,
            drain: 1.0,
            tilt: 30.0,
            xf: Default::default(),
        };
        let hollowed = hollow::hollow(&r.mesh, &spec).expect("hollow ok");
        eprintln!(
            "hollow: {:?} in {:?}",
            hollowed.as_ref().map(|h| &h.1),
            t.elapsed()
        );
        let base = hollowed.map_or((*r.mesh).clone(), |h| h.0);
        assert!(base.volume() <= r.mesh.volume());
        let (_, rep) = meshtools::simplify(
            &base,
            &meshtools::SimplifySpec {
                keep_percent: 60.0,
                max_volume_change: 1.0,
            },
        );
        eprintln!("simplify: {rep:?}");
        let p = supports::PrintParams {
            tilt: 30.0,
            lift: 3.0,
            tip: 0.2,
            base: 0.8,
            raft: 1.0,
            raft_radius: 3.0,
            brace_gap: 8.0,
            brace_radius: 0.35,
            tower_span: 8.0,
            xf: Default::default(),
            place: [0.0, 0.0],
            bed: supports::BED,
            cut: None,
        };
        let (lo, hi) = base.bbox().unwrap();
        let mid = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, lo[2]];
        let sup: Vec<supports::Support> = (0..4)
            .map(|i| supports::Support {
                id: i + 1,
                x: mid[0] + f64::from(i),
                y: mid[1],
                z: mid[2],
                source: "manual".into(),
                tip: None,
            })
            .collect();
        let baked = supports::bake(&base, &sup, &p).unwrap();
        eprintln!(
            "supports {} baked tris {} total {:?}",
            sup.len(),
            baked.tris.len(),
            t.elapsed()
        );
        assert!(baked.tris.len() > base.tris.len());
    }

    #[test]
    fn sprue_on_the_sample_ring() {
        let r = render_on_big_stack(RING.into(), &RenderCache::default()).unwrap();
        let spec = crate::meshtools::SprueSpec {
            diameter: 2.0,
            length: 5.0,
            at: None,
        };
        let t = std::time::Instant::now();
        let got = crate::meshtools::plan_sprue(&r.mesh, &spec);
        eprintln!(
            "sprue: {:?} in {:?}",
            got.as_ref().map(|g| (g.0.tris.len(), g.1, g.0.bbox())),
            t.elapsed()
        );
        assert!(got.is_some());
    }

    #[test]
    fn bundled_bosl2_renders() {
        let src = "include <BOSL2/std.scad>\n\
                   cuboid([10,8,4], rounding=1, $fn=24);";
        let r = render_on_big_stack(src.into(), &RenderCache::default()).expect("render");
        let (min, max) = r.mesh.bbox().expect("non-empty");
        assert!((max[0] - min[0] - 10.0).abs() < 1e-6, "{min:?} {max:?}");
        assert!(r.mesh.volume() > 250.0 && r.mesh.volume() < 320.0, "volume {}", r.mesh.volume());
        assert!(r.diagnostics.is_empty(), "{:?}", r.diagnostics);
        eprintln!("BOSL2 cuboid: {} ms", r.ms);
    }

    #[test]
    fn bundled_bosl2_nurbs_and_sweep() {
        // A ring shank: a closed NURBS path swept with a rounded rectangle profile.
        let src = "include <BOSL2/std.scad>\n\
                   include <BOSL2/nurbs.scad>\n\
                   ctrl = [for (a = [0:45:315]) [9*cos(a), 0, 9*sin(a) * (a == 90 ? 1.15 : 1)]];\n\
                   path = nurbs_curve(ctrl, 3, splinesteps=16, type=\"closed\");\n\
                   path_sweep(rect([2.4,1.6], rounding=0.5, $fn=16), path, closed=true);";
        let r = render_on_big_stack(src.into(), &RenderCache::default()).expect("render");
        assert!(r.mesh.volume() > 100.0, "volume {}", r.mesh.volume());
        assert!(r.diagnostics.is_empty(), "{:?}", r.diagnostics);
        eprintln!("BOSL2 nurbs sweep: {} ms", r.ms);
    }

    #[test]
    fn missing_library_is_a_warning() {
        let r = render_on_big_stack("use <nope.scad>\ncube(1);".into(), &RenderCache::default()).unwrap();
        assert!(r.diagnostics.iter().any(|d| d.message.contains("nope.scad")));
    }

    #[test]
    fn syntax_error_has_position() {
        let e = render_on_big_stack("cube(1);\ncube(;".into(), &RenderCache::default())
            .err()
            .expect("should fail");
        assert_eq!(e.line, Some(2), "{e:?}");
    }

    #[test]
    fn empty_model_renders_empty() {
        let r = render_on_big_stack("$fn = 64;".into(), &RenderCache::default()).unwrap();
        assert!(r.mesh.is_empty());
    }

    #[test]
    fn runaway_script_is_stopped() {
        let src = "for (i = [0 : 1e12]) translate([i, 0, 0]) cube(0.1);";
        assert!(render_on_big_stack(src.into(), &RenderCache::default()).is_err());
    }

    #[test]
    fn export_formats_encode() {
        let r = render_on_big_stack("cube(2);".into(), &RenderCache::default()).unwrap();
        for f in ["stl-bin", "stl-ascii", "obj", "3mf"] {
            assert!(!encode(f, &r.mesh, "t").unwrap().is_empty(), "{f}");
        }
        assert!(encode("nope", &r.mesh, "t").is_none());
        assert!((r.mesh.volume() - 8.0).abs() < 1e-6);
    }

    fn file(name: &str, text: &str) -> SourceFile {
        SourceFile { name: name.into(), text: text.into() }
    }

    #[test]
    fn files_of_different_engines_are_joined() {
        let r = render_plain_files(vec![
            file("a.scad", "cube(2);"),
            file("b.manifold.js", "return Manifold.cube([2, 2, 2]).translate([10, 0, 0]);"),
            file("notes.txt", "ignored"),
            file("empty.scad", "  \n"),
        ])
        .unwrap();
        assert!((r.mesh.volume() - 16.0).abs() < 1e-6, "{}", r.mesh.volume());
        let names: Vec<&str> = r.parts.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["a.scad", "b.manifold.js"]);
        let (lo, hi) = r.mesh.bbox().unwrap();
        assert!(lo[0].abs() < 1e-9 && (hi[0] - 12.0).abs() < 1e-9, "{lo:?} {hi:?}");
    }

    #[test]
    fn one_part_has_no_parts_list() {
        let r = render_plain_files(vec![file("a.scad", "cube(2);")]).unwrap();
        assert!(r.parts.is_empty());
    }

    #[test]
    fn a_failing_file_is_named() {
        let e = render_plain_files(vec![file("ok.scad", "cube(1);"), file("bad.manifold.js", "\n\nreturn nope();")])
            .err()
            .unwrap();
        assert_eq!(e.file.as_deref(), Some("bad.manifold.js"));
        assert_eq!(e.line, Some(3), "{e:?}");
    }

    #[test]
    fn no_renderable_file_is_an_empty_model() {
        assert!(render_plain_files(vec![file("notes.md", "x")]).unwrap().mesh.is_empty());
        assert!(render_plain_files(vec![]).unwrap().mesh.is_empty());
    }

    #[test]
    fn line_col_handles_unicode() {
        assert_eq!(line_col("é\nab", 4), (2, 2));
    }

    fn volume_of(files: Vec<SourceFile>) -> f64 {
        render_plain_files(files).unwrap().mesh.volume()
    }

    #[test]
    fn the_memory_forgets_the_oldest_by_count_and_by_weight() {
        let mut m: Lru<u32> = Lru::new(3, 100);
        for k in 0..3u64 {
            m.put(k, Arc::new(k as u32), 10);
        }
        assert_eq!(m.len(), 3);
        m.get(0); // 0 is now the newest
        m.put(3, Arc::new(3), 10);
        assert!(m.get(1).is_none(), "the oldest went");
        assert!(m.get(0).is_some() && m.get(2).is_some() && m.get(3).is_some());
        m.put(9, Arc::new(9), 95); // too heavy to keep company
        assert_eq!(m.len(), 1);
        assert!(m.get(9).is_some());
        m.put(9, Arc::new(10), 5); // the same key replaces
        assert_eq!(*m.get(9).unwrap(), 10);
        assert_eq!(m.len(), 1);
    }

    #[test]
    fn what_a_file_made_is_remembered_and_follows_its_text() {
        let a = file("keep-a.scad", "cube([2, 2, 2]);");
        assert!((volume_of(vec![a.clone()]) - 8.0).abs() < 1e-6);
        assert!(locked(file_memory()).get(file_key(&a)).is_some(), "kept after the render");
        let edited = file("keep-a.scad", "cube([3, 3, 3]);");
        assert_ne!(file_key(&a), file_key(&edited));
        assert!((volume_of(vec![edited]) - 27.0).abs() < 1e-6);
        assert!((volume_of(vec![a]) - 8.0).abs() < 1e-6, "the old text still gives the old model");
    }

    #[test]
    fn the_union_of_several_files_is_remembered_and_follows_each_of_them() {
        let a = file("u-a.scad", "cube([2, 2, 2]);");
        let b = file("u-b.scad", "translate([10, 0, 0]) cube([2, 2, 2]);");
        let both = render_plain_files(vec![a.clone(), b.clone()]).unwrap();
        assert_eq!(both.parts.len(), 2);
        assert!((both.mesh.volume() - 16.0).abs() < 1e-6);
        let again = render_plain_files(vec![a.clone(), b.clone()]).unwrap();
        assert!(Arc::ptr_eq(&both.mesh, &again.mesh), "the same union comes back");
        let b2 = file("u-b.scad", "translate([10, 0, 0]) cube([3, 3, 3]);");
        let changed = render_plain_files(vec![a, b2]).unwrap();
        assert!((changed.mesh.volume() - 35.0).abs() < 1e-6);
    }

    #[test]
    fn a_file_with_an_error_is_not_remembered_and_still_fails() {
        let bad = file("e-bad.manifold.js", "\n\nreturn nope();");
        assert!(render_plain_files(vec![bad.clone()]).is_err());
        assert!(locked(file_memory()).get(file_key(&bad)).is_none());
        assert!(render_plain_files(vec![bad]).is_err());
    }

    #[test]
    fn an_overtaken_render_gives_up() {
        let files = vec![file("s-a.scad", "cube(2);")];
        let e = render_on_stack(files.clone(), Arc::new(|| true)).map(|_| ()).unwrap_err();
        assert_eq!(e.message, SUPERSEDED);
        assert!(render_on_stack(files, Arc::new(|| false)).is_ok());
        assert!(render_on_stack(vec![], Arc::new(|| true)).is_ok(), "nothing to do, nothing to give up");
    }

    #[test]
    fn each_preview_render_takes_a_turn() {
        let cache = RenderCache::default();
        let files = vec![file("t-a.scad", "cube(2);")];
        assert!(render_files_latest(files.clone(), &cache).is_ok());
        assert!(render_files_latest(files, &cache).is_ok());
        assert_eq!(cache.1.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_model_is_shaded_once_per_key() {
        let mesh = Mesh {
            verts: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 1.0]],
            tris: vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
        };
        let key = base_key(files_key(&[file("enc.scad", "x")]), "None");
        let first = encoded_model(key, &mesh);
        let second = encoded_model(key, &mesh);
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(*first, encode_model(&mesh));
        assert_ne!(key, base_key(files_key(&[file("enc.scad", "x")]), "Some(cut)"));
    }
}
