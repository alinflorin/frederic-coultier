//! The `fc` commands. Each one turns its arguments into operations on the app (through the
//! [`Bridge`]) and prints the answer as short plain text, to keep the agent's token use low.

use std::path::Path;
use std::time::Duration;

use serde_json::{Map, Value, json};

use super::Out;
use super::catalog::COMMANDS;
use super::images;
use super::parse::{self, Flag, Invocation, Parsed, opt, options, short, switch};
use crate::agent::bridge::Bridge;
use crate::agent::text;

const FAST: Duration = Duration::from_secs(20);
/// Rendering, mesh analysis and support generation can take a while on big models.
const SLOW: Duration = Duration::from_secs(180);
/// How long an edit waits for the preview to re-render before reporting back.
const RENDER_WAIT_MS: u64 = 20_000;

/// What the agent has read of each project file (name -> text as read), for the rule that a file is only
/// changed after it was read and while it is unchanged since. Forgotten when another project opens.
#[derive(Default)]
pub struct Seen(std::sync::Mutex<std::collections::HashMap<String, String>>);

impl Seen {
    fn map(&self) -> std::sync::MutexGuard<'_, std::collections::HashMap<String, String>> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn set(&self, name: &str, text: &str) {
        self.map().insert(name.to_string(), text.to_string());
    }

    fn get(&self, name: &str) -> Option<String> {
        self.map().get(name).cloned()
    }

    pub fn clear(&self) {
        self.map().clear();
    }
}

pub struct Ctx<'a> {
    pub bridge: &'a dyn Bridge,
    pub seen: &'a Seen,
    /// The pictures of the conversation (`img`).
    pub pics: &'a crate::img::Pictures,
    pub kb: &'a super::kb::Source,
}

impl Ctx<'_> {
    async fn op(&self, op: &'static str, args: Value) -> Result<Value, String> {
        self.bridge.call(op, args, FAST).await
    }

    pub(super) async fn slow(&self, op: &'static str, args: Value) -> Result<Value, String> {
        self.bridge.call(op, args, SLOW).await
    }
}

pub(super) fn say(text: impl Into<String>) -> Result<Out, String> {
    Ok(Out {
        text: text.into(),
        images: Vec::new(),
    })
}

/// Runs one command. The error text is what the agent reads, so it says how to continue.
pub async fn run(c: &Ctx<'_>, inv: &Invocation) -> Result<Out, String> {
    let mut words = inv.words.as_slice();
    if words.first().map(String::as_str) == Some("fc") {
        words = &words[1..];
    }
    let Some(first) = words.first() else {
        return Err("empty command; try: help".into());
    };
    let (name, args) = match first.as_str() {
        g @ ("src" | "supports" | "kb" | "library" | "zone" | "img") => match words.get(1) {
            Some(sub) if !sub.starts_with('-') => (format!("{g} {sub}"), &words[2..]),
            _ => return Err(format!("{g} needs a subcommand; try: help {g}")),
        },
        other => (other.to_string(), &words[1..]),
    };
    let stdin = inv.stdin.as_deref();
    // a stray here-document is an easy mistake: say so before changing anything
    if stdin.is_some()
        && !matches!(
            name.as_str(),
            "src new"
        )
    {
        return Err(format!(
            "{name} does not read a here-document (<<EOF); nothing was changed"
        ));
    }
    let result = match name.as_str() {
        "status" => status(c, args).await,
        "get-project-notes" => get_project_notes(c, args).await,
        "new-project" => new_project(c, args).await,
        "open-project" => open_project(c, args).await,
        "import-mesh" => import_mesh(c, args).await,
        "repair-mesh" => repair_mesh(c, args).await,
        "mesh-info" => mesh_info(c, args).await,
        "mesh-probe" => mesh_probe(c, args).await,
        "mesh-sculpt" => mesh_sculpt(c, args).await,
        "mesh-move" => mesh_move(c, args).await,
        "mesh-scale" => mesh_scale(c, args).await,
        "mesh-vertices" => mesh_vertices(c, args).await,
        "mesh-vertex" => mesh_vertex(c, args).await,
        "mesh-refine" => mesh_refine(c, args).await,
        "mesh-undo" => mesh_undo(c, args).await,
        "mesh-ops" => mesh_ops(c, args).await,
        "mesh-drop" => mesh_drop(c, args).await,
        "save-project" | "save" => save_project(c, args).await,
        "history" => history(c, args).await,
        "snapshot" => snapshot(c, args).await,
        "restore" => restore(c, args).await,
        "src cat" => src_cat(c, args).await,
        "src grep" => src_grep(c, args).await,
        "src ls" => src_ls(c, args).await,
        "src new" => src_new(c, args, stdin).await,
        "src rm" => src_rm(c, args).await,
        "src mv" => src_mv(c, args).await,
        "render" => render(c, args).await,
        "shot" => shot(c, args).await,
        "get" => get(c, args).await,
        "set" => set(c, args).await,
        "check" => check(c, args).await,
        "orient" => orient(c, args).await,
        "locate" => locate(c, args).await,
        "measure" => measure(c, args).await,
        "diff-shot" => shot_of(c, args, true).await,
        "img ls" => images::img_ls(c, args).await,
        "img view" => images::img_view(c, args).await,
        "img scale" => images::img_scale(c, args).await,
        "img measure" => images::img_measure(c, args).await,
        "img mask" => images::img_mask(c, args).await,
        "img contour" => images::img_contour(c, args).await,
        "img colors" => images::img_colors(c, args).await,
        "img compare" => images::img_compare(c, args).await,
        "supports ls" => supports_ls(c, args).await,
        "supports auto" => supports_auto(c, args).await,
        "supports add" => supports_add(c, args).await,
        "supports rm" => supports_rm(c, args).await,
        "sprue" => sprue(c, args).await,
        "library ls" => library_ls(c, args).await,
        "library add" => library_add(c, args).await,
        "library rm" => library_rm(c, args).await,
        "zone ls" => zone_ls(c, args).await,
        "zone add" => zone_add(c, args).await,
        "zone rm" => zone_rm(c, args).await,
        "layers" => layers(c, args).await,
        "test" => test(c, args).await,
        "place" => place(c, args).await,
        "arrange" => arrange(c, args).await,
        "cut" => cut(c, args).await,
        "export" => export(c, args).await,
        "slice" => slice(c, args).await,
        "kb search" => kb_search(c, args).await,
        "kb cat" => kb_cat(c, args).await,
        "kb ls" => kb_ls(c, args).await,
        "chime" => chime(c, args).await,
        "help" => help(args),
        other => return Err(format!("unknown command {other:?}; try: help")),
    };
    if result.is_ok() && matches!(name.as_str(), "new-project" | "open-project") {
        c.seen.clear();
    }
    result.map_err(|e| match COMMANDS.iter().find(|c| c.name == name) {
        Some(cmd) => format!("{e}\nusage: {}", cmd.usage),
        None => e,
    })
}

// ---- formatting helpers ----

/// A number without noise: at most 2 decimals, no trailing zeros.
pub(super) fn n(v: f64) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn nums(v: &Value) -> String {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_f64)
                .map(n)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
}

fn size_of(v: &Value) -> String {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_f64)
                .map(n)
                .collect::<Vec<_>>()
                .join("×")
        })
        .unwrap_or_default()
}

fn compact(v: &Value) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| v.to_string())
}

fn expect_no_args(args: &[String]) -> Result<(), String> {
    options(args, NO_FLAGS).and_then(|p| {
        if p.pos.is_empty() {
            Ok(())
        } else {
            Err(format!("unexpected argument {:?}", p.pos[0]))
        }
    })
}

/// One readable paragraph out of a `render.wait` reply.
pub fn render_summary(r: &Value) -> String {
    let status = r["status"].as_str().unwrap_or("unknown");
    let mut lines = Vec::new();
    match status {
        "ok" => {
            let tris = r["triangles"].as_u64().unwrap_or(0);
            if tris == 0 {
                lines.push("render: ok, but the model is empty (no geometry)".to_string());
            } else {
                lines.push(format!(
                    "render: ok, {tris} triangles, {} mm, {} ms",
                    size_of(&r["size"]),
                    r["ms"].as_u64().unwrap_or(0)
                ));
            }
        }
        "error" => {
            let e = &r["error"];
            let at = match (e["line"].as_u64(), e["column"].as_u64()) {
                (Some(l), Some(c)) => format!(" at line {l}, column {c}"),
                (Some(l), None) => format!(" at line {l}"),
                _ => String::new(),
            };
            lines.push(format!(
                "render: FAILED{at}: {}",
                e["message"].as_str().unwrap_or("unknown error")
            ));
        }
        "timeout" => {
            lines.push("render: still running; run `render` again in a moment".to_string())
        }
        "stale" => lines.push("render: out of date (a render is pending)".to_string()),
        other => lines.push(format!("render: {other}")),
    }
    for d in r["diagnostics"].as_array().into_iter().flatten().take(10) {
        let line = d["line"]
            .as_u64()
            .map(|l| format!(" (line {l})"))
            .unwrap_or_default();
        lines.push(format!(
            "- {}{}: {}",
            d["severity"].as_str().unwrap_or("note"),
            line,
            d["message"].as_str().unwrap_or("")
        ));
    }
    let echoes: Vec<&str> = r["echoes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| e.as_str())
        .collect();
    for e in echoes.iter().take(10) {
        lines.push(format!("echo: {e}"));
    }
    if echoes.len() > 10 {
        lines.push(format!("… {} more echo lines", echoes.len() - 10));
    }
    lines.join("\n")
}

// ---- project ----

async fn status(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    expect_no_args(args)?;
    let v = c.op("project.info", json!({})).await?;
    if v["open"] != true {
        return say("no project is open; start one with new-project or open-project");
    }
    let sup = &v["supports"];
    let sp = &v["sprue"];
    let on = |b: &Value| if b == &Value::Bool(true) { "on" } else { "off" };
    let mut l = vec![
        format!(
            "project: {}{}{}",
            v["name"].as_str().unwrap_or("?"),
            if v["unsavedChanges"] == true {
                " (unsaved changes)"
            } else {
                ""
            },
            v["path"]
                .as_str()
                .map(|p| format!("  {p}"))
                .unwrap_or_else(|| "  (never saved)".into())
        ),
        match v["files"].as_array().filter(|f| f.len() > 1) {
            Some(f) => format!(
                "source: {} lines in {} files ({}), preview {}",
                v["sourceLines"],
                f.len(),
                f.iter().filter_map(|x| x["name"].as_str()).collect::<Vec<_>>().join(", "),
                v["preview"].as_str().unwrap_or("?")
            ),
            None => format!(
                "source: {} lines, preview {}",
                v["sourceLines"],
                v["preview"].as_str().unwrap_or("?")
            ),
        },
        format!(
            "material: {} ({}); units: {}",
            v["material"]["metal"].as_str().unwrap_or("?"),
            v["material"]["process"].as_str().unwrap_or("?"),
            v["units"].as_str().unwrap_or("mm")
        ),
        format!("tilt: {}°", n(sup["tilt"].as_f64().unwrap_or(0.0))),
        format!(
            "supports: {}, {} ({} auto, {} manual)",
            on(&sup["enabled"]),
            sup["total"],
            sup["auto"],
            sup["manual"]
        ),
        {
            let z = &v["zones"];
            let (b, f) = (z["block"].as_u64().unwrap_or(0), z["force"].as_u64().unwrap_or(0));
            if b + f == 0 {
                "zones: none".to_string()
            } else {
                format!("zones: {b} no-support, {f} forced-support")
            }
        },
        if sp["enabled"] == true {
            format!(
                "sprue: on, ⌀{} × {} mm, {}",
                n(sp["diameter"].as_f64().unwrap_or(0.0)),
                n(sp["length"].as_f64().unwrap_or(0.0)),
                if sp["at"].is_null() {
                    "automatic spot".to_string()
                } else {
                    format!("at {}", nums(&sp["at"]))
                }
            )
        } else {
            "sprue: off".to_string()
        },
        format!("hollow: {}", on(&v["hollow"]["enabled"])),
    ];
    if let Some(notes) = v["notes"].as_str().filter(|s| !s.trim().is_empty()) {
        l.push(format!("notes: {}", notes.trim()));
    }
    say(l.join("\n"))
}

async fn chime(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    expect_no_args(args)?;
    let v = c.op("app.chime", json!({})).await?;
    if v["played"] == true {
        say("played the chime")
    } else {
        say("the user has turned the sound off; nothing was played")
    }
}

async fn get_project_notes(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    expect_no_args(args)?;
    let v = c.op("project.info", json!({})).await?;
    if v["open"] != true {
        return say("no project is open; start one with new-project or open-project");
    }
    match v["notes"].as_str().filter(|s| !s.trim().is_empty()) {
        Some(notes) => say(notes.trim().to_string()),
        None => say("the project has no notes"),
    }
}

/// The path `save-project` will really write: the app adds `.fc` when the extension is missing.
fn project_file(path: &str) -> std::path::PathBuf {
    let p = Path::new(path);
    if p.extension().and_then(|e| e.to_str()) == Some("fc") {
        return p.to_path_buf();
    }
    let mut name = p.file_name().unwrap_or_default().to_os_string();
    name.push(".fc");
    p.with_file_name(name)
}

async fn new_project(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, NEW_FLAGS)?;
    if let Some(extra) = p.pos.first() {
        return Err(format!("unexpected argument {extra:?}"));
    }
    c.op(
        "project.new",
        json!({ "sample": p.has("sample"), "discard": p.has("discard") }),
    )
    .await?;
    say(if p.has("sample") {
        "ok: new project from the sample ring (not saved yet)"
    } else {
        "ok: new empty project (not saved yet; save it with save-project PATH)"
    })
}

async fn open_project(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, OPEN_FLAGS)?;
    let [path] = p.pos.as_slice() else {
        return Err("give exactly one .fc file path".into());
    };
    let file = Path::new(path);
    if !file.is_absolute() {
        return Err("the path must be absolute".into());
    }
    if file.extension().and_then(|e| e.to_str()) != Some("fc") {
        return Err("project files end in .fc".into());
    }
    if !file.is_file() {
        return Err("that file does not exist".into());
    }
    c.slow(
        "project.open",
        json!({ "path": path, "discard": p.has("discard") }),
    )
    .await?;
    say(format!("ok: opened {path}"))
}

/// Copies an STL into the open project; the model then reaches it with `import("name.stl")`.
fn repair_line(r: &crate::meshtools::RepairReport) -> String {
    let d = |s: &crate::meshtools::MeshStats| {
        format!("open {}, non-manifold {}, winding {}", s.open_edges, s.non_manifold_edges, s.winding_edges)
    };
    format!(
        "repaired: before {} → after {}; {} holes filled ({} triangles), {} duplicate and {} extra non-manifold triangles removed, {} turned around{}",
        d(&r.before),
        d(&r.after),
        r.holes_filled,
        r.hole_triangles,
        r.duplicates_removed,
        r.non_manifold_removed,
        r.flipped,
        if r.inverted { ", turned outward" } else { "" }
    )
}

async fn repair_mesh(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, NO_FLAGS)?;
    let [name] = p.pos.as_slice() else {
        return Err("give exactly one imported file name (see import-mesh)".into());
    };
    if !crate::assets::ops(name).is_empty() {
        return Err(format!("{name} has mesh-* edits (see mesh-ops), and a repair could not be replayed with them. Run `mesh-undo {name} --all`, repair, then redo the edits"));
    }
    let (a, changed) =
        crate::assets::repair(name).ok_or("no imported file has that name")?;
    match (&a.repair, changed) {
        (Some(r), true) => {
            let left = r.after.open_edges + r.after.non_manifold_edges + r.after.winding_edges;
            let tail = match c.slow("assets.changed", json!({})).await {
                Ok(v) => format!("\n{}", render_summary(&v)),
                Err(_) => String::new(),
            };
            say(format!(
                "ok: {} repaired ({} triangles now)\n{}{}{tail}",
                name,
                a.triangles,
                repair_line(r),
                if left > 0 { "\nnot everything could be fixed; check will show what is left" } else { "" }
            ))
        }
        _ => say(format!(
            "nothing changed: {name} is already closed and manifold, or the repair would not have improved it"
        )),
    }
}


