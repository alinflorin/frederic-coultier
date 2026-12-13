// the engine macros wrap each body in a closure so `?` can return early
#![allow(clippy::redundant_closure_call)]

mod agent;
mod assets;
mod bvh;
mod checks;
mod engine;
mod hollow;
mod img;
mod insight;
mod layers;
mod library;
mod meshedit;
mod meshtools;
mod project;
mod render;
mod scadlib;
mod shade;
mod slicer;
mod supports;
mod xform;
mod zones;

use std::path::PathBuf;

use serde::Serialize;
use tauri::State;
use tauri::ipc::Response;

use engine::SourceFile;
use meshtools::{Finding, MeshStats, SimplifyReport, SimplifySpec, SprueSpec};
use project::Project;
use render::{RenderCache, RenderFailure};
use supports::{AutoResult, PrintParams, Support, TiltRow};

/// Whether the updater can replace this installation. On Linux only an AppImage can;
/// a .deb or .rpm belongs to the package manager.
#[tauri::command]
fn can_self_update() -> bool {
    !cfg!(target_os = "linux") || std::env::var_os("APPIMAGE").is_some()
}

/// Writes a text file the user picked in a save dialog (the chat's raw log).
#[tauri::command]
fn write_text_file(path: PathBuf, text: String) -> Result<(), String> {
    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
}

/// Writes a file from base64 data (a picture of the viewer) to a path the user picked in a save dialog.
#[tauri::command]
fn write_base64_file(path: PathBuf, data: String) -> Result<(), String> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD.decode(data.trim()).map_err(|e| e.to_string())?;
    std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}

#[tauri::command]
fn open_project(path: PathBuf) -> Result<Project, String> {
    let mut p = project::read_project(&path).map_err(|e| e.to_string())?;
    assets::replace_all(std::mem::take(&mut p.assets));
    Ok(p)
}

/// Starts from no imported meshes (a new project).
#[tauri::command]
fn clear_assets() {
    assets::replace_all([]);
}

/// Meshes imported into the open project.
#[tauri::command]
fn list_assets() -> Vec<assets::AssetInfo> {
    assets::list()
}

/// Reads the STL at `path` into the project and returns the name `import()` should use.
#[tauri::command]
fn import_mesh(path: PathBuf) -> Result<assets::AssetInfo, String> {
    const MAX: u64 = 256 * 1024 * 1024;
    let meta = std::fs::metadata(&path).map_err(|e| e.to_string())?;
    if meta.len() > MAX {
        return Err("this file is too large to import (limit 256 MB)".into());
    }
    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    assets::add_stl(&name, bytes)
}

/// The STL bytes of an imported mesh, for sculpting. Binary reply, to keep megabytes out of JSON.
#[tauri::command]
fn read_asset(name: String) -> Result<Response, String> {
    let bytes = assets::get(&name).ok_or_else(|| format!("no imported mesh named {name}"))?;
    Ok(Response::new(bytes.to_vec()))
}

/// Replaces an imported mesh with its sculpted version. The body is the raw binary STL and the
/// mesh's name travels in the `x-asset-name` header (percent-encoded), so nothing goes through JSON.
#[tauri::command]
fn write_asset(request: tauri::ipc::Request<'_>) -> Result<assets::AssetInfo, String> {
    const MAX: usize = 256 * 1024 * 1024;
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("expected a binary body".into());
    };
    if bytes.len() > MAX {
        return Err("the sculpted mesh is too large (limit 256 MB)".into());
    }
    let name = request
        .headers()
        .get("x-asset-name")
        .and_then(|v| v.to_str().ok())
        .ok_or("missing mesh name")?;
    let name = urlencoding_decode(name);
    assets::replace_stl(&name, bytes.clone())
        .ok_or_else(|| format!("could not store the sculpted mesh {name}"))
}

/// Minimal percent-decoding for the header above (names hold only letters, digits, `.`, `-`, `_`).
fn urlencoding_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Drops an imported mesh from the project. The source is the caller's business.
#[tauri::command]
fn remove_asset(name: String) -> bool {
    assets::remove(&name)
}