// ---- editing an imported mesh ----

fn p3(v: [f64; 3]) -> String {
    format!("{}, {}, {}", n(v[0]), n(v[1]), n(v[2]))
}

/// The one imported file a `mesh-*` command works on, parsed and welded.
fn mesh_of(name: &str) -> Result<openrscad_geom::Mesh, String> {
    let bytes = crate::assets::get(name)
        .ok_or_else(|| format!("no imported file is called {name:?}; import-mesh prints the names"))?;
    let m = crate::meshedit::load(&bytes);
    if m.tris.is_empty() {
        return Err(format!("{name} has no triangles"));
    }
    Ok(m)
}

fn mesh_name(p: &Parsed) -> Result<String, String> {
    p.pos.first().cloned().ok_or_else(|| "give the imported file name first (see import-mesh)".into())
}

/// `--at X,Y,Z` and `--radius R`, or `--all`. The centre is None for `--all` without `--at`.
fn mesh_region(p: &Parsed, allow_all: bool) -> Result<(Option<[f64; 3]>, f64), String> {
    let at = p.value("at").map(parse::point).transpose()?;
    if p.has("all") {
        if !allow_all {
            return Err("--all does not apply to this command".into());
        }
        if p.has("radius") {
            return Err("give --radius or --all, not both".into());
        }
        return Ok((at, f64::INFINITY));
    }
    let radius = p.number("radius")?.ok_or("give --at X,Y,Z and --radius R (mm), where the work happens; see mesh-probe to find a point on the surface")?;
    if radius <= 0.0 {
        return Err("--radius must be above 0".into());
    }
    let at = at.ok_or("give --at X,Y,Z: the centre of the work, in the file's own coordinates")?;
    Ok((Some(at), radius))
}

fn mesh_mirror(p: &Parsed) -> Result<[bool; 3], String> {
    p.value("mirror").map_or(Ok([false; 3]), crate::meshedit::parse_axes)
}

/// Runs `op` on the stored file, records it in the file's operation list, tells the app, and
/// reports what the preview made of it. Nothing is stored when it moved nothing.
async fn mesh_apply(c: &Ctx<'_>, name: &str, op: crate::meshedit::MeshOp, radius: Option<f64>, what: &str) -> Result<Out, String> {
    let mut m = mesh_of(name)?;
    let ran = crate::meshedit::run(&mut m, &op)?;
    let is_refine = matches!(op, crate::meshedit::MeshOp::Refine { .. });
    if ran.moved.vertices == 0 && !is_refine {
        return Err(nothing_moved(radius.unwrap_or(f64::INFINITY)));
    }
    if is_refine && ran.added == 0 {
        return Err("no edge is longer than that in the region (or the triangle limit was reached); nothing was changed".into());
    }
    if m.tris.len() > crate::meshedit::MAX_TRIANGLES {
        return Err(format!(
            "that would make {} triangles, above the limit of {}; nothing was changed. Use a smaller radius or a larger --edge",
            m.tris.len(),
            crate::meshedit::MAX_TRIANGLES
        ));
    }
    let info = crate::assets::push_op(name, op, m.to_binary_stl()).ok_or("could not store the edited mesh")?;
    let steps = crate::assets::ops(name).len();
    let split = if ran.added > 0 { format!(", after adding {} triangles there", ran.added) } else { String::new() };
    let moved = if is_refine { String::new() } else { format!(": {} vertices moved, at most {} mm", ran.moved.vertices, n(ran.moved.max)) };
    let tail = app_render(c).await;
    say(format!(
        "ok: {what}{moved}{split}; step {steps} of {name}, {} triangles now. `mesh-undo {name}` takes it back.\n{tail}",
        info.triangles
    ))
}

/// Tells the app a mesh changed and returns the line about the re-render.
async fn app_render(c: &Ctx<'_>) -> String {
    match c.slow("assets.changed", json!({})).await {
        Ok(r) => render_summary(&r),
        Err(m) => format!("(could not read the render result: {m})"),
    }
}

fn nothing_moved(radius: f64) -> String {
    format!("no vertex lies within {} mm of that point, so nothing was changed. Find a point on the surface with mesh-probe, or use a larger --radius", n(radius))
}

async fn mesh_info(_c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, NO_FLAGS)?;
    let name = mesh_name(&p)?;
    let m = mesh_of(&name)?;
    let s = crate::meshtools::analyze(&m);
    let (lo, hi) = crate::meshedit::bounds(&m).ok_or("empty mesh")?;
    say(format!(
        "{name}: {} triangles, {} vertices, {} shell(s)\nbounds (the file's own coordinates): x {}..{}, y {}..{}, z {}..{}; size {}\nvolume {} mm³, area {} mm²\nopen edges {}, non-manifold {}, winding {} (all 0 is a closed, printable surface; repair-mesh fixes them)",
        s.triangles, s.vertices, s.shells,
        n(lo[0]), n(hi[0]), n(lo[1]), n(hi[1]), n(lo[2]), n(hi[2]), p3(s.size),
        n(s.volume), n(s.area), s.open_edges, s.non_manifold_edges, s.winding_edges
    ))
}

async fn mesh_probe(_c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, MESH_PROBE_FLAGS)?;
    let [name, at] = p.pos.as_slice() else {
        return Err("give the file name and one point: mesh-probe NAME X,Y,Z [--dir X,Y,Z]".into());
    };
    let from = parse::point(at)?;
    let dir = p.value("dir").map(parse::point).transpose()?;
    if dir.is_some_and(|d| d == [0.0; 3]) {
        return Err("--dir must not be 0,0,0".into());
    }
    let m = mesh_of(name)?;
    match crate::meshedit::probe(&m, from, dir) {
        Some(s) if dir.is_some() => say(format!(
            "surface at ({}), {} mm along the ray; outward normal ({})",
            p3(s.point), n(s.dist), p3(s.normal)
        )),
        Some(s) => say(format!(
            "nearest surface vertex ({}), {} mm from the point; outward normal ({})",
            p3(s.point), n(s.dist), p3(s.normal)
        )),
        None => say("the ray hits nothing; give a point outside or inside the mesh and a --dir that points at it"),
    }
}

async fn mesh_sculpt(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    use crate::meshedit::{MeshOp, Mode};
    let p = options(args, MESH_SCULPT_FLAGS)?;
    let [name, mode] = p.pos.as_slice() else {
        return Err("give the file name and a mode: mesh-sculpt NAME draw|inflate|smooth|flatten --at X,Y,Z --radius R".into());
    };
    let m = Mode::parse(mode)?;
    let (at, radius) = mesh_region(&p, true)?;
    let amount = match (p.number("amount")?, m) {
        (Some(a), _) => a,
        (None, Mode::Draw | Mode::Inflate) => {
            return Err("give --amount D: how far to push in mm (negative goes into the surface)".into());
        }
        (None, Mode::Smooth) => 0.5,
        (None, Mode::Flatten) => 0.8,
    };
    let op = MeshOp::Sculpt {
        mode: mode.clone(),
        at: at.unwrap_or([0.0; 3]),
        radius: radius.is_finite().then_some(radius),
        amount,
        dir: p.value("dir").map(parse::point).transpose()?,
        passes: p.number("passes")?.map_or(3, |v| v.clamp(1.0, 50.0) as usize),
        mirror: mesh_mirror(&p)?,
        edge: mesh_edge(&p)?,
        refine: !p.has("no-refine"),
    };
    let word = match m {
        Mode::Draw => "drew",
        Mode::Inflate => "inflated",
        Mode::Smooth => "smoothed",
        Mode::Flatten => "flattened",
    };
    let where_ = if radius.is_infinite() { "the whole mesh".to_string() } else { format!("within {} mm of ({})", n(radius), p3(at.unwrap_or_default())) };
    mesh_apply(c, name, op, Some(radius), &format!("{word} {where_}")).await
}

fn mesh_edge(p: &Parsed) -> Result<Option<f64>, String> {
    match p.number("edge")? {
        Some(e) if e <= 0.0 => Err("--edge must be above 0".into()),
        e => Ok(e),
    }
}

async fn mesh_move(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    use crate::meshedit::MeshOp;
    let p = options(args, MESH_MOVE_FLAGS)?;
    let name = mesh_name(&p)?;
    let (at, radius) = mesh_region(&p, false)?;
    let by = parse::point(p.value("by").ok_or("give --by DX,DY,DZ: how far to pull the patch, in mm")?)?;
    let at = at.unwrap_or_default();
    let falloff = p.value("falloff").map_or(Ok(crate::meshedit::Falloff::Smooth), crate::meshedit::Falloff::parse)?;
    let op = MeshOp::Move { at, radius, by, mirror: mesh_mirror(&p)?, edge: mesh_edge(&p)?, refine: !p.has("no-refine"), falloff };
    mesh_apply(c, &name, op, Some(radius), &format!("pulled the patch around ({}) by ({})", p3(at), p3(by))).await
}

async fn mesh_vertices(_c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, MESH_VERTICES_FLAGS)?;
    let name = mesh_name(&p)?;
    let (at, radius) = mesh_region(&p, false)?;
    let limit = p.number("limit")?.map_or(30, |v| v.clamp(1.0, 100.0) as usize);
    let m = mesh_of(&name)?;
    let (list, total) = crate::meshedit::vertices_near(&m, at.unwrap_or_default(), radius, limit);
    if list.is_empty() {
        return say(format!("no vertex within {} mm of that point; try a larger --radius, or mesh-probe to find the surface", n(radius)));
    }
    let mut out = format!("{total} vertices within {} mm; the {} nearest, nearest first (position | outward normal | distance | longest edge here):", n(radius), list.len());
    for v in &list {
        out.push_str(&format!("\n  ({}) | ({}) | {} | {}", p3(v.point), p3(v.normal), n(v.dist), n(v.edge)));
    }
    out.push_str("\nmove one with mesh-vertex NAME --at X,Y,Z --by DX,DY,DZ (the nearest vertex to the point moves)");
    say(out)
}

async fn mesh_vertex(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    use crate::meshedit::{self as me, MeshOp};
    let p = options(args, MESH_VERTEX_FLAGS)?;
    let name = mesh_name(&p)?;
    let at = parse::point(p.value("at").ok_or("give --at X,Y,Z: a point at or near the vertex (see mesh-vertices)")?)?;
    let m = mesh_of(&name)?;
    let i = me::nearest_vertex(&m, at).ok_or("empty mesh")?;
    let v = m.verts[i];
    let by = match (p.value("by"), p.value("to")) {
        (Some(b), None) => parse::point(b)?,
        (None, Some(t)) => {
            let t = parse::point(t)?;
            [t[0] - v[0], t[1] - v[1], t[2] - v[2]]
        }
        _ => return Err("give --by DX,DY,DZ (how far) or --to X,Y,Z (where it should end up), not both".into()),
    };
    if by == [0.0; 3] {
        return Err("that does not move the vertex".into());
    }
    let snap = ((v[0] - at[0]).powi(2) + (v[1] - at[1]).powi(2) + (v[2] - at[2]).powi(2)).sqrt();
    let op = MeshOp::Vertex { at, by, mirror: mesh_mirror(&p)? };
    let what = format!("moved the vertex at ({}) ({} mm from the point you gave) by ({})", p3(v), n(snap), p3(by));
    mesh_apply(c, &name, op, Some(0.0), &what).await
}

async fn mesh_scale(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    use crate::meshedit::{self as me, MeshOp};
    let p = options(args, MESH_SCALE_FLAGS)?;
    let name = mesh_name(&p)?;
    let (at, radius) = mesh_region(&p, true)?;
    let factor = p.number("factor")?.ok_or("give --factor F: 1.1 grows by 10 %, 0.9 shrinks by 10 %")?;
    if !(0.05..=20.0).contains(&factor) {
        return Err("--factor must be between 0.05 and 20".into());
    }
    let axes = p.value("axis").map_or(Ok([true; 3]), me::parse_axes)?;
    if axes == [false; 3] {
        return Err("--axis needs at least one of x, y, z".into());
    }
    let op = MeshOp::Scale {
        at,
        radius: radius.is_finite().then_some(radius),
        factor,
        axes,
        mirror: mesh_mirror(&p)?,
        edge: mesh_edge(&p)?,
        refine: !p.has("no-refine"),
    };
    let where_ = if radius.is_infinite() { "the whole mesh".to_string() } else { format!("the patch within {} mm of ({})", n(radius), p3(at.unwrap_or_default())) };
    mesh_apply(c, &name, op, Some(radius), &format!("scaled {where_} by {}", n(factor))).await
}

async fn mesh_refine(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    use crate::meshedit::MeshOp;
    let p = options(args, MESH_REFINE_FLAGS)?;
    let name = mesh_name(&p)?;
    let (at, radius) = mesh_region(&p, false)?;
    let edge = mesh_edge(&p)?.ok_or("give --edge L: split triangle edges longer than this many mm")?;
    let at = at.unwrap_or_default();
    let op = MeshOp::Refine { at, radius, edge };
    mesh_apply(c, &name, op, Some(radius), &format!("split the triangles within {} mm of ({}); the shape is unchanged", n(radius), p3(at))).await
}

async fn mesh_ops(_c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, NO_FLAGS)?;
    let name = mesh_name(&p)?;
    mesh_of(&name)?;
    let list = crate::assets::ops(&name);
    if list.is_empty() {
        return say(format!("{name} has no mesh-* edits: it is as imported (or as last sculpted by hand)"));
    }
    let lines: Vec<String> = list.iter().enumerate().map(|(i, o)| format!("{}: {}", i + 1, o.describe())).collect();
    say(format!("{name}: {} step(s) on top of the imported mesh, oldest first\n{}\nmesh-undo takes the last one back, mesh-drop N removes step N and replays the rest", list.len(), lines.join("\n")))
}

pub(super) const MESH_UNDO_FLAGS: &[Flag] = &[switch("all")];

async fn mesh_undo(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, MESH_UNDO_FLAGS)?;
    let name = mesh_name(&p)?;
    let all = p.has("all");
    let info = crate::assets::rewind(&name, |l| {
        if all { l.clear() } else { l.pop(); }
        Ok(())
    })?;
    let left = crate::assets::ops(&name).len();
    let tail = app_render(c).await;
    say(format!("ok: {name} is {} ({} triangles)\n{tail}", if left == 0 { "back as imported".to_string() } else { format!("back to step {left}") }, info.triangles))
}

async fn mesh_drop(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, NO_FLAGS)?;
    let [name, step] = p.pos.as_slice() else {
        return Err("give the file name and the step number: mesh-drop NAME N (see mesh-ops)".into());
    };
    let k: usize = step.parse().map_err(|_| format!("{step:?} is not a step number"))?;
    let info = crate::assets::rewind(name, |l| {
        if k == 0 || k > l.len() {
            return Err(format!("there is no step {k}; the file has {} (see mesh-ops)", l.len()));
        }
        l.remove(k - 1);
        Ok(())
    })?;
    let tail = app_render(c).await;
    say(format!("ok: step {k} of {name} removed and the later ones replayed ({} triangles)\n{tail}", info.triangles))
}

async fn import_mesh(_c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, NO_FLAGS)?;
    let [path] = p.pos.as_slice() else {
        return Err("give exactly one .stl file path".into());
    };
    let file = Path::new(path);
    if !file.is_absolute() {
        return Err("the path must be absolute".into());
    }
    if !file.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("stl")) {
        return Err("only .stl files can be imported".into());
    }
    if !file.is_file() {
        return Err("that file does not exist".into());
    }
    let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let a = crate::assets::add_stl(&name, bytes)?;
    let bounds = a.bounds.map_or(String::new(), |[lo, hi]| {
        format!(
            "\nbounds: x {:.3}..{:.3}, y {:.3}..{:.3}, z {:.3}..{:.3} (the file's own units)",
            lo[0], hi[0], lo[1], hi[1], lo[2], hi[2]
        )
    });
    let fixed = a.repair.as_ref().map_or(String::new(), |r| format!("\n{}", repair_line(r)));
    say(format!(
        "ok: imported as {n} ({t} triangles){bounds}{fixed}\nuse it in the source with: import(\"{n}\"); in a .scad file, or importStl(\"{n}\") in a .manifold.js file\nto remove a section, subtract a shape: difference() {{ import(\"{n}\"); translate([x, y, z]) cube([w, d, h]); }}",
        n = a.name,
        t = a.triangles
    ))
}

async fn save_project(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, SAVE_FLAGS)?;
    let mut a = Map::new();
    match p.pos.as_slice() {
        [] => {
            if p.has("overwrite") {
                return Err("--overwrite only applies when you give a PATH".into());
            }
        }
        [path] => {
            let file = project_file(path);
            if !file.is_absolute() {
                return Err("the path must be absolute".into());
            }
            if !file.parent().is_some_and(Path::is_dir) {
                return Err("that folder does not exist".into());
            }
            if file.exists() && !p.has("overwrite") {
                return Err(format!(
                    "{} already exists; add --overwrite to replace it",
                    file.display()
                ));
            }
            a.insert("path".into(), json!(path));
        }
        _ => return Err("give at most one path".into()),
    }
    let v = c.slow("project.save", Value::Object(a)).await?;
    say(format!("saved {}", v["path"].as_str().unwrap_or("")))
}

// ---- version history ----

async fn history(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    expect_no_args(args)?;
    let v = c.op("history.list", json!({})).await?;
    let list = v["list"].as_array().cloned().unwrap_or_default();
    if list.is_empty() {
        return say("no snapshots yet (one is taken on save and before your first change; `snapshot LABEL` takes one now)");
    }
    let mut l = vec!["id  time  kind  label (newest first)".to_string()];
    for s in &list {
        l.push(format!(
            "{}  {}  {}  {}",
            s["id"].as_str().unwrap_or("?"),
            s["time"].as_str().unwrap_or("?"),
            s["kind"].as_str().unwrap_or("?"),
            s["label"].as_str().unwrap_or("")
        ));
    }
    say(l.join("\n"))
}

async fn snapshot(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, NO_FLAGS)?;
    let v = c
        .op("history.snapshot", json!({ "label": p.pos.join(" ") }))
        .await?;
    say(format!("ok: snapshot {}", v["id"].as_str().unwrap_or("?")))
}

async fn restore(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, NO_FLAGS)?;
    let [id] = p.pos.as_slice() else {
        return Err("give the id of one snapshot (see `history`)".into());
    };
    let v = c.op("history.restore", json!({ "id": id })).await?;
    say(format!(
        "ok: restored {}; the earlier state is in the history as {}",
        v["restored"].as_str().unwrap_or(id),
        v["undo"].as_str().unwrap_or("a snapshot")
    ))
}

// ---- source ----

/// The text of a project file: the one named, or the first that makes geometry.
async fn source(c: &Ctx<'_>, file: Option<&str>) -> Result<String, String> {
    let cur = c.op("source.get", json!({ "file": file })).await?;
    cur["source"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "unexpected reply from the app".into())
}

async fn src_cat(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, SRC_CAT_FLAGS)?;
    let (offset, limit) = match p.pos.as_slice() {
        [] => (None, None),
        [r] => {
            let (a, b) = parse::range(r)?;
            (Some(a), b.map(|b| (b + 1).saturating_sub(a).max(1)))
        }
        _ => return Err("one range at most".into()),
    };
    let (name, src, _) = current(c, p.value("file")).await?;
    c.seen.set(&name, &src);
    say(text::read(&src, offset, limit)?)
}

// ---- knowledge base ----

fn count(p: &Parsed, name: &str, default: usize, max: usize) -> Result<usize, String> {
    Ok(match p.number(name)? {
        Some(v) if v >= 1.0 => (v as usize).min(max),
        Some(_) => return Err(format!("--{name} must be at least 1")),
        None => default,
    })
}

async fn kb_search(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, KB_SEARCH_FLAGS)?;
    if p.pos.is_empty() {
        return Err("give the words to look for".into());
    }
    let query = p.pos.join(" ");
    let (top, per_file) = (count(&p, "top", 5, 50)?, count(&p, "per-file", 2, 20)?);
    let lines = if p.has("full") {
        None
    } else {
        Some(count(&p, "lines", 14, 200)?)
    };
    let index = (c.kb)();
    let wanted = p.value("ext").map(|e| super::kb::exts(Some(e)));
    let dirs: Vec<String> = p
        .values("dir")
        .iter()
        .map(|d| d.trim_matches('/').to_string())
        .collect();
    if let Some(bad) = dirs
        .iter()
        .find(|d| !index.docs.iter().any(|x| &x.sub == *d))
    {
        return Err(format!(
            "no subfolder {bad:?} in the knowledge base; try `kb ls`"
        ));
    }
    use super::kb::{Options, files, render};
    let hits = index.search(&query, &|d| {
        (dirs.is_empty() || dirs.contains(&d.sub))
            && wanted.as_ref().is_none_or(|w| super::kb::has_ext(d, w))
    });
    say(if p.has("files") {
        files(&index, &hits, top)
    } else {
        render(
            &index,
            &hits,
            &query,
            &Options {
                top,
                per_file,
                lines,
            },
        )
    })
}

async fn kb_cat(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, NO_FLAGS)?;
    let (path, range) = match p.pos.as_slice() {
        [f] => (f, None),
        [f, r] => (f, Some(parse::range(r)?)),
        _ => return Err("give a path and, optionally, a line range".into()),
    };
    let index = (c.kb)();
    let doc = super::kb::find(&index.docs, path)?;
    let (offset, limit) = match range {
        Some((a, b)) => (Some(a), b.map(|b| (b + 1).saturating_sub(a).max(1))),
        None => (None, None),
    };
    say(text::read(&doc.lines.join("\n"), offset, limit)?)
}

async fn kb_ls(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    expect_no_args(args)?;
    say(super::kb::list(&(c.kb)().docs))
}

async fn src_grep(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, GREP_FLAGS)?;
    let [pattern] = p.pos.as_slice() else {
        return Err("give exactly one pattern".into());
    };
    let o = text::SearchOptions {
        regex: p.has("regex"),
        ignore_case: p.has("ignore-case"),
        context: p
            .number("context")?
            .map_or(0, |n| n.max(0.0) as usize)
            .min(20),
    };
    say(text::search(&source(c, p.value("file")).await?, pattern, o)?)
}

/// A project file as the app has it: its name, text and revision.
async fn current(c: &Ctx<'_>, file: Option<&str>) -> Result<(String, String, u64), String> {
    let cur = c.op("source.get", json!({ "file": file })).await?;
    let src = cur["source"].as_str().ok_or("unexpected reply from the app")?;
    let name = cur["file"].as_str().or(file).unwrap_or("").to_string();
    Ok((name, src.to_string(), cur["rev"].as_u64().unwrap_or(0)))
}

/// Claude Code's rule for changing a file: it must have been read, and be unchanged since.
fn check_seen(c: &Ctx<'_>, name: &str, now: &str, what: &str) -> Result<(), String> {
    let shown = if name.is_empty() { "the source".to_string() } else { format!("{name:?}") };
    match c.seen.get(name) {
        None => Err(format!("{shown} has not been read yet: read it with `src cat` (fc.read) first, then {what} it")),
        Some(seen) if seen != now => Err(format!(
            "{shown} changed since you read it (the user, or a `set param.*`, changed it): read it again with `src cat` (fc.read), then redo the change"
        )),
        Some(_) => Ok(()),
    }
}

async fn save_source(c: &Ctx<'_>, file: Option<&str>, name: &str, e: &text::Edited, rev: u64) -> Result<(), String> {
    match c.op("source.set", json!({ "file": file, "source": e.source, "expectRev": rev })).await {
        Ok(_) => {
            c.seen.set(name, &e.source);
            Ok(())
        }
        Err(m) if m.starts_with("conflict") => Err("the source changed while you were editing (the user may be typing): read it again with `src cat` (fc.read) and redo the change".into()),
        Err(m) => Err(m),
    }
}

/// `fc.edit`: replaces exact text. OLD must occur once (or `all`), the file must have been read and not changed since.
pub(super) async fn edit_file(c: &Ctx<'_>, file: Option<&str>, old: &str, new: &str, all: bool, wait: bool) -> Result<Out, String> {
    let (name, src, rev) = current(c, file).await?;
    check_seen(c, &name, &src, "edit")?;
    let e = text::edit(&src, old, new, all)?;
    save_source(c, file, &name, &e, rev).await?;
    edit_report(c, &e, wait, true).await
}

/// `fc.write`: writes a whole file. A new name creates it (it needs an engine ending); an existing file with
/// code in it must have been read and not changed since.
pub(super) async fn write_file(c: &Ctx<'_>, file: Option<&str>, content: &str, wait: bool) -> Result<Out, String> {
    let mut t = content.to_string();
    if !t.is_empty() && !t.ends_with('\n') {
        t.push('\n');
    }
    let (name, src, rev) = match current(c, file).await {
        Ok(found) => found,
        Err(_) if file.is_some() => {
            let name = file.unwrap_or_default();
            let v = c.op("files.add", json!({ "name": name, "text": t })).await?;
            let made = v["name"].as_str().unwrap_or(name).to_string();
            c.seen.set(&made, &t);
            return say(format!(
                "ok: created {made} ({})",
                v["engine"].as_str().unwrap_or("no engine: not compiled")
            ));
        }
        Err(e) => return Err(e),
    };
    if !src.trim().is_empty() {
        check_seen(c, &name, &src, "overwrite")?;
    }
    let e = text::Edited {
        delta: text::write(&src, &t),
        first_line: 1,
        last_line: text::line_count(&t).max(1),
        source: t,
    };
    save_source(c, file, &name, &e, rev).await?;
    edit_report(c, &e, wait, false).await
}

async fn edit_report(
    c: &Ctx<'_>,
    e: &text::Edited,
    wait_render: bool,
    snippet: bool,
) -> Result<Out, String> {
    let mut out = format!("ok: +{} −{} lines", e.delta.added, e.delta.removed);
    if snippet {
        let span = e.last_line.saturating_sub(e.first_line) + 1;
        let from = e.first_line.saturating_sub(2).max(1);
        let body = text::read(
            &e.source,
            Some(from),
            Some(span + 4 + (e.first_line - from).saturating_sub(2)),
        )
        .unwrap_or_default();
        out = format!("{out}, now lines {}–{}\n{body}", e.first_line, e.last_line);
    }
    if wait_render {
        match c
            .slow("render.wait", json!({ "timeoutMs": RENDER_WAIT_MS }))
            .await
        {
            Ok(r) => out = format!("{out}\n{}", render_summary(&r)),
            Err(m) => out = format!("{out}\n(could not read the render result: {m})"),
        }
    }
    say(out)
}

pub(super) const NO_FLAGS: &[Flag] = &[];
pub(super) const MESH_PROBE_FLAGS: &[Flag] = &[opt("dir")];
pub(super) const MESH_SCULPT_FLAGS: &[Flag] = &[
    opt("at"),
    opt("radius"),
    switch("all"),
    opt("amount"),
    opt("dir"),
    opt("passes"),
    opt("mirror"),
    opt("edge"),
    switch("no-refine"),
];
pub(super) const MESH_MOVE_FLAGS: &[Flag] = &[
    opt("at"),
    opt("radius"),
    opt("by"),
    opt("falloff"),
    opt("mirror"),
    opt("edge"),
    switch("no-refine"),
];
pub(super) const MESH_VERTICES_FLAGS: &[Flag] = &[opt("at"), opt("radius"), opt("limit")];
pub(super) const MESH_VERTEX_FLAGS: &[Flag] = &[opt("at"), opt("by"), opt("to"), opt("mirror")];
pub(super) const MESH_SCALE_FLAGS: &[Flag] = &[
    opt("at"),
    opt("radius"),
    switch("all"),
    opt("factor"),
    opt("axis"),
    opt("mirror"),
    opt("edge"),
    switch("no-refine"),
];
pub(super) const MESH_REFINE_FLAGS: &[Flag] = &[opt("at"), opt("radius"), opt("edge")];
pub(super) const KB_SEARCH_FLAGS: &[Flag] = &[
    opt("top"),
    opt("dir"),
    opt("per-file"),
    opt("lines"),
    switch("full"),
    switch("files"),
    opt("ext"),
];
pub(super) const WAIT: &[Flag] = &[switch("no-wait")];
/// `--file NAME`: which project file a `src` command is about (default: the first that makes geometry).
const FILE: Flag = short(opt("file"), 'f');
pub(super) const SRC_CAT_FLAGS: &[Flag] = &[FILE];
pub(super) const NEW_FLAGS: &[Flag] = &[switch("sample"), switch("discard")];
pub(super) const OPEN_FLAGS: &[Flag] = &[switch("discard")];
pub(super) const SAVE_FLAGS: &[Flag] = &[switch("overwrite")];
pub(super) const GREP_FLAGS: &[Flag] = &[
    short(switch("regex"), 'E'),
    short(switch("ignore-case"), 'i'),
    short(opt("context"), 'C'),
    FILE,
];
pub(super) const CHECK_FLAGS: &[Flag] = &[switch("deep"), switch("simplify")];
pub(super) const SUPPORTS_ADD_FLAGS: &[Flag] = &[opt("tip")];
pub(super) const SUPPORTS_RM_FLAGS: &[Flag] = &[switch("auto"), switch("manual"), switch("all")];
pub(super) const ZONE_ADD_FLAGS: &[Flag] = &[switch("block"), switch("force"), opt("radius")];
pub(super) const ZONE_RM_FLAGS: &[Flag] = &[switch("all")];
pub(super) const LAYERS_FLAGS: &[Flag] = &[opt("layer")];
pub(super) const TEST_FLAGS: &[Flag] = &[opt("name"), opt("timeout")];
pub(super) const PLACE_FLAGS: &[Flag] = &[opt("x"), opt("y"), switch("reset")];
pub(super) const CUT_FLAGS: &[Flag] = &[opt("axis"), opt("at"), opt("keep"), switch("off")];
pub(super) const SPRUE_FLAGS: &[Flag] = &[
    switch("on"),
    switch("off"),
    opt("diameter"),
    opt("length"),
    opt("at"),
    switch("auto"),
];
pub(super) const SLICE_FLAGS: &[Flag] = &[
    switch("overwrite"),
    switch("supports"),
    switch("no-supports"),
    switch("hollow"),
    switch("no-hollow"),
];
pub(super) const EXPORT_FLAGS: &[Flag] = &[
    opt("format"),
    switch("ascii"),
    switch("overwrite"),
    switch("supports"),
    switch("no-supports"),
    switch("simplify"),
    switch("no-simplify"),
    switch("sprue"),
    switch("no-sprue"),
    switch("hollow"),
    switch("no-hollow"),
];

/// The text for a command: the here-document if there is one, else the positional argument.
fn text_arg(p: &Parsed, at: usize, stdin: Option<&str>) -> Result<String, String> {
    match (stdin, p.pos.get(at)) {
        (Some(s), None) => Ok(s.to_string()),
        (None, Some(t)) => Ok(t.clone()),
        (Some(_), Some(_)) => {
            Err("give the text either as a here-document or as an argument, not both".into())
        }
        (None, None) => Err(
            "no text given: pass it as an argument or as a here-document (<<EOF ... EOF)".into(),
        ),
    }
}

// ---- project files ----

async fn src_ls(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    expect_no_args(args)?;
    let v = c.op("files.list", json!({})).await?;
    let rows = v.as_array().ok_or("unexpected reply from the app")?;
    let mut out = vec!["lines  engine                    file".to_string()];
    for r in rows {
        out.push(format!(
            "{:>5}  {:<24}  {}",
            r["lines"].as_u64().unwrap_or(0),
            r["engine"].as_str().unwrap_or("(none: not compiled)"),
            r["name"].as_str().unwrap_or("?")
        ));
    }
    out.push("all files that have an engine are compiled and joined (union) into the one model".into());
    say(out.join("\n"))
}

async fn src_new(c: &Ctx<'_>, args: &[String], stdin: Option<&str>) -> Result<Out, String> {
    let p = options(args, NO_FLAGS)?;
    let name = p.pos.first().ok_or("give the name of the new file, e.g. stone.manifold.js")?;
    let text = if p.pos.len() > 1 || stdin.is_some() {
        Some(text_arg(&p, 1, stdin)?)
    } else {
        None
    };
    let v = c.op("files.add", json!({ "name": name, "text": text })).await?;
    say(format!(
        "ok: created {} ({})",
        v["name"].as_str().unwrap_or(name),
        v["engine"].as_str().unwrap_or("no engine: not compiled")
    ))
}