/// Saves and returns the path actually written (a `.fc` extension is added if missing).
#[tauri::command]
fn save_project(path: PathBuf, mut project: Project) -> Result<String, String> {
    project.assets = assets::all()
        .into_iter()
        .map(|(n, b)| (n, b.to_vec()))
        .collect();
    project::write_project(&path, &project)
        .map(|p| p.to_string_lossy().into_owned())
        .map_err(|e| e.to_string())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RenderInfo {
    /// Bytes of the model mesh that follows the JSON.
    model_len: usize,
    /// The meshes of the separate parts, after the model, when the project has several.
    parts: Vec<PartInfo>,
    echoes: Vec<String>,
    diagnostics: Vec<render::Diagnostic>,
    ms: u64,
    empty: bool,
}

#[derive(Serialize)]
struct PartInfo {
    file: String,
    len: usize,
}

/// Renders the files of the project (each by its engine) into one model. The reply is binary, to avoid pushing megabytes of
/// mesh through JSON: `u32 LE JSON length | RenderInfo JSON (padded to 4 bytes) | indexed mesh`
/// (see `shade`).
#[tauri::command]
async fn render_project(
    files: Vec<SourceFile>,
    cache: State<'_, RenderCache>,
) -> Result<Response, RenderFailure> {
    let cache = cache.inner().clone();
    // everything on a blocking thread: the shading of a big mesh must not hold up the async runtime either
    tauri::async_runtime::spawn_blocking(move || {
        use rayon::prelude::*;
        let key = render::files_key(&files);
        let rendered = render::render_files_latest(files, &cache)?;
        let empty = rendered.mesh.is_empty();
        let at = std::time::Instant::now();
        // the model and each part are shaded side by side; the model's payload is kept for the print view
        let (mesh, part_meshes) = rayon::join(
            || {
                if empty {
                    std::sync::Arc::new(Vec::new())
                } else {
                    render::encoded_model(render::base_key(key, "None"), &rendered.mesh)
                }
            },
            || rendered.parts.par_iter().map(|(n, m)| (n.clone(), render::encode_model(m))).collect::<Vec<_>>(),
        );
        if std::env::var_os("FC_PERF").is_some() {
            eprintln!("[perf] shading for the preview: {} ms", at.elapsed().as_millis());
        }
        let mut info = serde_json::to_vec(&RenderInfo {
            model_len: mesh.len(),
            parts: part_meshes
                .iter()
                .map(|(n, b)| PartInfo {
                    file: n.clone(),
                    len: b.len(),
                })
                .collect(),
            echoes: rendered.echoes,
            diagnostics: rendered.diagnostics,
            ms: rendered.ms,
            empty,
        })
        .map_err(|e| RenderFailure::new(e.to_string()))?;
        pad4(&mut info);

        let parts_len: usize = part_meshes.iter().map(|(_, b)| b.len()).sum();
        let mut out = Vec::with_capacity(4 + info.len() + mesh.len() + parts_len);
        out.extend_from_slice(&(info.len() as u32).to_le_bytes());
        out.extend_from_slice(&info);
        out.extend_from_slice(&mesh);
        for (_, b) in &part_meshes {
            out.extend_from_slice(b);
        }
        Ok(Response::new(out))
    })
    .await
    .map_err(|e| RenderFailure::new(e.to_string()))?
}

/// Supports to bake into an export, in the model's coordinates.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct PrintSpec {
    params: PrintParams,
    supports: Vec<Support>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MeshReport {
    stats: MeshStats,
    findings: Vec<Finding>,
    simplify: Option<SimplifyReport>,
}

/// Measurements, print checks and (optionally) a dry run of the simplification.
#[tauri::command]
async fn mesh_report(
    files: Vec<SourceFile>,
    simplify: Option<SimplifySpec>,
    checks: Option<checks::CheckOptions>,
    extra: Option<insight::Extra>,
    bed: Option<[f64; 3]>,
    cache: State<'_, RenderCache>,
) -> Result<MeshReport, String> {
    let cache = cache.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mesh = render::mesh_for(&files, &cache).map_err(failure_text)?;
        let stats = meshtools::analyze(&mesh);
        let mut findings = meshtools::validate(&stats, bed.unwrap_or(supports::BED));
        let watertight = stats.triangles > 0
            && stats.open_edges + stats.non_manifold_edges + stats.winding_edges == 0;
        if let Some(o) = checks.filter(|_| watertight) {
            findings.extend(checks::deep_checks(&mesh, &o));
        } else if checks.is_some() && stats.triangles > 0 {
            findings.push(Finding::new("info", "deepSkipped", String::new()));
        }
        if let Some(o) = &extra {
            findings.extend(insight::extra_findings(&mesh, o));
        }
        let simplify = if mesh.is_empty() {
            None
        } else {
            simplify.map(|s| meshtools::simplify(&mesh, &s).1)
        };
        Ok(MeshReport {
            stats,
            findings,
            simplify,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Where the model is broken (open borders, flipped or shared edges, empty triangles), to draw over it.
#[tauri::command]
async fn mesh_health(
    files: Vec<SourceFile>,
    cache: State<'_, RenderCache>,
) -> Result<insight::Health, String> {
    let cache = cache.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mesh = render::mesh_for(&files, &cache).map_err(failure_text)?;
        Ok(insight::health(&mesh))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Wall thickness and slope at the surface point nearest to `point` (model coordinates).
#[tauri::command]
async fn probe_point(
    files: Vec<SourceFile>,
    point: [f64; 3],
    tilt: f64,
    xf: Option<xform::Xf>,
    cache: State<'_, RenderCache>,
) -> Result<insight::SpotProbe, String> {
    let cache = cache.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mesh = render::mesh_for(&files, &cache).map_err(failure_text)?;
        insight::probe(&mesh, point, xform::up_of(tilt, &xf.unwrap_or_default()))
            .ok_or_else(|| "The model is empty.".to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SourceLookup {
    hits: Vec<insight::SourceHit>,
    /// The search hit its limit before it was done.
    truncated: bool,
}

/// Which statements of the OpenSCAD files make the surface at `point` (model coordinates).
#[tauri::command]
async fn locate_source(
    files: Vec<SourceFile>,
    point: [f64; 3],
    tol: Option<f64>,
) -> Result<SourceLookup, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut hits = Vec::new();
        let mut truncated = false;
        // only OpenSCAD files have statements to point at
        for f in files
            .iter()
            .filter(|f| !engine::is_test_file(&f.name) && engine::engine_for(&f.name).is_some_and(|e| e.id() == "scad"))
        {
            let (found, cut) = insight::locate(&f.text, point, tol.unwrap_or(0.05))?;
            truncated |= cut;
            hits.extend(found.into_iter().map(|mut h| {
                h.file = f.name.clone();
                h
            }));
        }
        Ok(SourceLookup { hits, truncated })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Pads JSON with spaces so the binary that follows it starts on a 4-byte boundary
/// (the frontend builds `Float32Array`/`Uint32Array` views over it).
fn pad4(json: &mut Vec<u8>) {
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }
}

fn failure_text(e: RenderFailure) -> String {
    e.message
}

/// Ranks print orientations (tilt about X), best first.
#[tauri::command]
async fn suggest_tilt(
    files: Vec<SourceFile>,
    min: f64,
    max: f64,
    step: f64,
    angle: f64,
    print: PrintParams,
    cache: State<'_, RenderCache>,
) -> Result<Vec<TiltRow>, String> {
    let cache = cache.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mesh = render::mesh_for(&files, &cache).map_err(failure_text)?;
        if mesh.is_empty() {
            return Err("The model is empty.".to_string());
        }
        let mesh = xform::cut_for(&mesh, &print)?;
        Ok(supports::rank_tilts(
            &mesh,
            min,
            max,
            step.max(1.0),
            angle,
            &print,
        ))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The text of a printer or resin settings file on the web (https only, at most 1 MB). Only called on request.
#[tauri::command]
async fn fetch_profile(url: String) -> Result<String, String> {
    library::fetch_text(&url).await
}

/// The best turn about Z (steps of 5 degrees) for the piece on the plate, and the offset that centres it.
#[tauri::command]
async fn arrange_print(
    files: Vec<SourceFile>,
    print: PrintParams,
    cache: State<'_, RenderCache>,
) -> Result<xform::Arranged, String> {
    let cache = cache.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mesh = render::mesh_for(&files, &cache).map_err(failure_text)?;
        let mesh = xform::cut_for(&mesh, &print)?;
        xform::arrange(&mesh, &print).ok_or_else(|| "The model is empty.".to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The printer the slicer engine places supports for (only supports for a printer with a profile are placed).
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct EngineSupports {
    printer: String,
    plate: [f64; 2],
    #[serde(default)]
    sprue: Option<SprueSpec>,
}

/// (Re)generates the automatic supports with the slicer engine (Encrust); `manual` ones are kept.
#[tauri::command]
async fn auto_supports(
    files: Vec<SourceFile>,
    print: PrintParams,
    manual: Vec<Support>,
    next_id: u32,
    engine: EngineSupports,
    zones: Vec<zones::Zone>,
    cache: State<'_, RenderCache>,
) -> Result<AutoResult, String> {
    let cache = cache.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mesh = render::mesh_for(&files, &cache).map_err(failure_text)?;
        let mesh = xform::cut_for(&mesh, &print)?;
        if mesh.is_empty() {
            return Err("The model is empty.".to_string());
        }
        // the slicer engine's own placement (with the sprue stub fused in, so it is held up too), then the zones
        let placed = slicer::engine_supports(
            &mesh,
            &print,
            &manual,
            engine.sprue.as_ref(),
            next_id,
            &engine.printer,
            engine.plate,
        )?;
        Ok(zones::apply_to(placed, &mesh, &zones, xform::up_of(print.tilt, &print.xf)))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The layer preview of the piece as it stands: area of every layer, the islands and, with `layer`, that layer's
/// outline (closed loops of points in the model frame). `supports` are the tips that hold islands up.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct LayerView {
    #[serde(flatten)]
    report: layers::LayerReport,
    outline: Option<Vec<Vec<[f64; 3]>>>,
}

#[tauri::command]
async fn layer_report(
    files: Vec<SourceFile>,
    print: PrintParams,
    supports: Vec<Support>,
    height: f64,
    layer: Option<usize>,
    cache: State<'_, RenderCache>,
) -> Result<LayerView, String> {
    let cache = cache.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        if height.is_nan() || height <= 0.0 {
            return Err("The layer height must be above 0 (pick a resin).".to_string());
        }
        let mesh = render::mesh_for(&files, &cache).map_err(failure_text)?;
        let mesh = xform::cut_for(&mesh, &print)?;
        let spec = layers::LayerSpec::of(&mesh, &print, height).ok_or("The model is empty.")?;
        let tips: Vec<[f64; 3]> = supports.iter().map(|s| [s.x, s.y, s.z]).collect();
        let report = layers::layer_stack(&mesh, &spec, &tips);
        let outline = match layer {
            Some(k) if k >= report.layers => {
                return Err(format!("There are {} layers (0 to {}).", report.layers, report.layers.saturating_sub(1)));
            }
            Some(k) => Some(layers::layer_outline(&mesh, &spec, k)),
            None => None,
        };
        Ok(LayerView { report, outline })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The stop switch of the unit tests that are running (see `engine::part_tests`).
#[derive(Default)]
struct TestStop(std::sync::Arc<std::sync::atomic::AtomicBool>);

/// The tests each test file has, without running them.
#[tauri::command]
async fn list_tests(files: Vec<SourceFile>) -> Result<Vec<engine::part_tests::TestListing>, String> {
    tauri::async_runtime::spawn_blocking(move || engine::part_tests::list_tests(&files))
        .await
        .map_err(|e| e.to_string())
}

/// Runs the unit tests of the parts: all of them, one file's, or one test (`file` and `name`).
#[tauri::command]
async fn run_tests(
    files: Vec<SourceFile>,
    file: Option<String>,
    name: Option<String>,
    timeout_secs: Option<u64>,
    stop: State<'_, TestStop>,
) -> Result<engine::part_tests::TestReport, String> {
    let stop = stop.0.clone();
    stop.store(false, std::sync::atomic::Ordering::Relaxed);
    let timeout = timeout_secs.map_or(engine::part_tests::DEFAULT_TIMEOUT, std::time::Duration::from_secs);
    tauri::async_runtime::spawn_blocking(move || {
        engine::part_tests::run_tests(&files, &engine::part_tests::TestFilter { file, name }, &stop, timeout)
    })
    .await
    .map_err(|e| e.to_string())
}

/// Stops the unit tests that are running.
#[tauri::command]
fn stop_tests(stop: State<'_, TestStop>) {
    stop.0.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// What the frontend already holds of the last layout: when `key` still matches, the tilted model and
/// sprue are not recomputed or sent again, only the supports (placing one must not redo a 500k-triangle model).
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct HaveLayout {
    key: String,
    zoff: f64,
}

/// Identifies everything the tilted model and sprue depend on (not the supports).
fn layout_key(files: &[SourceFile], print: &PrintParams, sprue: &Option<SprueSpec>) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for f in files {
        f.name.hash(&mut h);
        f.text.hash(&mut h);
    }
    assets::fingerprint().hash(&mut h);
    format!("{print:?}{sprue:?}").hash(&mut h);
    format!("{:x}", h.finish())
}

/// The shaded payload of the model as it stands on the plate. Turning, tilting, scaling or mirroring a piece moves every
/// point by one affine map and leaves the shading as it was, so it is the model's own payload (kept from the last time it
/// was shaded) carried through that map; only a model never shaded, or a payload that cannot be carried, is shaded afresh.
fn layout_model(files_key: u64, mesh: &openrscad_geom::Mesh, print: &PrintParams, zoff: f64) -> Vec<u8> {
    let base = render::encoded_model(render::base_key(files_key, &format!("{:?}", print.cut)), mesh);
    let o = supports::print_point([0.0; 3], print);
    let column = |e: [f64; 3]| {
        let p = supports::print_point(e, print);
        [p[0] - o[0], p[1] - o[1], p[2] - o[2]]
    };
    let (x, y, z) = (column([1.0, 0.0, 0.0]), column([0.0, 1.0, 0.0]), column([0.0, 0.0, 1.0]));
    let lin = [[x[0], y[0], z[0]], [x[1], y[1], z[1]], [x[2], y[2], z[2]]];
    shade::transform(&base, lin, [o[0], o[1], o[2] + zoff])
        .unwrap_or_else(|| render::encode_model(&supports::tilted_model(mesh, print, zoff)))
}

/// The piece as it will be printed. Reply: `u32 LE JSON length | JSON {size, fits, key, modelLen, ...}
/// (padded to 4 bytes) | shaded mesh of the tilted model | shaded mesh of the supports and raft |
/// shaded mesh of the sprue` (empty sections are zero bytes). When `have` matches, the JSON only has
/// `{key, supportsLen}` and the model and sprue sections are left out.
#[tauri::command]
async fn print_layout(
    files: Vec<SourceFile>,
    print: PrintParams,
    supports: Vec<Support>,
    sprue: Option<SprueSpec>,
    have: Option<HaveLayout>,
    cache: State<'_, RenderCache>,
) -> Result<Response, String> {
    let cache = cache.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let key = layout_key(&files, &print, &sprue);
        // the bracing keeps clear of the piece, so it needs the model (cached: no re-render)
        let encode_supports = |model: Option<&openrscad_geom::Mesh>, zoff: f64| {
            if supports.is_empty() { Vec::new() } else { render::encode_flat(&supports::support_mesh(model, &supports, &print, zoff)) }
        };
        let (info, model, sup, sprue_mesh) = match have.filter(|h| h.key == key) {
            Some(h) => {
                let mesh = render::mesh_for(&files, &cache).map_err(failure_text)?;
                let mesh = xform::cut_for(&mesh, &print)?;
                let sup = encode_supports(Some(&mesh), h.zoff);
                (serde_json::json!({ "key": key, "supportsLen": sup.len() }), Vec::new(), sup, Vec::new())
            }
            None => {
                let mesh = render::mesh_for(&files, &cache).map_err(failure_text)?;
                let mesh = xform::cut_for(&mesh, &print)?;
                // show the casting sprue too: stub added as a separate shell, enough for a preview
                let planned = sprue.and_then(|s| meshtools::plan_sprue_at(&mesh, &s));
                let sprue_at = planned.as_ref().map(|p| p.2);
                let stub = planned.map(|(m, _, _)| m);
                let (zoff, frame) = supports::frame(&mesh, &print).ok_or("The model is empty.")?;
                let model = layout_model(render::files_key(&files), &mesh, &print, zoff);
                let sprue_mesh = stub
                    .map(|m| render::encode_flat(&supports::tilted_model(&m, &print, zoff)))
                    .unwrap_or_default();
                let sup = encode_supports(Some(&*mesh), zoff);
                let info = serde_json::json!({
                    "size": frame.size, "fits": frame.fits, "key": key, "modelLen": model.len(), "supportsLen": sup.len(),
                    "zoff": zoff, "sprueAt": sprue_at,
                });
                (info, model, sup, sprue_mesh)
            }
        };
        let mut info = serde_json::to_vec(&info).map_err(|e| e.to_string())?;
        pad4(&mut info);
        let mut out = Vec::with_capacity(4 + info.len() + model.len() + sup.len() + sprue_mesh.len());
        out.extend_from_slice(&(info.len() as u32).to_le_bytes());
        out.extend_from_slice(&info);
        out.extend_from_slice(&model);
        out.extend_from_slice(&sup);
        out.extend_from_slice(&sprue_mesh);
        Ok(Response::new(out))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Exports the model to `path` in `format`: stl-bin, stl-ascii, obj or 3mf.
/// With `print`, the piece is tilted and the supports and raft are baked in.
#[tauri::command]
#[allow(clippy::too_many_arguments)] // Tauri command: one parameter per frontend argument
async fn export_model(
    files: Vec<SourceFile>,
    path: PathBuf,
    format: String,
    print: Option<PrintSpec>,
    simplify: Option<SimplifySpec>,
    sprue: Option<SprueSpec>,
    hollow: Option<hollow::HollowSpec>,
    cut: Option<xform::CutSpec>,
    cache: State<'_, RenderCache>,
) -> Result<(), String> {
    let cache = cache.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut mesh = render::mesh_for(&files, &cache).map_err(|e| e.message)?;
        if mesh.is_empty() {
            return Err("There is nothing to export: the model is empty.".to_string());
        }
        // order: cut, hollow, sprue, simplify, then tilt + supports
        let cut = cut.or(print.as_ref().and_then(|s| s.params.cut));
        let print = print.map(|mut s| {
            s.params.cut = None; // done here, once
            s
        });
        if let Some(c) = cut {
            mesh = std::sync::Arc::new(xform::cut_mesh(&mesh, &c)?);
        }
        let solid = mesh.clone();
        if let Some(spec) = hollow
            && let Some((h, _)) = hollow::hollow(&mesh, &spec)?
        {
            mesh = std::sync::Arc::new(h);
        }
        if let Some(spec) = sprue {
            // placed on the solid piece, where the metal is thickest
            let (stub, _) = meshtools::plan_sprue(&solid, &spec)
                .ok_or("No free spot for a sprue on this piece.")?;
            mesh = std::sync::Arc::new(hollow::fuse(vec![(*mesh).clone(), stub]));
        }
        if let Some(spec) = simplify {
            mesh = std::sync::Arc::new(meshtools::simplify(&mesh, &spec).0);
        }
        if let Some(spec) = print {
            // the orientation always applies; supports and raft are fused in only when there are any
            let placed = if spec.supports.is_empty() {
                let (zoff, _) =
                    supports::frame(&mesh, &spec.params).ok_or("The model is empty.")?;
                supports::tilted_model(&mesh, &spec.params, zoff)
            } else {
                supports::bake(&mesh, &spec.supports, &spec.params).ok_or("The model is empty.")?
            };
            mesh = std::sync::Arc::new(placed);
        }
        let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("model");
        let bytes = render::encode(&format, &mesh, name)
            .ok_or_else(|| format!("unknown export format {format}"))?;
        std::fs::write(&path, bytes).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Hollowing by the slicer engine while slicing.
#[derive(serde::Deserialize)]
struct SliceHollow {
    wall: f64,
    drain: f64,
}

/// What a slice did, for the app and the agent to report.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SliceReport {
    path: String,
    #[serde(flatten)]
    sliced: slicer::Sliced,
    bytes: usize,
}

/// Slices the piece with the slicer engine into a printer file: tilt, supports, sprue and hollowing are applied
/// while slicing. The file's extension is the printer's (`prz`, `goo`, ...), whatever `path` says.
#[tauri::command]
#[allow(clippy::too_many_arguments)] // Tauri command: one parameter per frontend argument
async fn slice_model(
    files: Vec<SourceFile>,
    path: PathBuf,
    print: PrintSpec,
    sprue: Option<SprueSpec>,
    hollow: Option<SliceHollow>,
    printer: slicer::PrinterSpec,
    resin: slicer::ResinSpec,
    overwrite: bool,
    cache: State<'_, RenderCache>,
) -> Result<SliceReport, String> {
    let cache = cache.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mesh = render::mesh_for(&files, &cache).map_err(|e| e.message)?;
        if mesh.is_empty() {
            return Err("There is nothing to slice: the model is empty.".to_string());
        }
        let mut params = print.params;
        let mesh = xform::cut_for(&mesh, &params)?.into_owned();
        params.cut = None; // done here, once
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("model")
            .to_string();
        let sliced = slicer::slice(&slicer::SliceJob {
            name: &name,
            mesh: &mesh,
            params,
            supports: &print.supports,
            sprue,
            hollow: hollow.map(|h| (h.wall, h.drain)),
            printer: &printer,
            resin: &resin,
        })?;
        let target = path.with_extension(&sliced.extension);
        if target.exists() && !overwrite {
            return Err(format!(
                "{} already exists; add --overwrite to replace it",
                target.display()
            ));
        }
        std::fs::write(&target, &sliced.bytes).map_err(|e| e.to_string())?;
        Ok(SliceReport {
            path: target.to_string_lossy().into_owned(),
            bytes: sliced.bytes.len(),
            sliced,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// An app started from a launcher gets a bare PATH, without what the shell's
/// rc files add (nvm, npm globals), so the agent CLIs would not be found.
#[cfg(unix)]
fn adopt_shell_path() {
    use std::process::{Command, Stdio};
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let out = Command::new(shell)
            .args(["-ilc", "printf '<<%s>>' \"$PATH\""])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output();
        let _ = tx.send(out);
    });
    let Ok(Ok(out)) = rx.recv_timeout(std::time::Duration::from_secs(5)) else {
        return;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let Some(shell_path) = text.rsplit_once("<<").and_then(|(_, r)| r.split_once(">>")) else {
        return;
    };
    let mut dirs: Vec<std::path::PathBuf> = std::env::split_paths(shell_path.0).collect();
    if let Some(own) = std::env::var_os("PATH") {
        for d in std::env::split_paths(&own) {
            if !dirs.contains(&d) {
                dirs.push(d);
            }
        }
    }
    if let Ok(joined) = std::env::join_paths(dirs) {
        // SAFETY: runs first thing in `run`, before any other thread exists
        unsafe { std::env::set_var("PATH", joined) };
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(unix)]
    adopt_shell_path();
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_store::Builder::new().build())
        .manage(RenderCache::default())
        .manage(TestStop::default())
        .setup(|app| {
            agent::start(app.handle());
            agent::chat::manage(app.handle());
            Ok(())
        });

    #[cfg(desktop)]
    let builder = builder
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init());

    builder
        .invoke_handler(tauri::generate_handler![
            can_self_update,
            write_text_file,
            write_base64_file,
            clear_assets,
            list_assets,
            import_mesh,
            remove_asset,
            read_asset,
            write_asset,
            slice_model,
            agent::bridge::agent_reply,
            agent::mcp_status,
            agent::mcp_configure,
            agent::connect::mcp_agents,
            agent::kb_search,
            agent::kb_read,
            agent::chat::chat_engines,
            agent::chat::chat_send,
            agent::chat::chat_cancel,
            agent::chat::chat_load,
            agent::chat::chat_save,
            agent::connect::mcp_connect,
            open_project,
            save_project,
            render_project,
            export_model,
            suggest_tilt,
            fetch_profile,
            arrange_print,
            auto_supports,
            layer_report,
            list_tests,
            run_tests,
            stop_tests,
            print_layout,
            mesh_report,
            mesh_health,
            probe_point,
            locate_source
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|_app, event| {
            // a Rhino the renders started is closed with the app
            if let tauri::RunEvent::Exit = event {
                engine::external::shutdown();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use openrscad_geom::Mesh;

    fn params(tilt: f64, xf: xform::Xf, place: [f64; 2]) -> PrintParams {
        PrintParams {
            tilt,
            lift: 3.0,
            tip: 0.2,
            base: 0.8,
            raft: 1.0,
            raft_radius: 3.0,
            brace_gap: 8.0,
            brace_radius: 0.35,
            tower_span: 8.0,
            xf,
            place,
            bed: supports::BED,
            cut: None,
        }
    }

    /// Payloads equal up to float rounding: the same counts and indices, the same numbers.
    fn same(a: &[u8], b: &[u8]) {
        assert_eq!(a.len(), b.len());
        assert_eq!(a[..16], b[..16]);
        let nv = u32::from_le_bytes(a[0..4].try_into().unwrap()) as usize;
        let nt = u32::from_le_bytes(a[4..8].try_into().unwrap()) as usize;
        let f = |s: &[u8], at: usize| f32::from_le_bytes(s[at..at + 4].try_into().unwrap());
        let end = shade::HEADER + nv * 24;
        for at in (16..end).chain(end + nt * 12..a.len()).step_by(4) {
            assert!((f(a, at) - f(b, at)).abs() < 2e-3, "float at {at}: {} vs {}", f(a, at), f(b, at));
        }
        assert_eq!(a[end..end + nt * 12], b[end..end + nt * 12]);
    }

    fn ring() -> Mesh {
        render::render_plain("$fn = 32; rotate_extrude() translate([8, 0]) circle(2);".into()).unwrap().mesh.as_ref().clone()
    }

    #[test]
    fn the_model_on_the_plate_is_the_models_own_shading_carried_over() {
        let mesh = ring();
        let files = vec![SourceFile { name: "layout-ring.scad".into(), text: "ring".into() }];
        let key = render::files_key(&files);
        for (tilt, xf, place) in [
            (30.0, xform::Xf::default(), [0.0, 0.0]),
            (45.0, xform::Xf { spin: 25.0, scale: 1.3, mirror: false }, [4.0, -6.0]),
            (20.0, xform::Xf { spin: 70.0, scale: 0.8, mirror: true }, [-3.0, 2.0]),
        ] {
            let p = params(tilt, xf, place);
            let (zoff, _) = supports::frame(&mesh, &p).unwrap();
            let carried = layout_model(key, &mesh, &p, zoff);
            let direct = render::encode_model(&supports::tilted_model(&mesh, &p, zoff));
            same(&carried, &direct);
        }
    }

    #[test]
    fn a_cut_model_is_shaded_on_its_own_key() {
        let mesh = ring();
        let files = vec![SourceFile { name: "layout-cut.scad".into(), text: "ring".into() }];
        let key = render::files_key(&files);
        let mut p = params(30.0, xform::Xf::default(), [0.0, 0.0]);
        let whole = layout_model(key, &mesh, &p, 0.0);
        p.cut = Some(xform::CutSpec { axis: xform::Axis::Z, at: 0.0, keep: xform::Keep::High });
        let cut = xform::cut_for(&mesh, &p).unwrap();
        let half = layout_model(key, &cut, &p, 0.0);
        assert_ne!(whole.len(), half.len());
    }
}