async fn src_rm(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, NO_FLAGS)?;
    let [name] = p.pos.as_slice() else {
        return Err("give the name of the file to remove".into());
    };
    c.op("files.remove", json!({ "name": name })).await?;
    say(format!("ok: removed {name}"))
}

async fn src_mv(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, NO_FLAGS)?;
    let [from, to] = p.pos.as_slice() else {
        return Err("give the old and the new name".into());
    };
    c.op("files.rename", json!({ "from": from, "to": to })).await?;
    say(format!("ok: renamed {from} to {to}"))
}

// ---- render and pictures ----

async fn render(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, WAIT)?;
    if !p.pos.is_empty() {
        return Err(format!("unexpected argument {:?}", p.pos[0]));
    }
    let ms = if p.has("no-wait") { 0 } else { RENDER_WAIT_MS };
    say(render_summary(
        &c.slow("render.wait", json!({ "timeoutMs": ms })).await?,
    ))
}

pub(super) const SHOT_FLAGS: &[Flag] = &[
    opt("view"),
    opt("az"),
    opt("el"),
    opt("zoom"),
    opt("at"),
    switch("ortho"),
    switch("persp"),
    opt("shading"),
    switch("grid"),
    switch("no-grid"),
    switch("axes"),
    switch("no-axes"),
    switch("dims"),
    switch("no-dims"),
    opt("scene"),
    opt("cut"),
    opt("metal"),
    opt("bg"),
    opt("size"),
    switch("findings"),
    switch("annotate"),
    switch("overhang"),
    switch("health"),
    switch("turnaround"),
];

pub(super) const DIFF_FLAGS: &[Flag] = &[
    opt("view"),
    opt("az"),
    opt("el"),
    opt("zoom"),
    opt("at"),
    switch("ortho"),
    switch("persp"),
    opt("shading"),
    opt("scene"),
    opt("cut"),
    opt("metal"),
    opt("bg"),
    opt("size"),
];

fn one_of(flag: &str, value: &str, allowed: &[&str]) -> Result<String, String> {
    let v = value.to_ascii_lowercase();
    if allowed.contains(&v.as_str()) {
        Ok(v)
    } else {
        Err(format!("--{flag} must be one of {}", allowed.join(", ")))
    }
}

async fn shot(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    shot_of(c, args, false).await
}

/// The camera, shading, scene, cut and size options of `shot`, as the arguments of `view.capture`.
pub(super) fn capture_args(p: &Parsed, a: &mut Map<String, Value>) -> Result<(), String> {
    if let Some(v) = p.value("view") {
        a.insert(
            "view".into(),
            json!(one_of(
                "view",
                v,
                &["front", "back", "left", "right", "top", "bottom", "iso"]
            )?),
        );
    }
    for (flag, key) in [("az", "azimuth"), ("el", "elevation"), ("zoom", "zoom")] {
        if let Some(v) = p.number(flag)? {
            a.insert(key.into(), json!(v));
        }
    }
    if let Some(v) = p.number("zoom")?
        && v <= 0.0 {
            return Err("--zoom must be above 0".into());
        }
    if let Some(v) = p.value("at") {
        a.insert("target".into(), json!(parse::point(v)?));
    }
    match (p.has("ortho"), p.has("persp")) {
        (true, true) => return Err("--ortho and --persp contradict each other".into()),
        (true, false) => drop(a.insert("orthographic".into(), json!(true))),
        (false, true) => drop(a.insert("orthographic".into(), json!(false))),
        _ => {}
    }
    if let Some(v) = p.value("shading") {
        a.insert(
            "shading".into(),
            json!(one_of(
                "shading",
                v,
                &["shaded", "edges", "wireframe", "xray"]
            )?),
        );
    }
    for (flag, key) in [("grid", "grid"), ("axes", "axes"), ("dims", "dimensions")] {
        if let Some(b) = p.toggle(flag)? {
            a.insert(key.into(), json!(b));
        }
    }
    if let Some(v) = p.value("scene") {
        a.insert(
            "scene".into(),
            json!(one_of("scene", v, &["model", "print", "supports"])?),
        );
    }
    if let Some(v) = p.value("cut") {
        let parts: Vec<&str> = v.split(':').collect();
        let bad =
            || "--cut looks like z:0.5 or z:0.5:flip (axis x, y or z; position 0 to 1)".to_string();
        let axis = one_of(
            "cut",
            parts.first().copied().unwrap_or(""),
            &["x", "y", "z"],
        )
        .map_err(|_| bad())?;
        let pos: f64 = parts
            .get(1)
            .and_then(|t| t.parse().ok())
            .filter(|p| (0.0..=1.0).contains(p))
            .ok_or_else(bad)?;
        let flip = match parts.get(2) {
            None => false,
            Some(&"flip") => true,
            _ => return Err(bad()),
        };
        a.insert(
            "section".into(),
            json!({ "axis": axis, "position": pos, "flip": flip }),
        );
    }
    if let Some(v) = p.value("metal") {
        a.insert("metal_color".into(), json!(v));
    }
    if let Some(v) = p.value("bg") {
        a.insert("background".into(), json!(v));
    }
    if let Some(v) = p.value("size") {
        let (w, h) = v
            .to_ascii_lowercase()
            .split_once('x')
            .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
            .ok_or("--size looks like 800x600")?;
        if !(16..=2048).contains(&w) || !(16..=2048).contains(&h) {
            return Err("--size must be between 16 and 2048 pixels each way".into());
        }
        a.insert("width".into(), json!(w));
        a.insert("height".into(), json!(h));
    }
    Ok(())
}

/// `shot`, or with `diff` the same picture next to an earlier version (`diff-shot [ID]`).
async fn shot_of(c: &Ctx<'_>, args: &[String], diff: bool) -> Result<Out, String> {
    let p = options(args, if diff { DIFF_FLAGS } else { SHOT_FLAGS })?;
    let mut a = Map::new();
    if diff {
        if p.pos.len() > 1 {
            return Err(format!("unexpected argument {:?}", p.pos[1]));
        }
        a.insert(
            "diff".into(),
            p.pos.first().map_or(json!(true), |id| json!(id)),
        );
    } else if !p.pos.is_empty() {
        return Err(format!("unexpected argument {:?}", p.pos[0]));
    }
    capture_args(&p, &mut a)?;
    for flag in ["findings", "annotate", "overhang", "health", "turnaround"] {
        if p.has(flag) {
            a.insert(flag.into(), json!(true));
        }
    }
    let v = c.slow("view.capture", Value::Object(a)).await?;
    let png = v["png"]
        .as_str()
        .ok_or("the app returned no picture")?
        .to_owned();
    let note = v["note"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(|s| format!(". {s}"))
        .unwrap_or_default();
    // the picture comes first and is exactly what the preview renders; the annotated copy follows it
    let mut images = vec![(png, "image/png".to_string())];
    // current, then what differs, then the earlier version
    for key in ["annotated", "diff", "before"] {
        if let Some(copy) = v[key].as_str() {
            images.push((copy.to_owned(), "image/png".into()));
        }
    }
    let mut text = format!("{}×{} px{note}", v["width"], v["height"]);
    if let Some(f) = v["findings"].as_object() {
        text.push('\n');
        text.push_str(&findings_text(f));
    }
    Ok(Out { text, images })
}

/// The findings of a picture as lines of JSON: the box, then one finding per line (`n` is its pin's number).
fn findings_text(f: &Map<String, Value>) -> String {
    let mut l = vec![format!(
        "findings (JSON, one per line; n is the number of its pin; at = model coordinates in mm; bbox {} mm):",
        size_of(&f["bbox"])
    )];
    for item in f["items"].as_array().into_iter().flatten() {
        let mut o = item.as_object().cloned().unwrap_or_default();
        o.retain(|_, v| !v.is_null());
        l.push(Value::Object(o).to_string());
    }
    if l.len() == 1 {
        l.push("(nothing to report)".into());
    }
    l.join("\n")
}

// ---- settings ----

async fn get(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, NO_FLAGS)?;
    let mut v = c.op("settings.get", json!({})).await?;
    if let Some(path) = p.pos.first() {
        for key in path.split('.') {
            v = v
                .get(key)
                .cloned()
                .ok_or_else(|| format!("no setting {path:?}; try `get` for the whole list"))?;
        }
    }
    say(compact(&v))
}

/// `1.5` and `true` and `null` and `[1,2,3]` are values; anything else is text.
fn value_of(s: &str) -> Value {
    serde_json::from_str(s).unwrap_or_else(|_| Value::String(s.to_string()))
}

async fn set(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, NO_FLAGS)?;
    if p.pos.is_empty() {
        return Err("give at least one KEY=VALUE".into());
    }
    let mut patch = Value::Object(Map::new());
    for kv in &p.pos {
        let (key, val) = kv
            .split_once('=')
            .ok_or_else(|| format!("{kv:?} is not KEY=VALUE"))?;
        let mut node = &mut patch;
        let parts: Vec<&str> = key.split('.').collect();
        for (i, part) in parts.iter().enumerate() {
            let obj = node
                .as_object_mut()
                .ok_or_else(|| format!("{key:?} conflicts with another setting you gave"))?;
            if i + 1 == parts.len() {
                if obj.insert((*part).into(), value_of(val)).is_some() {
                    return Err(format!("{key:?} conflicts with another setting you gave"));
                }
                break;
            }
            node = obj
                .entry(*part)
                .or_insert_with(|| Value::Object(Map::new()));
        }
    }
    let v = c.slow("settings.patch", json!({ "patch": patch })).await?;
    let changed: Vec<&str> = v["changed"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if changed.is_empty() {
        return say("no change (already set)");
    }
    let shown: Vec<String> = changed
        .iter()
        .map(|path| {
            let now = path
                .split('.')
                .try_fold(&v["settings"], |acc, k| acc.get(k))
                .map(compact)
                .unwrap_or_default();
            format!("{path} = {now}")
        })
        .collect();
    say(format!("ok: {}", shown.join(", ")))
}

// ---- analysis ----

async fn check(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, CHECK_FLAGS)?;
    if !p.pos.is_empty() {
        return Err(format!("unexpected argument {:?}", p.pos[0]));
    }
    let v = c
        .slow(
            "analysis.report",
            json!({ "deepChecks": p.has("deep"), "simplifyPreview": p.has("simplify") }),
        )
        .await?;
    let s = &v["stats"];
    let f = |k: &str| s[k].as_f64().unwrap_or(0.0);
    let mut l = vec![
        format!(
            "size {} mm, volume {} mm³, area {} mm², {} triangles, {} shells",
            size_of(&s["size"]),
            n(f("volume")),
            n(f("area")),
            s["triangles"],
            s["shells"]
        ),
        format!(
            "metal: {} g {}",
            n(v["metalGrams"].as_f64().unwrap_or(0.0)),
            v["metal"].as_str().unwrap_or("")
        ),
        format!(
            "open edges {}, non-manifold {}, winding {}, degenerate {}",
            s["openEdges"], s["nonManifoldEdges"], s["windingEdges"], s["degenerate"]
        ),
    ];
    for fd in v["findings"].as_array().into_iter().flatten() {
        let at: Vec<String> = fd["at"]
            .as_array()
            .into_iter()
            .flatten()
            .take(3)
            .map(|p| format!("({})", nums(p)))
            .collect();
        let more = fd["at"].as_array().map_or(0, |a| a.len().saturating_sub(3));
        let detail = fd["detail"]
            .as_str()
            .filter(|d| !d.is_empty())
            .map(|d| format!(": {d}"))
            .unwrap_or_default();
        let vals = fd["vals"]
            .as_array()
            .filter(|a| !a.is_empty())
            .map(|_| format!(" values {}", nums(&fd["vals"])))
            .unwrap_or_default();
        l.push(format!(
            "[{}] {}{}{}{}{}",
            fd["level"].as_str().unwrap_or("?"),
            fd["code"].as_str().unwrap_or("?"),
            detail,
            if at.is_empty() {
                String::new()
            } else {
                format!(" at {}", at.join(" "))
            },
            if more > 0 {
                format!(" +{more} more")
            } else {
                String::new()
            },
            vals
        ));
        if fd["data"].is_object() {
            l.push(format!("    data {}", fd["data"]));
        }
    }
    if let Some(sm) = v["simplify"].as_object() {
        l.push(format!(
            "simplify: {} → {} triangles, volume change {}% — {}",
            sm["before"],
            sm["after"],
            n(sm["volumeChange"].as_f64().unwrap_or(0.0)),
            if sm["accepted"] == true {
                if sm["repaired"] == true {
                    "accepted (the mesh was repaired first)".to_string()
                } else {
                    "accepted".to_string()
                }
            } else {
                format!("rejected ({})", sm["reason"].as_str().unwrap_or("?"))
            }
        ));
    }
    say(l.join("\n"))
}

pub(super) const MEASURE_FLAGS: &[Flag] = &[opt("wall")];

fn vsub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn vdot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn vcross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn vlen(a: [f64; 3]) -> f64 {
    vdot(a, a).sqrt()
}

/// Distance, angle at the middle point and the circle through three points, as text.
fn measure_points(pts: &[[f64; 3]]) -> Vec<String> {
    let at = |p: &[f64; 3]| format!("({})", nums(&json!(p)));
    let mut l = Vec::new();
    for w in pts.windows(2) {
        let d = vsub(w[1], w[0]);
        l.push(format!(
            "{} → {}: {} mm  (Δ {})",
            at(&w[0]),
            at(&w[1]),
            n(vlen(d)),
            nums(&json!(d))
        ));
    }
    if let [a, b, c] = pts {
        let (u, v) = (vsub(*a, *b), vsub(*c, *b));
        let den = vlen(u) * vlen(v);
        if den > 1e-12 {
            let ang = (vdot(u, v) / den).clamp(-1.0, 1.0).acos().to_degrees();
            l.push(format!("angle at the middle point: {}°", n(ang)));
        }
        let (ab, ac) = (vsub(*b, *a), vsub(*c, *a));
        let cr = vcross(ab, ac);
        let c2 = vdot(cr, cr);
        if c2 > 1e-9 * (vdot(ab, ab) * vdot(ac, ac)).max(1.0) {
            let (t1, t2) = (vcross(cr, ab), vcross(ac, cr));
            let (k1, k2) = (vdot(ac, ac) / (2.0 * c2), vdot(ab, ab) / (2.0 * c2));
            let off = [0, 1, 2].map(|i| t1[i] * k1 + t2[i] * k2);
            let r = vlen(off);
            let centre = [0, 1, 2].map(|i| a[i] + off[i]);
            l.push(format!(
                "circle through the three: Ø {} mm (R {}), centre {}; as a ring bore that is EU {} / US {}",
                n(2.0 * r),
                n(r),
                at(&centre),
                n(2.0 * r * std::f64::consts::PI),
                n((2.0 * r - 11.63) / 0.8128)
            ));
        } else {
            l.push("the three points are in a line: no circle".into());
        }
    }
    l
}

async fn measure(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, MEASURE_FLAGS)?;
    let mut l = Vec::new();
    if let Some(w) = p.value("wall") {
        let pt = parse::point(w)?;
        let v = c.slow("analysis.probe", json!({ "point": pt })).await?;
        let thick = v["thickness"]
            .as_f64()
            .map_or("none (the ray never leaves the piece)".to_string(), |t| {
                format!("{} mm", n(t))
            });
        l.push(format!(
            "nearest surface point ({}), {} mm from the point you gave",
            nums(&v["surface"]),
            n(v["offBy"].as_f64().unwrap_or(0.0))
        ));
        l.push(format!(
            "wall thickness straight in: {thick}; normal ({}); {}° from the build direction (0 faces up, 90 is a wall, 180 a ceiling)",
            nums(&v["normal"]),
            n(v["incline"].as_f64().unwrap_or(0.0))
        ));
    }
    match p.pos.len() {
        0 if l.is_empty() => {
            return Err("give 2 or 3 points (X,Y,Z each), or --wall X,Y,Z".into());
        }
        0 => {}
        2 | 3 => {
            let pts: Vec<[f64; 3]> = p.pos.iter().map(|s| parse::point(s)).collect::<Result<_, _>>()?;
            l.extend(measure_points(&pts));
        }
        _ => return Err("give 2 or 3 points".into()),
    }
    say(l.join("\n"))
}

async fn locate(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, NO_FLAGS)?;
    let [at] = p.pos.as_slice() else {
        return Err("give one point: X,Y,Z in model coordinates (mm)".into());
    };
    let point = parse::point(at)?;
    let v = c
        .slow("analysis.locate", json!({ "point": point }))
        .await?;
    let hits: Vec<&Value> = v["hits"].as_array().into_iter().flatten().collect();
    if hits.is_empty() {
        return say(format!(
            "no statement of the source has ({}) on its surface. Check the point is on the piece's surface (model coordinates, as in `check` locations); a spot made by hull(), minkowski() or a boolean of several parts may belong to none of them alone.",
            nums(&json!(point))
        ));
    }
    let mut l = vec![format!(
        "({}) comes from, outermost first (→ marks where it is made):",
        nums(&json!(point))
    )];
    for h in &hits {
        let depth = h["depth"].as_u64().unwrap_or(0) as usize;
        l.push(format!(
            "{}{}line {}: {}",
            "  ".repeat(depth.min(8)),
            if h["leaf"] == true { "→ " } else { "" },
            h["line"],
            h["text"].as_str().unwrap_or("")
        ));
    }
    if v["truncated"] == true {
        l.push("(the search stopped early; the list may be incomplete)".into());
    }
    say(l.join("\n"))
}

async fn orient(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    expect_no_args(args)?;
    let v = c.slow("analysis.tilt", json!({})).await?;
    let cur = v["current"].as_f64().unwrap_or(0.0);
    let mut l = vec![format!(
        "current tilt {}°; best first (tilt, overhang, flat, printed size, fits)",
        n(cur)
    )];
    for r in v["rows"].as_array().into_iter().flatten().take(8) {
        l.push(format!(
            "{:>4}°  {:>8}  {:>8}  {} mm  {}",
            n(r["tilt"].as_f64().unwrap_or(0.0)),
            n(r["overhang"].as_f64().unwrap_or(0.0)),
            n(r["flat"].as_f64().unwrap_or(0.0)),
            size_of(&r["size"]),
            if r["fits"] == true { "fits" } else { "too big" }
        ));
    }
    l.push("apply one with: set printing.tilt=N".into());
    say(l.join("\n"))
}

// ---- supports and sprue ----

async fn supports_ls(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    expect_no_args(args)?;
    let v = c.slow("supports.get", json!({})).await?;
    let mut l = vec![format!(
        "supports {}, tilt {}°, {} total ({} auto, {} manual); printed size {} mm, {} {}",
        if v["enabled"] == true { "on" } else { "off" },
        n(v["tilt"].as_f64().unwrap_or(0.0)),
        v["total"],
        v["auto"],
        v["manual"],
        size_of(&v["printedSize"]),
        if v["fitsPrinter"] == true {
            "fits"
        } else {
            "does NOT fit"
        },
        v["printer"].as_str().unwrap_or("the printer")
    )];
    let list = v["list"].as_array().cloned().unwrap_or_default();
    if !list.is_empty() {
        l.push("id  x  y  z  source (model coordinates, mm)".into());
    }
    for s in list.iter().take(60) {
        l.push(format!(
            "{}  {}  {}  {}  {}",
            s["id"],
            n(s["x"].as_f64().unwrap_or(0.0)),
            n(s["y"].as_f64().unwrap_or(0.0)),
            n(s["z"].as_f64().unwrap_or(0.0)),
            s["source"].as_str().unwrap_or("?")
        ));
    }
    if list.len() > 60 {
        l.push(format!("… {} more", list.len() - 60));
    }
    say(l.join("\n"))
}

async fn supports_auto(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    expect_no_args(args)?;
    let v = c.slow("supports.auto", json!({})).await?;
    let zones = if v["zones"]["count"].as_u64().unwrap_or(0) > 0 {
        format!(
            "; zones: {} removed from no-support zones, {} added in forced ones",
            v["zones"]["removed"], v["zones"]["added"]
        )
    } else {
        String::new()
    };
    say(format!(
        "ok: {} placed by the slicer engine, {} manual kept{zones}; {} supports in total",
        v["added"], v["kept"], v["total"]
    ))
}

// ---- support zones and the layer preview ----

fn zone_line(z: &Value) -> String {
    format!(
        "{:>3}  {:<5} {},{},{}  r {}",
        z["id"].as_u64().unwrap_or(0),
        z["kind"].as_str().unwrap_or("?"),
        n(z["x"].as_f64().unwrap_or(0.0)),
        n(z["y"].as_f64().unwrap_or(0.0)),
        n(z["z"].as_f64().unwrap_or(0.0)),
        n(z["r"].as_f64().unwrap_or(0.0))
    )
}

async fn zone_ls(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    expect_no_args(args)?;
    let v = c.op("zones.get", json!({})).await?;
    let list = v["list"].as_array().cloned().unwrap_or_default();
    if list.is_empty() {
        return say("no zones (`zone add --block X,Y,Z` keeps automatic supports off a spot, `--force` asks for some)");
    }
    let mut l = vec![format!("{} zones (model coordinates, mm)", list.len())];
    l.extend(list.iter().map(zone_line));
    say(l.join("\n"))
}

async fn zone_add(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, ZONE_ADD_FLAGS)?;
    if p.has("block") == p.has("force") {
        return Err("say --block (no automatic supports here) or --force (supports here)".into());
    }
    if p.pos.is_empty() {
        return Err("give one or more centres X,Y,Z on the surface (model coordinates)".into());
    }
    let radius = p.number("radius")?.unwrap_or(1.5);
    if radius <= 0.0 {
        return Err("--radius must be above 0".into());
    }
    let points: Vec<Value> = p
        .pos
        .iter()
        .map(|s| parse::point(s).map(|[x, y, z]| json!({ "x": x, "y": y, "z": z })))
        .collect::<Result<_, _>>()?;
    let kind = if p.has("force") { "force" } else { "block" };
    let v = c.op("zones.add", json!({ "kind": kind, "points": points, "radius": radius })).await?;
    let ids: Vec<String> = v["added"].as_array().into_iter().flatten().map(|i| i.to_string()).collect();
    say(format!(
        "ok: added {kind} zone {}; run `supports auto` to apply {}",
        ids.join(", "),
        if ids.len() > 1 { "them" } else { "it" }
    ))
}

async fn zone_rm(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, ZONE_RM_FLAGS)?;
    let ids: Vec<u32> = p
        .pos
        .iter()
        .map(|s| s.parse().map_err(|_| format!("{s:?} is not a zone id")))
        .collect::<Result<_, _>>()?;
    if ids.is_empty() && !p.has("all") {
        return Err("give zone ids, or --all".into());
    }
    let a = if p.has("all") { json!({ "all": true }) } else { json!({ "ids": ids }) };
    let v = c.op("zones.remove", a).await?;
    say(format!("ok: removed {}, {} left", v["removed"], v["remaining"]))
}

/// Runs the unit tests of the parts (the `NAME.test.<ending>` files) in the app and prints one line per test.
async fn test(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, TEST_FLAGS)?;
    if p.pos.len() > 1 {
        return Err(format!("unexpected argument {:?}", p.pos[1]));
    }
    let mut a = Map::new();
    if let Some(f) = p.pos.first() {
        a.insert("file".into(), json!(f));
    }
    if let Some(s) = p.value("name") {
        a.insert("name".into(), json!(s));
    }
    let secs: u64 = match p.value("timeout") {
        Some(s) => s.parse().ok().filter(|k| *k > 0).ok_or_else(|| format!("--timeout is a number of seconds, not {s:?}"))?,
        None => 120,
    };
    a.insert("timeout".into(), json!(secs));
    let v = c.bridge.call("tests.run", Value::Object(a), Duration::from_secs(secs + 30)).await?;
    let tests = v["tests"].as_array().cloned().unwrap_or_default();
    let mut l: Vec<String> = Vec::new();
    for t in &tests {
        let ok = t["ok"].as_bool().unwrap_or(false);
        l.push(format!(
            "{} {} > {}  ({} ms)",
            if ok { "PASS" } else { "FAIL" },
            t["file"].as_str().unwrap_or("?"),
            t["name"].as_str().unwrap_or("?"),
            t["ms"]
        ));
        if let Some(e) = t["error"].as_str() {
            let at = t["line"].as_u64().map(|k| format!(" (line {k})")).unwrap_or_default();
            l.push(format!("      {}{at}", e.replace('\n', "\n      ")));
        }
    }
    let failed = tests.iter().filter(|t| t["ok"].as_bool() != Some(true)).count();
    if tests.is_empty() {
        l.push("no tests ran: a test file is named after the part it tests, e.g. ring.test.manifold.js tests ring.manifold.js (see `help test`)".into());
    } else {
        l.push(format!("{} tests, {} passed, {failed} failed ({} ms)", tests.len(), tests.len() - failed, v["ms"]));
    }
    if let Some(c) = v["cutShort"].as_str() {
        l.push(format!("run cut short: {c}"));
    }
    for g in v["logs"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        l.push(format!("log: {g}"));
    }
    say(l.join("\n"))
}

async fn layers(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, LAYERS_FLAGS)?;
    if !p.pos.is_empty() {
        return Err(format!("unexpected argument {:?}", p.pos[0]));
    }
    let mut a = Map::new();
    if let Some(s) = p.value("layer") {
        let k: u32 = s.parse().map_err(|_| format!("--layer is a whole number from 0, not {s:?}"))?;
        a.insert("layer".into(), json!(k));
    }
    let v = c.slow("print.layers", Value::Object(a)).await?;
    let islands = v["islands"].as_array().cloned().unwrap_or_default();
    let h = v["height"].as_f64().unwrap_or(0.0);
    let mut l = vec![format!(
        "{} layers of {} mm (empty up to layer {}: the lift), tallest section {} mm² at layer {}",
        v["layers"],
        n(h),
        v["first"],
        n(v["largest"]["area"].as_f64().unwrap_or(0.0)),
        v["largest"]["layer"]
    )];
    l.push(format!(
        "supports {}, {} tips hold islands up",
        if v["supportsOn"] == true { "on" } else { "off (the piece stands as modelled)" },
        v["tips"]
    ));
    if islands.is_empty() {
        l.push("islands: none".into());
    } else {
        l.push(format!("{} islands (layer, printed height, area, where in model coordinates):", islands.len()));
        for i in islands.iter().take(40) {
            l.push(format!(
                "  layer {}  z {} mm  {} mm²  at {}",
                i["layer"],
                n(i["z"].as_f64().unwrap_or(0.0)),
                n(i["area"].as_f64().unwrap_or(0.0)),
                nums(&i["at"])
            ));
        }
        if islands.len() > 40 {
            l.push(format!("  … {} more", islands.len() - 40));
        }
        l.push("add a support under each (`supports add X,Y,Z`) or reorient, then run `layers` again".into());
    }
    if v["layer"].is_object() {
        let y = &v["layer"];
        l.push(format!(
            "layer {}: z {} mm, section {} mm², {} outlines of {} points",
            y["index"],
            n(y["z"].as_f64().unwrap_or(0.0)),
            n(y["area"].as_f64().unwrap_or(0.0)),
            y["loops"],
            y["points"]
        ));
        if !y["bounds"].is_null() {
            l.push(format!("  outline bounds (model coordinates) {} to {}", nums(&y["bounds"]["min"]), nums(&y["bounds"]["max"])));
        }
    }
    say(l.join("\n"))
}

async fn supports_add(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, SUPPORTS_ADD_FLAGS)?;
    if p.pos.is_empty() {
        return Err("give at least one point X,Y,Z".into());
    }
    let tip = p.number("tip")?;
    let points: Vec<Value> = p
        .pos
        .iter()
        .map(|s| parse::point(s).map(|[x, y, z]| json!({ "x": x, "y": y, "z": z, "tip": tip })))
        .collect::<Result<_, _>>()?;
    let v = c.slow("supports.add", json!({ "points": points })).await?;
    let ids: Vec<String> = v["added"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|i| i.to_string())
        .collect();
    let off = if v["enabled"] == true {
        ""
    } else {
        " (supports are off: `set printing.supports.enabled=true` to use them)"
    };
    say(format!("ok: added ids {}{off}", ids.join(", ")))
}

async fn supports_rm(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, SUPPORTS_RM_FLAGS)?;
    let kinds: Vec<&str> = ["auto", "manual", "all"]
        .into_iter()
        .filter(|k| p.has(k))
        .collect();
    let mut a = Map::new();
    if !p.pos.is_empty() {
        let ids: Vec<u32> = p
            .pos
            .iter()
            .map(|s| s.parse().map_err(|_| format!("{s:?} is not a support id")))
            .collect::<Result<_, _>>()?;
        a.insert("ids".into(), json!(ids));
    }
    match kinds.as_slice() {
        [] => {}
        [k] => drop(a.insert("kind".into(), json!(k))),
        _ => return Err("give only one of --auto, --manual, --all".into()),
    }
    if a.is_empty() {
        return Err("give support ids, or --auto, --manual or --all".into());
    }
    let v = c.slow("supports.remove", Value::Object(a)).await?;
    say(format!(
        "ok: removed {}, {} left",
        v["removed"].as_array().map_or(0, Vec::len),
        v["remaining"]
    ))
}

// ---- printer library, placement and cut ----

async fn library_ls(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    expect_no_args(args)?;
    let v = c.op("library.ls", json!({})).await?;
    let mark = |x: &Value| if x["inProject"] == true { "  <- this project" } else { "" };
    let mut l = vec!["printers (`set printing.printer=ID`; * = no slicer profile: fit checks and STL only):".to_string()];
    for p in v["printers"].as_array().into_iter().flatten() {
        l.push(format!(
            "  {}  {}  {} mm{}{}",
            p["id"].as_str().unwrap_or(""),
            p["name"].as_str().unwrap_or(""),
            size_of(&p["bed"]),
            match p["output"].as_str() {
                Some(o) if p["sliceable"] == true => format!("  .{o}"),
                _ if p["sliceable"] == true => "  .?".to_string(),
                _ => "  *".to_string(),
            },
            mark(p)
        ));
    }
    l.push("resins (`set printing.resin.preset=NAME`):".into());
    for r in v["resins"].as_array().into_iter().flatten() {
        let f = |k: &str| n(r[k].as_f64().unwrap_or(0.0));
        l.push(format!(
            "  {}  {} mm, {} s, bottom {} s x{}{}",
            r["name"].as_str().unwrap_or(""),
            f("layerHeight"),
            f("exposure"),
            f("bottomExposure"),
            f("bottomLayers"),
            mark(r)
        ));
    }
    let missing: Vec<&str> = v["projectResinMissing"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !missing.is_empty() {
        l.push(format!("this project's resin still lacks: {}", missing.join(", ")));
    }
    say(l.join("\n"))
}

async fn library_add(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, NO_FLAGS)?;
    if p.pos.len() != 1 {
        return Err("give one https URL of a printer or resin settings file (.toml or .json)".into());
    }
    let v = c.slow("library.add", json!({ "url": p.pos[0] })).await?;
    say(format!(
        "imported {}; use it with `set printing.printer=ID` / `set printing.resin.preset=NAME`",
        v["imported"].as_str().unwrap_or("")
    ))
}

async fn library_rm(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, NO_FLAGS)?;
    if p.pos.is_empty() {
        return Err("give printer ids or resin names (`library ls`)".into());
    }
    let v = c.op("library.rm", json!({ "ids": p.pos })).await?;
    let gone: Vec<&str> = v["removed"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    say(format!("removed {} from the library (projects keep their own copy)", gone.join(", ")))
}

async fn place(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, PLACE_FLAGS)?;
    if !p.pos.is_empty() {
        return Err(format!("unexpected argument {:?}", p.pos[0]));
    }
    let mut a = Map::new();
    if let Some(x) = p.number("x")? {
        a.insert("x".into(), json!(x));
    }
    if let Some(y) = p.number("y")? {
        a.insert("y".into(), json!(y));
    }
    if p.has("reset") {
        a.insert("reset".into(), json!(true));
    }
    let v = c.slow("print.place", Value::Object(a)).await?;
    let (x, y) = (v["place"]["x"].as_f64().unwrap_or(0.0), v["place"]["y"].as_f64().unwrap_or(0.0));
    if v["changed"] == true {
        say(format!("placed at {}, {} mm on the plate", n(x), n(y)))
    } else {
        say(format!(
            "placed at {}, {} mm on the plate (`place --x MM --y MM` moves it, `--reset` puts it back at 0, 0)",
            n(x),
            n(y)
        ))
    }
}

async fn arrange(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    expect_no_args(args)?;
    let v = c.slow("print.arrange", json!({})).await?;
    say(format!(
        "turned {}° about Z and centred it at {}, {} mm: {} mm, {} the {} plate; run `supports auto` again",
        n(v["spin"].as_f64().unwrap_or(0.0)),
        n(v["place"]["x"].as_f64().unwrap_or(0.0)),
        n(v["place"]["y"].as_f64().unwrap_or(0.0)),
        size_of(&v["size"]),
        if v["fits"] == true { "fits" } else { "does NOT fit" },
        v["printer"].as_str().unwrap_or("printer")
    ))
}

async fn cut(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, CUT_FLAGS)?;
    if !p.pos.is_empty() {
        return Err(format!("unexpected argument {:?}", p.pos[0]));
    }
    let mut a = Map::new();
    if p.has("off") {
        a.insert("off".into(), json!(true));
    }
    for k in ["axis", "keep"] {
        if let Some(v) = p.value(k) {
            a.insert(k.into(), json!(v));
        }
    }
    if let Some(v) = p.number("at")? {
        a.insert("at".into(), json!(v));
    }
    let v = c.slow("print.cut", Value::Object(a)).await?;
    let now = if v["cut"].is_null() {
        "no cut: the whole piece is printed".to_string()
    } else {
        format!(
            "cut: keeping the {} side of {} = {} mm (model coordinates)",
            v["cut"]["keep"].as_str().unwrap_or("high"),
            v["cut"]["axis"].as_str().unwrap_or("z"),
            n(v["cut"]["at"].as_f64().unwrap_or(0.0))
        )
    };
    say(if v["changed"] == true && !v["cut"].is_null() { format!("{now}; run `supports auto` again") } else { now })
}

async fn sprue(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, SPRUE_FLAGS)?;
    if !p.pos.is_empty() {
        return Err(format!("unexpected argument {:?}", p.pos[0]));
    }
    let mut a = Map::new();
    match (p.has("on"), p.has("off")) {
        (true, true) => return Err("--on and --off contradict each other".into()),
        (true, false) => drop(a.insert("enabled".into(), json!(true))),
        (false, true) => drop(a.insert("enabled".into(), json!(false))),
        _ => {}
    }
    if let Some(v) = p.number("diameter")? {
        a.insert("diameter".into(), json!(v));
    }
    if let Some(v) = p.number("length")? {
        a.insert("length".into(), json!(v));
    }
    if let Some(v) = p.value("at") {
        a.insert("at".into(), json!(parse::point(v)?));
    }
    if p.has("auto") {
        if p.has("at") {
            return Err("give either --at or --auto, not both".into());
        }
        a.insert("auto".into(), json!(true));
    }
    let v = c.slow("sprue.set", Value::Object(a)).await?;
    if v["enabled"] != true {
        return say("sprue: off");
    }
    let place = if v["at"].is_null() {
        "no spot found".to_string()
    } else {
        format!(
            "at {} ({})",
            nums(&v["at"]),
            if v["manualSpot"] == true {
                "manual"
            } else {
                "automatic"
            }
        )
    };
    let warn = if v["placed"] == false {
        "  — NO FREE SPOT on this piece"
    } else {
        ""
    };
    say(format!(
        "sprue: on, ⌀{} × {} mm, {place}{warn}",
        n(v["diameter"].as_f64().unwrap_or(0.0)),
        n(v["length"].as_f64().unwrap_or(0.0))
    ))
}

// ---- export ----

async fn export(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, EXPORT_FLAGS)?;
    let [path] = p.pos.as_slice() else {
        return Err("give exactly one file path".into());
    };
    let file = Path::new(path);
    let ext = file
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let format = match (p.value("format"), p.has("ascii"), ext.as_str()) {
        (Some(f), _, _) => one_of("format", f, &["stl-bin", "stl-ascii", "obj", "3mf"])?,
        (None, true, "stl") => "stl-ascii".into(),
        (None, _, "stl") => "stl-bin".into(),
        (None, _, "obj") => "obj".into(),
        (None, _, "3mf") => "3mf".into(),
        _ => return Err("cannot tell the format from the file name; end it in .stl, .obj or .3mf, or pass --format".into()),
    };
    let want = if format.starts_with("stl") {
        "stl"
    } else {
        format.as_str()
    };
    if ext != want {
        return Err(format!(
            "the file name must end in .{want} for format {format}"
        ));
    }
    if !file.is_absolute() {
        return Err("the path must be absolute".into());
    }
    if !file.parent().is_some_and(Path::is_dir) {
        return Err("that folder does not exist".into());
    }
    if file.exists() && !p.has("overwrite") {
        return Err("that file already exists; add --overwrite to replace it".into());
    }
    let mut a = Map::new();
    a.insert("path".into(), json!(path));
    a.insert("format".into(), json!(format));
    for key in ["supports", "simplify", "sprue", "hollow"] {
        if let Some(b) = p.toggle(key)? {
            a.insert(key.into(), json!(b));
        }
    }
    let v = c.slow("export.run", Value::Object(a)).await?;
    say(format!(
        "exported {path} ({format}){}",
        if v["supportsBakedIn"] == true {
            ", with supports"
        } else {
            ""
        }
    ))
}

// ---- slice ----

/// Slicing takes a while on a big piece.
const SLICE_WAIT: Duration = Duration::from_secs(600);

async fn slice(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, SLICE_FLAGS)?;
    let [path] = p.pos.as_slice() else {
        return Err("give exactly one file path".into());
    };
    let file = Path::new(path);
    if !file.is_absolute() {
        return Err("the path must be absolute".into());
    }
    if !file.parent().is_some_and(Path::is_dir) {
        return Err("that folder does not exist".into());
    }
    let mut a = Map::new();
    a.insert("path".into(), json!(path));
    a.insert("overwrite".into(), json!(p.has("overwrite")));
    for key in ["supports", "hollow"] {
        if let Some(b) = p.toggle(key)? {
            a.insert(key.into(), json!(b));
        }
    }
    let v = c
        .bridge
        .call("slice.run", Value::Object(a), SLICE_WAIT)
        .await?;
    let notes = v["notes"]
        .as_array()
        .map(|l| {
            l.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("; ")
        })
        .unwrap_or_default();
    say(format!(
        "sliced {} for {}, resin {}: {} support contacts, tilt {}°, {:.1} MB in {} ms{}",
        v["path"].as_str().unwrap_or(path),
        v["printer"].as_str().unwrap_or("the printer"),
        v["resin"].as_str().unwrap_or("?"),
        v["contacts"],
        n(v["tilt"].as_f64().unwrap_or(0.0)),
        v["bytes"].as_f64().unwrap_or(0.0) / 1e6,
        v["ms"],
        if notes.is_empty() {
            String::new()
        } else {
            format!("; {notes}")
        }
    ))
}

// ---- help ----

fn help(args: &[String]) -> Result<Out, String> {
    if args.is_empty() {
        return say(super::reference::overview());
    }
    say(super::reference::entries(&args.join(" "))?)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::agent::bridge::mock::Mock;
    use crate::agent::cli::{Cli, Run};

    type Calls = Vec<(&'static str, Value)>;

    /// A fake app: a source string with a revision, canned answers for the rest.
    struct App {
        mock: Arc<Mock>,
        cli: Cli,
        source: Arc<Mutex<(String, u64)>>,
    }

    fn app(initial: &str) -> App {
        let source = Arc::new(Mutex::new((initial.to_string(), 1u64)));
        let s = source.clone();
        let mock = Mock::new(move |op, args| match op {
            "source.get" => {
                let g = s.lock().unwrap();
                Ok(json!({ "source": g.0, "rev": g.1 }))
            }
            "source.set" => {
                let mut g = s.lock().unwrap();
                if args["expectRev"].as_u64() != Some(g.1) {
                    return Err("conflict: the source changed".into());
                }
                *g = (args["source"].as_str().unwrap().to_string(), g.1 + 1);
                Ok(json!({ "rev": g.1 }))
            }
            "render.wait" => Ok(
                json!({ "status": "ok", "triangles": 120, "size": [10.0, 10.0, 5.0], "ms": 7, "diagnostics": [], "echoes": [] }),
            ),
            "settings.get" => Ok(
                json!({ "printing": { "tilt": 30, "supports": { "enabled": false, "tipRadius": 0.2 } } }),
            ),
            "settings.patch" => Ok(
                json!({ "changed": ["printing.tilt"], "settings": { "printing": { "tilt": 25 } } }),
            ),
            "assets.changed" => Ok(
                json!({ "status": "ok", "triangles": 500, "size": [10.0, 10.0, 5.0], "ms": 9, "diagnostics": [], "echoes": [] }),
            ),
            "app.chime" => Ok(json!({ "played": true })),
            "print.place" => Ok(json!({ "place": { "x": args["x"].as_f64().unwrap_or(0.0), "y": 0.0 }, "changed": args["x"].is_number() })),
            "print.cut" => Ok(json!({ "cut": { "axis": "z", "at": args["at"].as_f64().unwrap_or(1.0), "keep": "high" }, "changed": args["at"].is_number() })),
            "print.arrange" => Ok(json!({ "spin": 90, "place": { "x": -1.5, "y": 2.0 }, "size": [70.0, 20.0, 12.0], "fits": true, "printer": "Test printer" })),
            "library.ls" => Ok(json!({
                "printers": [{ "id": "sonic", "name": "Sonic", "bed": [165.8, 71.3, 170.0], "output": "prz", "sliceable": true, "inProject": true },
                             { "id": "plain", "name": "Plain", "bed": [100.0, 50.0, 100.0], "output": null, "sliceable": false, "inProject": false }],
                "resins": [{ "name": "One", "layerHeight": 0.03, "exposure": 8.0, "bottomExposure": 24.0, "bottomLayers": 25, "inProject": false }],
                "projectResinMissing": ["printing.resin.name"]
            })),
            "project.info" => Ok(json!({
                "open": true, "name": "ring", "path": "/tmp/ring.fc", "unsavedChanges": true, "units": "in", "sourceLines": 3, "preview": "ok",
                "material": { "metal": "silver925", "process": "casting" },
                "supports": { "enabled": true, "total": 4, "auto": 3, "manual": 1, "tilt": 30 },
                "sprue": { "enabled": false }, "hollow": { "enabled": false }, "notes": "EU 54"
            })),
            "project.new" | "project.open" => Ok(json!({})),
            "project.save" => {
                Ok(json!({ "path": args["path"].as_str().unwrap_or("/tmp/ring.fc") }))
            }
            "view.capture" => {
                let mut v = json!({ "png": "AAAA", "width": 800, "height": 600, "note": "Scene: as modelled." });
                if args["annotate"] == true {
                    v["annotated"] = json!("BBBB");
                }
                if !args["diff"].is_null() {
                    v["diff"] = json!("DDDD");
                    v["before"] = json!("EEEE");
                }
                if args["findings"] == true || args["annotate"] == true {
                    v["findings"] = json!({
                        "bbox": [20.5, 2.4, 20.5],
                        "items": [
                            { "n": 1, "level": "warn", "code": "thin", "detail": "1|0.3|2|0.5", "at": [[1.0, 2.0, 3.0]], "values": [0.3] },
                            { "level": "info", "code": "ringFit", "data": { "innerDiameterMm": 17.29 }, "extra": null }
                        ]
                    });
                }
                Ok(v)
            }
            "analysis.probe" => Ok(json!({
                "surface": [1.0, 2.0, 3.0], "offBy": 0.2, "normal": [0.0, 0.0, 1.0], "thickness": 1.6, "incline": 0.0
            })),
            "analysis.locate" => Ok(json!({
                "hits": [
                    { "line": 18, "text": "band();", "depth": 0, "leaf": false },
                    { "line": 13, "text": "cylinder(d = 20);", "depth": 2, "leaf": true }
                ],
                "truncated": false
            })),
            "supports.add" => Ok(json!({ "added": [5, 6], "enabled": true })),
            "supports.remove" => Ok(json!({ "removed": [5], "remaining": 3 })),
            "supports.auto" => Ok(json!({ "added": 3, "kept": 1, "total": 4, "zones": { "count": 2, "removed": 1, "added": 2 } })),
            "zones.get" => Ok(json!({ "list": [{ "id": 1, "x": 1.0, "y": 2.0, "z": 3.0, "r": 1.5, "kind": "block" }] })),
            "zones.add" => Ok(json!({ "added": [2, 3], "total": 3 })),
            "zones.remove" => Ok(json!({ "removed": 1, "remaining": 0 })),
            "tests.run" => {
                let mut tests = vec![json!({ "file": "ring.test.scad", "name": "the asserts hold", "ok": true, "ms": 4 })];
                if args["name"] != "skip-failing" {
                    tests.push(json!({ "file": "ring.test.manifold.js", "name": "size > volume", "ok": false, "ms": 20, "error": "expected 12 to be greater than 30", "line": 7 }));
                }
                Ok(json!({ "tests": tests, "logs": ["ring.test.manifold.js: hello"], "ms": 30, "cutShort": null, "files": [] }))
            }
            "print.layers" => Ok(json!({
                "layers": 400, "first": 40, "height": 0.05, "supportsOn": true, "tips": 4,
                "largest": { "layer": 200, "area": 31.5 },
                "islands": [{ "layer": 120, "z": 6.025, "at": [1.0, 2.0, 3.0], "area": 0.8 }],
                "layer": { "index": 200, "z": 10.025, "area": 31.5, "loops": 2, "points": 120, "bounds": { "min": [0.0, 0.0, 1.0], "max": [5.0, 6.0, 1.0] } }
            })),
            "slice.run" => Ok(
                json!({ "path": args["path"], "printer": "Sonic", "resin": "One", "contacts": 12, "tilt": 30, "bytes": 2_500_000, "ms": 900, "notes": ["sprue added"] }),
            ),
            "sprue.set" => Ok(
                json!({ "enabled": true, "diameter": 2.0, "length": 5.0, "at": [1.0, 2.0, 3.0], "manualSpot": false, "placed": true }),
            ),
            "export.run" => Ok(json!({ "supportsBakedIn": true })),
            other => Err(format!("unexpected op {other}")),
        });
        let pics: Arc<crate::img::Pictures> = Arc::default();
        App {
            cli: Cli::new(mock.clone()).with_pictures(pics.clone()),
            mock,
            source,
        }
    }

    impl App {
        async fn fc(&self, input: &str) -> Run {
            self.cli.run(input).await
        }

        async fn edit(&self, old: &str, new: &str, all: bool) -> Run {
            self.cli.edit_file(None, old, new, all, true).await
        }

        async fn ok(&self, input: &str) -> String {
            let r = self.fc(input).await;
            assert!(r.error.is_none(), "{input:?} failed: {}", r.out.text);
            r.out.text
        }

        async fn err(&self, input: &str) -> String {
            let r = self.fc(input).await;
            assert!(
                r.error.is_some(),
                "{input:?} should fail, printed: {}",
                r.out.text
            );
            r.out.text
        }

        fn src(&self) -> String {
            self.source.lock().unwrap().0.clone()
        }

        fn calls(&self) -> Calls {
            self.mock.calls.lock().unwrap().clone()
        }

        fn last(&self, op: &str) -> Value {
            self.calls()
                .iter()
                .rev()
                .find(|c| c.0 == op)
                .unwrap_or_else(|| panic!("{op} was never called"))
                .1
                .clone()
        }
    }

    #[tokio::test]
    async fn cat_and_grep() {
        let a = app("cube(1);\nsphere(2);\ncylinder(3);\n");
        assert_eq!(a.ok("src cat 2:3").await, "2\tsphere(2);\n3\tcylinder(3);");
        assert!(
            a.ok("fc src cat").await.starts_with("1\tcube(1);"),
            "a leading fc is accepted"
        );
        assert_eq!(
            a.ok("src grep sph").await,
            "2:sphere(2);\n(1 matching lines)"
        );
        assert!(
            a.ok("src grep -E -i -C1 '^SPHERE'")
                .await
                .contains("1-cube(1);")
        );
        assert!(a.err("src grep").await.contains("usage: src grep"));
    }

    #[tokio::test]
    async fn a_file_must_be_read_before_it_is_edited() {
        let a = app("a = 1;\nb = 2;\n");
        let e = a.edit("b = 2;", "b = 3;", false).await;
        assert!(e.error.unwrap().contains("has not been read yet"), "{}", e.out.text);
        assert_eq!(a.src(), "a = 1;\nb = 2;\n");
        a.ok("src cat").await;
        let r = a.edit("b = 2;", "b = 3;", false).await;
        assert!(r.error.is_none(), "{}", r.out.text);
        assert_eq!(a.src(), "a = 1;\nb = 3;\n");
        assert!(r.out.text.starts_with("ok: +1 −1 lines, now lines 2–2"), "{}", r.out.text);
        assert!(
            r.out.text.contains("b = 3;") && r.out.text.contains("render: ok, 120 triangles, 10×10×5 mm, 7 ms"),
            "{}",
            r.out.text
        );
        // the edit leaves the file known: a second edit needs no new read
        assert!(a.edit("a = 1;", "a = 9;", false).await.error.is_none());
        assert_eq!(a.src(), "a = 9;\nb = 3;\n");
    }

    #[tokio::test]
    async fn a_file_changed_since_the_read_must_be_read_again() {
        let a = app("a = 1;\n");
        a.ok("src cat").await;
        a.source.lock().unwrap().0 = "a = 2;\n".into(); // the user typed
        let r = a.edit("a = 2;", "a = 3;", false).await;
        assert!(r.error.unwrap().contains("changed since you read it"), "{}", r.out.text);
        assert_eq!(a.src(), "a = 2;\n");
        a.ok("src cat").await;
        assert!(a.edit("a = 2;", "a = 3;", false).await.error.is_none());
    }

    #[tokio::test]
    async fn edits_need_exact_text_once_or_all() {
        let a = app("x;\nx;\ny;\n");
        a.ok("src cat").await;
        let r = a.edit("x;", "z;", false).await;
        assert!(r.out.text.contains("2 places"), "{}", r.out.text);
        assert!(a.edit("nope", "z;", false).await.error.is_some());
        assert_eq!(a.src(), "x;\nx;\ny;\n");
        assert!(a.edit("x;", "z;", true).await.error.is_none());
        assert_eq!(a.src(), "z;\nz;\ny;\n");
        let no_wait = Cli::new(a.mock.clone()).edit_file(None, "y;", "w;", false, false).await;
        assert!(no_wait.error.unwrap().contains("not been read"), "a new Cli has read nothing");
        let r = a.cli.edit_file(None, "y;", "w;", false, false).await;
        assert!(!r.out.text.contains("render:"), "{}", r.out.text);
    }

    #[tokio::test]
    async fn whole_file_writes_follow_the_same_rule() {
        let a = app("cube(1);\n");
        let r = a.cli.write_file(None, "cube(5);", true).await;
        assert!(r.error.unwrap().contains("not been read"), "code must be read before it is overwritten");
        a.ok("src cat").await;
        let r = a.cli.write_file(None, "cube(5);", true).await;
        assert!(r.error.is_none(), "{}", r.out.text);
        assert_eq!(a.src(), "cube(5);\n");
        assert!(r.out.text.contains("render: ok"));
        // an empty file may be filled without a read
        a.source.lock().unwrap().0 = String::new();
        assert!(a.cli.write_file(None, "x;\n", true).await.error.is_none());
        assert_eq!(a.src(), "x;\n");
    }

    #[tokio::test]
    async fn a_new_project_forgets_what_was_read() {
        let a = app("a;\n");
        a.ok("src cat").await;
        a.ok("new-project").await;
        assert!(a.edit("a;", "b;", false).await.error.unwrap().contains("not been read"));
    }

    #[tokio::test]
    async fn the_source_commands_for_editing_are_gone() {
        let a = app("a;\n");
        for c in ["src edit a b", "src insert 0 x", "src replace 1 x", "src delete 1", "src write x"] {
            assert!(a.err(c).await.contains("unknown command"), "{c}");
        }
    }

    #[tokio::test]
    async fn an_edit_that_loses_the_race_says_to_read_again() {
        let a = app("a;\nb;\n");
        let stale = Mock::new(move |op, _| match op {
            "source.get" => Ok(json!({ "file": "m.scad", "source": "a;\nb;\n", "rev": 1 })),
            "source.set" => Err("conflict: changed".into()),
            _ => Ok(json!({})),
        });
        let cli = Cli::new(stale);
        cli.run("src cat").await;
        let r = cli.edit_file(None, "a;", "x;", false, false).await;
        assert!(r.out.text.contains("read it again"), "{}", r.out.text);
        drop(a);
    }

    #[tokio::test]
    async fn status_is_short_text() {
        let a = app("");
        let out = a.ok("status").await;
        for want in [
            "project: ring (unsaved changes)  /tmp/ring.fc",
            "source: 3 lines, preview ok",
            "material: silver925 (casting); units: in",
            "supports: on, 4 (3 auto, 1 manual)",
            "zones: none",
            "sprue: off",
            "notes: EU 54",
        ] {
            assert!(out.contains(want), "{want:?} missing from\n{out}");
        }
    }

    #[tokio::test]
    async fn chime_asks_the_app_to_play_and_takes_no_arguments() {
        let a = app("");
        assert!(a.ok("chime").await.contains("played"));
        assert_eq!(a.last("app.chime"), json!({}));
        assert!(a.err("chime now").await.contains("unexpected argument"));
    }

    #[tokio::test]
    async fn project_notes_are_printed_alone() {
        let a = app("");
        assert_eq!(a.ok("get-project-notes").await.trim(), "EU 54");
    }

    #[tokio::test]
    async fn project_files() {
        let a = app("");
        a.ok("new-project").await;
        assert_eq!(
            a.last("project.new"),
            json!({ "sample": false, "discard": false })
        );
        a.ok("new-project --sample --discard").await;
        assert_eq!(
            a.last("project.new"),
            json!({ "sample": true, "discard": true })
        );
        assert!(
            a.err("new-project now")
                .await
                .contains("unexpected argument")
        );

        // save: its own file, or a new one
        assert!(a.ok("save-project").await.starts_with("saved"));
        assert_eq!(a.last("project.save"), json!({}));
        assert!(
            a.ok("save").await.starts_with("saved"),
            "`save` still works"
        );
        let dir = std::env::temp_dir();
        let path = dir.join(format!("fc-test-{}.fc", std::process::id())).display().to_string();
        a.ok(&format!("save-project {path}")).await;
        assert_eq!(a.last("project.save"), json!({ "path": path }));

        // a file that exists is not replaced without --overwrite, with or without the extension
        std::fs::write(&path, b"x").unwrap();
        assert!(
            a.err(&format!("save-project {path}"))
                .await
                .contains("--overwrite")
        );
        assert!(
            a.err(&format!("save-project {}", path.trim_end_matches(".fc")))
                .await
                .contains("--overwrite")
        );
        a.ok(&format!("save-project {path} --overwrite")).await;

        // open: path checks happen before the app is asked
        let before = a.calls().len();
        for bad in [
            "open-project",
            "open-project rel.fc",
            "open-project /tmp/ring.stl",
            "open-project /no/such/ring.fc",
            "save-project rel.fc",
            "save-project /no/such/dir/x.fc",
            "save-project --overwrite",
            "save-project a b",
        ] {
            a.err(bad).await;
        }
        assert_eq!(a.calls().len(), before, "{:?}", a.calls());
        a.ok(&format!("open-project {path} --discard")).await;
        assert_eq!(
            a.last("project.open"),
            json!({ "path": path, "discard": true })
        );
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn project_file_adds_the_extension_like_the_app_does() {
        assert_eq!(project_file("/a/ring.fc"), Path::new("/a/ring.fc"));
        assert_eq!(project_file("/a/ring"), Path::new("/a/ring.fc"));
        assert_eq!(project_file("/a/ring.stl"), Path::new("/a/ring.stl.fc"));
    }

    #[tokio::test]
    async fn placement_cut_and_library_commands() {
        let a = app("cube(1);");
        let out = a.ok("place --x 12.5").await;
        assert!(out.contains("placed at 12.5, 0 mm"), "{out}");
        assert_eq!(a.last("print.place"), json!({ "x": 12.5 }));
        let out = a.ok("cut --axis z --at 4 --keep high").await;
        assert!(out.contains("keeping the high side of z = 4") && out.contains("supports auto"), "{out}");
        assert!(a.ok("cut").await.contains("keeping the high side"));
        let out = a.ok("arrange").await;
        assert!(out.contains("turned 90°") && out.contains("fits the Test printer"), "{out}");
        let out = a.ok("library ls").await;
        assert!(out.contains("sonic  Sonic  165.8×71.3×170 mm  .prz  <- this project"), "{out}");
        assert!(out.contains("plain  Plain") && out.contains("  *"), "{out}");
        assert!(out.contains("One  0.03 mm, 8 s, bottom 24 s x25") && out.contains("still lacks: printing.resin.name"), "{out}");
        assert!(a.err("library add").await.contains("one https URL"));
    }

    #[tokio::test]
    async fn settings_get_and_set() {
        let a = app("");
        assert_eq!(
            a.ok("get printing.supports").await,
            r#"{"enabled":false,"tipRadius":0.2}"#
        );
        assert!(a.err("get printing.nope").await.contains("no setting"));
        let out = a.ok("set printing.tilt=25 printing.supports.enabled=true render.metalColor=#d4af37 printing.sprueAt=null printing.sprueAt2=[1,2,3]").await;
        assert!(out.starts_with("ok: printing.tilt = 25"), "{out}");
        assert_eq!(
            a.last("settings.patch"),
            json!({ "patch": { "printing": { "tilt": 25, "supports": { "enabled": true }, "sprueAt": null, "sprueAt2": [1, 2, 3] }, "render": { "metalColor": "#d4af37" } } })
        );
        assert!(a.err("set tilt").await.contains("not KEY=VALUE"));
        assert!(a.err("set a.b=1 a=2").await.contains("conflicts"));
        assert!(a.err("set a=2 a.b=1").await.contains("conflicts"));
        assert!(a.err("set a=1 a=2").await.contains("conflicts"));
    }

    #[tokio::test]
    async fn shot_options_map_to_the_capture_request() {
        let a = app("");
        let r = a.fc("shot --view TOP --az 30 --el=-20 --zoom 2 --at 1,2,3 --ortho --shading xray --grid --no-axes --dims --scene print --cut z:0.5:flip --metal #d4af37 --bg white --size 800x600").await;
        assert!(r.error.is_none(), "{}", r.out.text);
        assert_eq!(r.out.text, "800×600 px. Scene: as modelled.\n(picture #1)");
        assert_eq!(
            r.out.images,
            [("AAAA".to_string(), "image/png".to_string())]
        );
        assert_eq!(
            a.last("view.capture"),
            json!({
                "view": "top", "azimuth": 30.0, "elevation": -20.0, "zoom": 2.0, "target": [1.0, 2.0, 3.0], "orthographic": true,
                "shading": "xray", "grid": true, "axes": false, "dimensions": true, "scene": "print",
                "section": { "axis": "z", "position": 0.5, "flip": true }, "metal_color": "#d4af37", "background": "white",
                "width": 800, "height": 600
            })
        );
        // no options: an empty request, the app keeps the user's view
        a.ok("shot").await;
        assert_eq!(a.last("view.capture"), json!({}));
    }

    #[tokio::test]
    async fn shot_findings_and_pins_come_separately_from_the_picture() {
        let a = app("");
        let r = a.fc("shot --annotate --overhang --health").await;
        assert!(r.error.is_none(), "{}", r.out.text);
        assert_eq!(
            a.last("view.capture"),
            json!({ "annotate": true, "overhang": true, "health": true })
        );
        // the plain picture first, then the copy with the pins
        assert_eq!(
            r.out.images,
            [
                ("AAAA".to_string(), "image/png".to_string()),
                ("BBBB".to_string(), "image/png".to_string())
            ]
        );
        assert!(r.out.text.contains("bbox 20.5×2.4×20.5 mm"), "{}", r.out.text);
        assert!(r.out.text.contains(r#""code":"thin""#), "{}", r.out.text);
        // empty values are left out of the lines
        assert!(!r.out.text.contains("null"), "{}", r.out.text);

        let r = a.fc("shot --findings").await;
        assert_eq!(a.last("view.capture"), json!({ "findings": true }));
        assert_eq!(r.out.images.len(), 1);
        assert!(r.out.text.contains("ringFit"));
    }

    #[tokio::test]
    async fn diff_shot_returns_current_difference_and_earlier() {
        let a = app("");
        let r = a.fc("diff-shot --view top").await;
        assert!(r.error.is_none(), "{}", r.out.text);
        assert_eq!(a.last("view.capture"), json!({ "diff": true, "view": "top" }));
        let imgs: Vec<&str> = r.out.images.iter().map(|i| i.0.as_str()).collect();
        assert_eq!(imgs, ["AAAA", "DDDD", "EEEE"]);
        a.ok("diff-shot snap-3").await;
        assert_eq!(a.last("view.capture"), json!({ "diff": "snap-3" }));
        a.err("diff-shot a b").await;
        a.err("diff-shot --annotate").await; // not an option of diff-shot
        a.ok("shot --scene supports").await;
        assert_eq!(a.last("view.capture"), json!({ "scene": "supports" }));
        a.err("shot --scene bogus").await;
        a.ok("shot --turnaround").await;
        assert_eq!(a.last("view.capture"), json!({ "turnaround": true }));
    }

    #[tokio::test]
    async fn measure_does_the_geometry_and_asks_the_app_for_walls() {
        let a = app("");
        let out = a.ok("measure 0,0,0 3,4,0").await;
        assert!(out.contains("5 mm"), "{out}");
        let out = a.ok("measure 10,0,0 0,10,0 -10,0,0").await;
        assert!(out.contains("Ø 20 mm"), "{out}");
        assert!(out.contains("angle at the middle point: 90°"), "{out}");
        assert!(out.contains("EU 62.83"), "{out}");
        let out = a.ok("measure 0,0,0 1,1,1 2,2,2").await;
        assert!(out.contains("in a line"), "{out}");
        let out = a.ok("measure --wall 1,2,3.2").await;
        assert_eq!(a.last("analysis.probe"), json!({ "point": [1.0, 2.0, 3.2] }));
        assert!(out.contains("wall thickness straight in: 1.6 mm"), "{out}");
        a.err("measure").await;
        a.err("measure 1,2,3").await;
    }


    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn mesh_commands_edit_the_stored_file_and_can_be_undone() {
        let _turn = crate::assets::TEST_TURN.lock().unwrap_or_else(|p| p.into_inner());
        let mut plate = openrscad_geom::Mesh::new();
        for j in 0..=10u32 {
            for i in 0..=10u32 {
                plate.verts.push([i as f64, j as f64, 0.0]);
            }
        }
        for j in 0..10u32 {
            for i in 0..10u32 {
                let at = |i: u32, j: u32| j * 11 + i;
                plate.tris.push([at(i, j), at(i + 1, j), at(i + 1, j + 1)]);
                plate.tris.push([at(i, j), at(i + 1, j + 1), at(i, j + 1)]);
            }
        }
        crate::assets::replace_all([("plate.stl".to_string(), plate.to_binary_stl())]);
        let a = app("");
        let zmax = || {
            let m = crate::meshedit::load(&crate::assets::get("plate.stl").unwrap());
            m.verts.iter().map(|v| v[2]).fold(f64::MIN, f64::max)
        };
        let out = a.ok("mesh-info plate.stl").await;
        assert!(out.contains("200 triangles") && out.contains("x 0..10"), "{out}");
        let out = a.ok("mesh-probe plate.stl 5,5,4 --dir 0,0,-1").await;
        assert!(out.contains("(5, 5, 0)") && out.contains("normal (0, 0, 1)"), "{out}");
        let out = a.ok("mesh-sculpt plate.stl draw --at 5,5,0 --radius 2 --amount 0.5").await;
        assert!(out.contains("drew") && out.contains("render: ok"), "{out}");
        assert!((zmax() - 0.5).abs() < 1e-3, "{}", zmax());
        a.last("assets.changed");
        a.err("mesh-sculpt plate.stl draw --at 50,50,0 --radius 2 --amount 0.5").await;
        a.err("mesh-sculpt plate.stl draw --at 5,5,0 --radius 2").await;
        a.err("mesh-sculpt plate.stl carve --at 5,5,0 --radius 2 --amount 1").await;
        a.err("mesh-sculpt nope.stl smooth --all").await;
        let out = a.ok("mesh-vertices plate.stl --at 5,5,0.5 --radius 1.2 --limit 2").await;
        assert!(out.contains("nearest first") && out.contains("(5, 5, 0.5)"), "{out}");
        a.ok("mesh-vertex plate.stl --at 9.9,0.1,0 --to 10,0,3").await;
        assert!((zmax() - 3.0).abs() < 1e-3, "{}", zmax());
        a.err("mesh-vertex plate.stl --at 1,1,0 --by 0,0,0").await;
        a.err("mesh-vertex plate.stl --at 1,1,0 --by 0,0,1 --to 1,1,1").await;
        a.ok("mesh-undo plate.stl").await;
        a.ok("mesh-move plate.stl --at 5,5,0 --radius 3 --by 0,0,1 --mirror x --falloff linear").await;
        a.ok("mesh-scale plate.stl --all --factor 2 --axis xy").await;
        let out = a.ok("mesh-ops plate.stl").await;
        assert!(out.contains("3 step(s)") && out.contains("1: sculpt draw") && out.contains("3: scale"), "{out}");
        // the list and the starting mesh travel with the project and come back as they were
        let saved: Vec<(String, Vec<u8>)> = crate::assets::all().into_iter().map(|(n, b)| (n, b.to_vec())).collect();
        assert!(saved.iter().any(|(n, _)| n == "plate.stl.base") && saved.iter().any(|(n, _)| n == "plate.stl.ops.json"));
        let now = crate::assets::get("plate.stl").unwrap().to_vec();
        crate::assets::replace_all(saved);
        assert_eq!(crate::assets::ops("plate.stl").len(), 3);
        assert_eq!(crate::assets::get("plate.stl").unwrap().to_vec(), now);
        // a middle step can be removed; the rest is replayed
        a.ok("mesh-drop plate.stl 1").await;
        assert!(zmax() > 1.9 && zmax() < 2.1, "{}", zmax()); // only the move is left (twice: the centre is on the mirror plane); the 0.5 bump is gone
        a.err("mesh-drop plate.stl 9").await;
        a.err("repair-mesh plate.stl").await;
        a.ok("mesh-sculpt plate.stl draw --at 5,5,2 --radius 2 --amount 0.5").await;
        a.ok("mesh-undo plate.stl").await;
        a.ok("mesh-undo plate.stl").await;
        a.ok("mesh-undo plate.stl --all").await;
        assert_eq!(crate::assets::get("plate.stl").unwrap().len(), plate.to_binary_stl().len());
        assert!(zmax().abs() < 1e-6);
        a.err("mesh-undo plate.stl").await;
        crate::assets::replace_all([]);
    }

    #[tokio::test]
    async fn locate_prints_the_chain_and_marks_the_leaf() {
        let a = app("");
        let out = a.ok("locate 3.2,-1.4,7").await;
        assert_eq!(a.last("analysis.locate"), json!({ "point": [3.2, -1.4, 7.0] }));
        assert!(out.contains("line 18: band();"), "{out}");
        assert!(out.contains("→ line 13: cylinder(d = 20);"), "{out}");
        a.err("locate 1,2").await;
        a.err("locate").await;
    }

    #[tokio::test]
    async fn shot_rejects_bad_options_before_asking_the_app() {
        let a = app("");
        for bad in [
            "shot --view sideways",
            "shot --zoom 0",
            "shot --zoom abc",
            "shot --at 1,2",
            "shot --ortho --persp",
            "shot --grid --no-grid",
            "shot --cut q:0.5",
            "shot --cut z:2",
            "shot --cut z:0.5:up",
            "shot --size 10x10",
            "shot --size big",
            "shot --shading glossy",
            "shot extra",
        ] {
            a.err(bad).await;
        }
        assert!(a.calls().is_empty(), "{:?}", a.calls());
    }

    #[tokio::test]
    async fn zones_and_the_layer_preview() {
        let a = app("");
        assert!(a.ok("zone ls").await.contains("  1  block 1,2,3  r 1.5"));
        assert!(a.ok("zone add --force 1,2,3 4,5,6 --radius 2").await.contains("added force zone 2, 3; run `supports auto` to apply them"));
        assert_eq!(
            a.last("zones.add"),
            json!({ "kind": "force", "radius": 2.0, "points": [{ "x": 1.0, "y": 2.0, "z": 3.0 }, { "x": 4.0, "y": 5.0, "z": 6.0 }] })
        );
        a.ok("zone add --block 0,0,0").await;
        assert_eq!(a.last("zones.add")["radius"], json!(1.5));
        assert!(a.ok("zone rm 1").await.contains("removed 1, 0 left"));
        assert_eq!(a.last("zones.remove"), json!({ "ids": [1] }));
        a.ok("zone rm --all").await;
        assert_eq!(a.last("zones.remove"), json!({ "all": true }));
        for bad in ["zone add 1,2,3", "zone add --block --force 1,2,3", "zone add --block", "zone add --block 1,2,3 --radius 0", "zone rm", "zone rm x", "zone"] {
            assert!(!a.err(bad).await.is_empty(), "{bad}");
        }
        let out = a.ok("layers --layer 200").await;
        for want in ["400 layers of 0.05 mm", "tallest section 31.5 mm² at layer 200", "1 islands", "layer 120  z 6.03 mm  0.8 mm²  at 1, 2, 3", "layer 200: z 10.03 mm, section 31.5 mm², 2 outlines of 120 points"] {
            assert!(out.contains(want), "{want:?} missing from\n{out}");
        }
        assert_eq!(a.last("print.layers"), json!({ "layer": 200 }));
        a.ok("layers").await;
        assert_eq!(a.last("print.layers"), json!({}));
        assert!(a.err("layers --layer x").await.contains("whole number"));
    }

    #[tokio::test]
    async fn supports_and_sprue() {
        let a = app("");
        assert!(
            a.ok("supports auto")
                .await
                .contains("3 placed by the slicer engine, 1 manual kept")
        );
        assert!(a.ok("supports auto").await.contains("zones: 1 removed from no-support zones, 2 added in forced ones"));
        assert_eq!(a.last("supports.auto"), json!({}));
        assert!(a.err("supports auto --angle 40").await.contains("angle"));
        assert!(
            a.ok("supports add 1,2,3 4,5,6 --tip 0.3")
                .await
                .contains("added ids 5, 6")
        );
        assert_eq!(
            a.last("supports.add"),
            json!({ "points": [{ "x": 1.0, "y": 2.0, "z": 3.0, "tip": 0.3 }, { "x": 4.0, "y": 5.0, "z": 6.0, "tip": 0.3 }] })
        );
        assert!(a.ok("supports rm 5").await.contains("removed 1, 3 left"));
        assert_eq!(a.last("supports.remove"), json!({ "ids": [5] }));
        a.ok("supports rm --manual").await;
        assert_eq!(a.last("supports.remove"), json!({ "kind": "manual" }));
        for bad in [
            "supports rm",
            "supports rm --auto --all",
            "supports rm x",
            "supports add",
            "supports add 1,2",
            "supports",
            "supports bogus",
        ] {
            a.err(bad).await;
        }
        assert!(
            a.ok("sprue --on --diameter 2.5 --at 1,2,3")
                .await
                .contains("sprue: on, ⌀2 × 5 mm, at 1, 2, 3 (automatic)")
        );
        assert_eq!(
            a.last("sprue.set"),
            json!({ "enabled": true, "diameter": 2.5, "at": [1.0, 2.0, 3.0] })
        );
        a.ok("sprue --auto").await;
        assert_eq!(a.last("sprue.set"), json!({ "auto": true }));
        assert!(a.err("sprue --on --off").await.contains("contradict"));
        assert!(a.err("sprue --at 1,2,3 --auto").await.contains("not both"));
    }

    #[tokio::test]
    async fn export_checks_the_path_before_asking_the_app() {
        let a = app("");
        let existing = std::env::current_exe().unwrap();
        for bad in [
            "export relative.obj".to_string(),
            "export /tmp/model.step".to_string(),
            "export /no/such/dir/model.obj".to_string(),
            "export /tmp/model.obj --format stl-bin".to_string(),
            format!("export {}", existing.display()),
            "export".to_string(),
        ] {
            a.err(&bad).await;
        }
        assert!(
            a.calls().is_empty(),
            "nothing may reach the app: {:?}",
            a.calls()
        );
        let dir = std::env::temp_dir();
        let out = a
            .ok(&format!(
                "export {} --ascii --no-supports --hollow",
                dir.join("fc-test-model.stl").display()
            ))
            .await;
        assert!(out.contains("(stl-ascii), with supports"), "{out}");
        let sent = a.last("export.run");
        assert_eq!(sent["format"], "stl-ascii");
        assert_eq!(sent["supports"], false);
        assert_eq!(sent["hollow"], true);
        assert!(
            sent.get("sprue").is_none(),
            "unset options stay the project's choice"
        );
    }

    #[tokio::test]
    async fn slice_checks_the_path_and_maps_its_options() {
        let a = app("");
        for bad in [
            "slice relative.prz",
            "slice /no/such/dir/x.prz",
            "slice",
            "slice /tmp/a.prz /tmp/b.prz",
        ] {
            a.err(bad).await;
        }
        assert!(a.calls().is_empty(), "{:?}", a.calls());
        let path = std::env::temp_dir().join("fc-test-slice.prz");
        let out = a
            .ok(&format!(
                "slice {} --hollow --no-supports --overwrite",
                path.display()
            ))
            .await;
        assert!(
            out.contains(
                "for Sonic, resin One: 12 support contacts, tilt 30°, 2.5 MB in 900 ms; sprue added"
            ),
            "{out}"
        );
        let sent = a.last("slice.run");
        assert_eq!(sent["hollow"], true);
        assert_eq!(sent["supports"], false);
        assert_eq!(sent["overwrite"], true);
    }

    #[tokio::test]
    async fn chains_label_their_output_and_stop_at_the_first_error() {
        let a = app("cube(1);\n");
        let out = a.ok("src cat && render").await;
        assert!(
            out.starts_with("$ src cat\n1\tcube(1);\n$ render\nrender: ok"),
            "{out}"
        );
        let r = a.fc("src cat && nonsense && render").await;
        assert!(r.error.is_some());
        assert!(
            r.out.text.contains("$ nonsense\nfc: unknown command")
                && !r.out.text.contains("$ render"),
            "{}",
            r.out.text
        );
    }

    #[tokio::test]
    async fn mistakes_are_explained() {
        let a = app("");
        assert!(a.err("").await.contains("no command"));
        assert!(a.err("'oops").await.contains("unterminated"));
        assert!(a.err("src").await.contains("needs a subcommand"));
        assert!(a.err("frobnicate").await.contains("unknown command"));
        // a here-document for a command that ignores it must not run the command at all
        assert!(
            a.err("set printing.tilt=5 <<EOF\nx\nEOF")
                .await
                .contains("does not read a here-document")
        );
        assert!(a.calls().is_empty());
    }

    #[tokio::test]
    async fn knowledge_base_commands_search_read_and_list() {
        let dir = std::env::temp_dir().join(format!("fc-kb-cmd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("settings")).unwrap();
        std::fs::create_dir_all(dir.join("casting")).unwrap();
        std::fs::write(
            dir.join("settings/prongs.md"),
            "# Prong settings\n\nFour prongs hold a round stone.\n\nUse 0.8 mm at the base.\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("casting/limits.md"),
            "# Limits\n\nWalls of 0.6 mm in silver.\n",
        )
        .unwrap();
        let source = |dir: Option<std::path::PathBuf>| -> super::super::kb::Source {
            Arc::new(move || {
                let docs = match &dir {
                    Some(d) => {
                        super::super::kb::scan(d, &super::super::kb::exts(None)).unwrap_or_default()
                    }
                    None => Vec::new(),
                };
                Arc::new(super::super::kb::Index::new(docs))
            })
        };
        let cli = |input: &'static str, dir: Option<std::path::PathBuf>| async move {
            super::super::Cli::new(Mock::new(|_, _| Ok(json!({}))))
                .with_kb(source(dir))
                .run(input)
                .await
        };
        let d = Some(dir.clone());

        // nothing in it
        let r = cli("kb ls", None).await;
        assert!(r.out.text.contains("is empty"), "{}", r.out.text);

        let ls = cli("kb ls", d.clone()).await.out.text;
        assert!(ls.contains("2 files") && ls.contains("settings/"), "{ls}");

        let found = cli("kb search prong stone", d.clone()).await.out.text;
        assert!(found.contains("1. settings/prongs.md:1-"), "{found}");
        assert!(!found.contains("casting/limits.md"), "{found}");
        let only = cli("kb search --dir casting walls silver --lines 1", d.clone()).await;
        assert!(
            only.error.is_none() && only.out.text.contains("casting/limits.md"),
            "{}",
            only.out.text
        );
        assert_eq!(
            cli("kb search --files prong", d.clone()).await.out.text,
            "settings/prongs.md"
        );
        let bad_dir = cli("kb search --dir nope prong", d.clone()).await;
        assert!(
            bad_dir.out.text.contains("no subfolder"),
            "{}",
            bad_dir.out.text
        );
        assert!(cli("kb search", d.clone()).await.error.is_some());

        let cat = cli("kb cat settings/prongs.md 3:3", d.clone())
            .await
            .out
            .text;
        assert!(cat.contains("Four prongs"), "{cat}");
        let outside = cli("kb cat ../x.md", d.clone()).await;
        assert!(outside.error.is_some(), "{}", outside.out.text);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn test_runs_the_unit_tests() {
        let a = app("");
        let out = a.ok("test ring.test.manifold.js --name 'size > volume' --timeout 30").await;
        for want in ["PASS ring.test.scad > the asserts hold  (4 ms)", "FAIL ring.test.manifold.js > size > volume  (20 ms)", "expected 12 to be greater than 30 (line 7)", "2 tests, 1 passed, 1 failed (30 ms)", "log: ring.test.manifold.js: hello"] {
            assert!(out.contains(want), "{want}\n{out}");
        }
        assert_eq!(a.last("tests.run"), json!({ "file": "ring.test.manifold.js", "name": "size > volume", "timeout": 30 }));
        a.ok("test").await;
        assert_eq!(a.last("tests.run"), json!({ "timeout": 120 }));
        assert!(a.err("test --timeout 0").await.contains("seconds"));
        assert!(a.err("test a b").await.contains("unexpected argument"));
    }

    #[tokio::test]
    async fn help_lists_every_command() {
        let a = app("");
        let all = a.ok("help").await;
        for c in COMMANDS {
            assert!(all.contains(c.name), "{} missing from help", c.name);
        }
        assert!(a.ok("help src").await.matches("src ").count() >= 6);
        assert!(a.ok("help shot").await.contains("--view V"));
        assert!(a.err("help nothing").await.contains("no command"));
    }

    #[test]
    fn numbers_print_without_noise() {
        assert_eq!(n(2.0), "2");
        assert_eq!(n(2.5), "2.5");
        assert_eq!(n(1.0 / 3.0), "0.33");
        assert_eq!(n(-0.001), "-0");
        assert_eq!(n(10.0), "10");
    }
}
