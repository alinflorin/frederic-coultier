//! Slicing with Encrust (https://github.com/vvvlladimir/Encrust, AGPL-3.0), linked natively through its core crates
//! (the ones its browser engine, `web-engine`, calls): the piece goes in as an in-memory `.encrust` project, a printer
//! file comes out. Also Encrust's own support placement and hollowing, which the same project format feeds.
//!
//! The piece keeps its own coordinates in the project; the print frame of this app (mirror, turn about Z, scale, tilt
//! about X, lift, then the placing offset from the plate centre) goes into the object's transform. The engine's
//! transform is a rotation and a scale, so a mirrored piece is handed over already mirrored.

use std::io::{Cursor, Write};
use std::time::Instant;

use core_document::{Document, apply};
use core_edit::{AUTO, Edit, HoleKind};
use core_engine::project::{HollowState, read_from};
use core_engine::{Machine, Opening, Run, open_plate};
use core_volume::{Cancel, HoleSize, HollowMode, InfillSettings};
use openrscad_geom::Mesh;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::meshtools::{self, SprueSpec};
use crate::supports::{self, AutoResult, AutoStats, PrintParams, Support};

type V3 = [f64; 3];

const TEMPLATE: &str = include_str!("template.json");
const RESIN_TEMPLATE: &str = include_str!("resin-template.toml");

/// The printer a piece is sliced for: sizes for the fit check, the Encrust machine profile (TOML) and the file
/// extension of its format. Sent by the app (the project keeps its own copy of the library entry).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrinterSpec {
    pub id: String,
    pub name: String,
    /// The lit screen area x, y in mm: what a sliced layer is centred on.
    pub plate: [f64; 2],
    /// Build volume x, y, z in mm.
    pub bed: [f64; 3],
    #[serde(default)]
    pub toml: Option<String>,
    /// File extension of the sliced file (`prz`, `goo`, ...); empty = what the machine profile says.
    #[serde(default)]
    pub output: Option<String>,
}

/// A resin's print settings (what the project holds).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResinSpec {
    pub name: String,
    pub layer_height: f64,
    pub exposure: f64,
    pub bottom_exposure: f64,
    pub bottom_layers: f64,
    pub lift_distance: f64,
    pub lift_speed: f64,
    pub retract_speed: f64,
}

/// What a resin still lacks before it can be sliced (empty when it is ready).
pub fn resin_missing(r: &ResinSpec) -> Vec<&'static str> {
    let mut m = Vec::new();
    if r.name.trim().is_empty() {
        m.push("printing.resin.name");
    }
    if r.exposure <= 0.0 {
        m.push("printing.resin.exposure");
    }
    if r.bottom_exposure <= 0.0 {
        m.push("printing.resin.bottomExposure");
    }
    if r.bottom_layers <= 0.0 {
        m.push("printing.resin.bottomLayers");
    }
    if r.lift_distance <= 0.0 {
        m.push("printing.resin.liftDistance");
    }
    m
}

/// The resin as Encrust's TOML: the template with its top-level values replaced.
pub fn resin_toml(r: &ResinSpec, printer_id: &str) -> String {
    let mut out = RESIN_TEMPLATE.to_string();
    let float = |v: f64| format!("{v:?}");
    let set = |out: &mut String, key: &str, value: String| {
        let re = regex::Regex::new(&format!("(?m)^{key} = .*$")).expect("a fixed pattern");
        *out = re
            .replace(out, |_: &regex::Captures| format!("{key} = {value}"))
            .into_owned();
    };
    set(
        &mut out,
        "name",
        serde_json::to_string(&r.name).unwrap_or_default(),
    );
    set(&mut out, "layer_height_mm", float(r.layer_height));
    set(&mut out, "exposure_s", float(r.exposure));
    set(&mut out, "bottom_exposure_s", float(r.bottom_exposure));
    set(
        &mut out,
        "bottom_layers",
        format!("{}", r.bottom_layers.round() as i64),
    );
    set(&mut out, "lift_distance_mm", float(r.lift_distance));
    set(&mut out, "lift_speed_mm_min", float(r.lift_speed));
    set(&mut out, "retract_speed_mm_min", float(r.retract_speed));
    set(
        &mut out,
        "last_printer",
        serde_json::to_string(printer_id).unwrap_or_default(),
    );
    out
}

fn chain(e: &dyn std::error::Error) -> String {
    let mut s = e.to_string();
    let mut at = e.source();
    while let Some(c) = at {
        s.push_str(": ");
        s.push_str(&c.to_string());
        at = c.source();
    }
    s
}

/// The `ENCM` blob: magic, u32 vertices, u32 faces, f32 xyz, u32 indices (little endian).
pub fn encode_mesh(m: &Mesh) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + m.verts.len() * 12 + m.tris.len() * 12);
    out.extend_from_slice(b"ENCM");
    out.extend_from_slice(&(m.verts.len() as u32).to_le_bytes());
    out.extend_from_slice(&(m.tris.len() as u32).to_le_bytes());
    for v in &m.verts {
        for c in v {
            out.extend_from_slice(&(*c as f32).to_le_bytes());
        }
    }
    for t in &m.tris {
        for i in t {
            out.extend_from_slice(&i.to_le_bytes());
        }
    }
    out
}

/// Rotation about X by 2*hx, applied after a rotation about Z by 2*hz (quaternion x, y, z, w).
pub fn quat(hx: f64, hz: f64) -> [f64; 4] {
    let (sx, cx) = hx.sin_cos();
    let (sz, cz) = hz.sin_cos();
    [sx * cz, -sx * sz, cx * sz, cx * cz]
}

/// The object's translation: the plate centre plus the placing offset in x and y, and the lift above the lowest
/// point of the turned, scaled and tilted piece in z. `mesh` is in the model frame, already mirrored if the print is.
pub fn placement(
    mesh: &Mesh,
    tilt: f64,
    lift: f64,
    plate: [f64; 2],
    place: [f64; 2],
    spin: f64,
    scale: f64,
) -> V3 {
    let (s, c) = tilt.to_radians().sin_cos();
    let (sz, cz) = spin.to_radians().sin_cos();
    let mut lo_z = f64::INFINITY;
    for v in &mesh.verts {
        let (x0, y0, z0) = (v[0] * scale, v[1] * scale, v[2] * scale);
        let y1 = x0 * sz + y0 * cz;
        lo_z = lo_z.min(y1 * s + z0 * c);
    }
    [
        plate[0] / 2.0 + place[0],
        plate[1] / 2.0 + place[1],
        lift - lo_z,
    ]
}

/// Everything the engine's project holds besides the mesh.
#[derive(Debug, Clone)]
pub struct Stand<'a> {
    pub name: &'a str,
    pub printer: &'a str,
    pub resin: &'a str,
    pub plate: [f64; 2],
    pub tilt: f64,
    pub lift: f64,
    pub spin: f64,
    pub scale: f64,
    pub place: [f64; 2],
    /// Support tip and pillar diameters, mm.
    pub tip: f64,
    pub pillar: f64,
    /// Container the project asks for (`goo` also covers the Phrozen `.prz`).
    pub format: &'a str,
}

/// Writes an Encrust project (a ZIP with `project.json` v7 and `models/0/source.mesh`), the one input of the slicer
/// engine. Supports are not stored grown: the engine grows them from the contact points while it slices.
pub fn build_project(mesh: &Mesh, points: &[V3], s: &Stand) -> Result<Vec<u8>, String> {
    if mesh.tris.is_empty() {
        return Err("the model is empty".into());
    }
    let template: Value = serde_json::from_str(TEMPLATE).map_err(|e| e.to_string())?;
    let mut manifest = template["manifest"].clone();
    let mut object = template["object"].clone();
    let mut group = manifest["supports"]["groups"][0].clone();
    group["profile"]["tip"]["contact_diameter_mm"] = json!(s.tip);
    group["profile"]["middle"]["diameter_mm"] = json!(s.pillar);
    manifest["supports"]["groups"] = json!([group]);
    manifest["printer"] = json!(s.printer);
    manifest["resin"] = json!(s.resin);
    manifest["slicing"]["format"] = json!(s.format);
    let (nv, nf) = (mesh.verts.len(), mesh.tris.len());
    object["name"] = json!(s.name);
    object["summary"] = json!({
        "vertices_merged": 0, "faces_removed": 0,
        "orientation": { "flipped_faces": 0, "inverted_shells": 0, "orientable": true },
        "diagnostics": {
            "vertices": nv, "faces": nf, "degenerate_faces": 0, "duplicate_faces": 0, "unreferenced_vertices": 0,
            "boundary_edges": 0, "holes": 0, "non_manifold_edges": 0, "unbalanced_edges": 0, "shells": 1,
            "euler_characteristic": 2
        }
    });
    object["transform"] = json!({
        "translation": placement(mesh, s.tilt, s.lift, s.plate, s.place, s.spin, s.scale),
        "rotation": quat(s.tilt.to_radians() / 2.0, s.spin.to_radians() / 2.0),
        "scale": [s.scale, s.scale, s.scale],
    });
    object["supports"]["points"] = Value::Array(
        points
            .iter()
            .map(|p| json!({ "contact": p, "group": 0 }))
            .collect(),
    );
    manifest["objects"] = json!([object]);

    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let mut put = |name: &str, bytes: &[u8]| -> Result<(), String> {
        zip.start_file(name, opts).map_err(|e| e.to_string())?;
        zip.write_all(bytes).map_err(|e| e.to_string())
    };
    put("project.json", manifest.to_string().as_bytes())?;
    put("models/0/source.mesh", &encode_mesh(mesh))?;
    Ok(zip.finish().map_err(|e| e.to_string())?.into_inner())
}

/// The mesh mirrored left/right (x to -x), its faces turned back outwards.
pub fn mirrored(m: &Mesh) -> Mesh {
    Mesh {
        verts: m.verts.iter().map(|v| [-v[0], v[1], v[2]]).collect(),
        tris: m.tris.iter().map(|t| [t[0], t[2], t[1]]).collect(),
    }
}

fn mirror_point(p: V3) -> V3 {
    [-p[0], p[1], p[2]]
}

/// Mesh and stub in one piece (a boolean union, plain concatenation if the kernel refuses).
fn joined(mesh: &Mesh, stub: &Mesh) -> Mesh {
    crate::hollow::fuse(vec![mesh.clone(), stub.clone()])
}

fn bbox(m: &Mesh) -> Option<(V3, V3)> {
    supports::bounds(&m.verts)
}

/// Where the free end of a sprue stub is and the contact that holds it up from below (model frame): the lowest point
/// of the end's rim for the build direction `up`, drawn a little inwards. The engine's planner may judge a short,
/// thin stub self-supporting, but a casting sprue must not hang loose.
fn stub_end(stub: &Mesh, root: V3, up: V3) -> Option<(V3, V3)> {
    let d = |p: V3| ((p[0] - root[0]).powi(2) + (p[1] - root[1]).powi(2) + (p[2] - root[2]).powi(2)).sqrt();
    let far = stub.verts.iter().map(|p| d(*p)).fold(0.0, f64::max);
    let ring: Vec<V3> = stub.verts.iter().copied().filter(|p| d(*p) >= far - 0.5).collect();
    if ring.is_empty() {
        return None;
    }
    let n = ring.len() as f64;
    let c = [0, 1, 2].map(|k| ring.iter().map(|p| p[k]).sum::<f64>() / n);
    let low = ring
        .iter()
        .copied()
        .min_by(|a, b| (a[0] * up[0] + a[1] * up[1] + a[2] * up[2]).total_cmp(&(b[0] * up[0] + b[1] * up[1] + b[2] * up[2])))?;
    Some((c, [0, 1, 2].map(|k| low[k] + (c[k] - low[k]) * 0.3)))
}

/// Is a contact within reach of the stub's end?
fn holds_end(points: &[V3], end: V3) -> bool {
    points
        .iter()
        .any(|p| (0..3).map(|k| (p[k] - end[k]).powi(2)).sum::<f64>().sqrt() < 2.5)
}

/// Contacts that hold up the sprue stub, in model coordinates: the engine places them on the piece with the stub
/// fused in (the supports already placed stay, and are not repeated).
fn sprue_contacts(
    fused: &Mesh,
    stub: &Mesh,
    params: &PrintParams,
    printer: &PrinterSpec,
    have: &[V3],
    root: V3,
) -> Result<Vec<V3>, String> {
    let Some((lo, hi)) = bbox(stub) else {
        return Ok(Vec::new());
    };
    let near = |p: V3| (0..3).all(|k| p[k] >= lo[k] - 1.0 && p[k] <= hi[k] + 1.0);
    let up = crate::xform::up_of(params.tilt, &params.xf);
    let end = stub_end(stub, root, up);
    // supports already standing at the stub's end hold it up
    if end.is_none_or(|(c, _)| holds_end(have, c)) {
        return Ok(Vec::new());
    }
    let mut known = have.to_vec();
    let mut piece = fused.clone();
    if params.xf.mirror {
        piece = mirrored(&piece);
        known = known.into_iter().map(mirror_point).collect();
    }
    let bytes = build_project(
        &piece,
        &known,
        &stand(printer, "", "supports", params, "goo"),
    )?;
    let found = auto_points(&bytes, false)?;
    let mut got: Vec<V3> = found
        .into_iter()
        .skip(known.len())
        .map(|q| if params.xf.mirror { mirror_point(q) } else { q })
        .filter(|p| near(*p))
        .collect();
    if let Some((c, contact)) = end
        && !holds_end(&got, c)
    {
        got.push(contact);
    }
    Ok(got)
}

/// What goes into the slicer for a piece: the mesh (stub fused in), its contact points, all in the model frame
/// (mirrored when the print is, since the engine does not mirror).
pub struct Prep {
    pub mesh: Mesh,
    pub points: Vec<V3>,
    pub sprue: bool,
    /// The mesh with the stub, not mirrored: the frame the fit check works in.
    pub model: Mesh,
}

/// The piece for the engine. `mesh` is already cut. With a sprue the stub is fused in and given contacts of its own.
pub fn prepare(
    mesh: &Mesh,
    supports_in: &[Support],
    params: &PrintParams,
    sprue: Option<&SprueSpec>,
    printer: &PrinterSpec,
) -> Result<Prep, String> {
    let mut points: Vec<V3> = supports_in.iter().map(|s| [s.x, s.y, s.z]).collect();
    let mut model = mesh.clone();
    let mut has_stub = false;
    if let Some(spec) = sprue
        && let Some((stub, _, root)) = meshtools::plan_sprue_at(mesh, spec)
    {
        model = joined(mesh, &stub);
        let have = points.clone();
        points.extend(sprue_contacts(&model, &stub, params, printer, &have, root)?);
        has_stub = true;
    }
    if params.xf.mirror {
        return Ok(Prep {
            mesh: mirrored(&model),
            points: points.into_iter().map(mirror_point).collect(),
            sprue: has_stub,
            model,
        });
    }
    Ok(Prep {
        mesh: model.clone(),
        points,
        sprue: has_stub,
        model,
    })
}

fn stand<'a>(
    printer: &'a PrinterSpec,
    resin: &'a str,
    name: &'a str,
    p: &PrintParams,
    format: &'a str,
) -> Stand<'a> {
    Stand {
        name,
        printer: &printer.id,
        resin,
        plate: printer.plate,
        tilt: p.tilt,
        lift: p.lift,
        spin: p.xf.spin,
        scale: p.xf.scale,
        place: p.place,
        tip: p.tip * 2.0,
        pillar: (p.tip * 4.0).max(0.6),
        format,
    }
}

fn manifest_format(printer: &PrinterSpec) -> &str {
    match printer.output.as_deref() {
        None | Some("") | Some("prz") => "goo",
        Some(o) => o,
    }
}

/// Where Encrust's own automatic placement stands supports under the first printable object of `project`, as
/// contacts in the object's own space. The points the project holds come back first.
pub fn auto_points(project: &[u8], anew: bool) -> Result<Vec<V3>, String> {
    let project = read_from(Cursor::new(project)).map_err(|e| chain(&e))?;
    let mut document = Document::from_project(project);
    let object = *document
        .printable()
        .first()
        .ok_or("the project holds no object to support")?;
    let edit = Edit::Supports {
        object,
        profile: Some(AUTO.to_owned()),
        at_mm: Vec::new(),
        only_at: false,
        cavity: false,
        shown_at: Vec::new(),
        clean_surface: false,
        anew,
    };
    apply(&mut document, &edit, Cancel::never()).map_err(|e| chain(&e))?;
    let project = document.into_project();
    let found = project
        .manifest
        .objects
        .first()
        .ok_or("the project holds no object to support")?;
    Ok(found
        .supports
        .points
        .iter()
        .map(|p| {
            [
                f64::from(p.contact.x),
                f64::from(p.contact.y),
                f64::from(p.contact.z),
            ]
        })
        .collect())
}

/// The first object of `project` hollowed with a wall of `wall_mm` and drain holes of `drain_mm` (none at 0), as a
/// mesh in the object's own space.
pub fn hollowed(project: &[u8], wall_mm: f64, drain_mm: f64) -> Result<Mesh, String> {
    let (wall, drain) = (wall_mm as f32, drain_mm as f32);
    let project = read_from(Cursor::new(project)).map_err(|e| chain(&e))?;
    let mut document = Document::from_project(project);
    let object = *document
        .printable()
        .first()
        .ok_or("the project holds no object to hollow")?;
    let settings = HollowState {
        thickness_mm: wall,
        mode: HollowMode::Internal,
        precision: 0.8,
        infill_on: false,
        infill: InfillSettings::default(),
        open_floor: false,
        solid_under_mm: None,
    };
    let hollow = Edit::Hollow {
        object,
        settings,
        keep_solid: Vec::new(),
        keep_solid_reach_mm: None,
    };
    apply(&mut document, &hollow, Cancel::never()).map_err(|e| chain(&e))?;
    if drain > 0.0 {
        let drain = Edit::Drain {
            object,
            at_mm: Vec::new(),
            size: HoleSize::round(drain, wall.max(drain), 1.0),
            kind: HoleKind::Drain,
            auto: true,
            vent: true,
        };
        apply(&mut document, &drain, Cancel::never()).map_err(|e| chain(&e))?;
    }
    let (_, meshes) = document
        .object(object)
        .ok_or("the project holds no object to hollow")?;
    let printed = meshes.printed();
    Ok(Mesh {
        verts: printed
            .vertices
            .iter()
            .map(|v| [f64::from(v.x), f64::from(v.y), f64::from(v.z)])
            .collect(),
        tris: printed.faces.to_vec(),
    })
}

/// Engine placement of supports for the piece as the app stands it: the stored `manual` points stay, the engine
/// places the rest. With a sprue the stub is part of the piece, so it is held up too.
pub fn engine_supports(
    mesh: &Mesh,
    params: &PrintParams,
    manual: &[Support],
    sprue: Option<&SprueSpec>,
    next_id: u32,
    printer_id: &str,
    plate: [f64; 2],
) -> Result<AutoResult, String> {
    let mut piece = mesh.clone();
    let mut stub_ends = None;
    if let Some(spec) = sprue
        && let Some((stub, _, root)) = meshtools::plan_sprue_at(mesh, spec)
    {
        piece = joined(mesh, &stub);
        stub_ends = stub_end(&stub, root, crate::xform::up_of(params.tilt, &params.xf));
    }
    let mut points: Vec<V3> = manual.iter().map(|s| [s.x, s.y, s.z]).collect();
    let mirror = params.xf.mirror;
    if mirror {
        piece = mirrored(&piece);
        points = points.into_iter().map(mirror_point).collect();
    }
    let printer = PrinterSpec {
        id: printer_id.into(),
        name: String::new(),
        plate,
        bed: params.bed,
        toml: None,
        output: None,
    };
    let bytes = build_project(
        &piece,
        &points,
        &stand(&printer, "", "supports", params, "goo"),
    )?;
    let found = auto_points(&bytes, false)?;
    let mut list: Vec<Support> = manual.to_vec();
    let mut id = next_id;
    for q in found.into_iter().skip(manual.len()) {
        let q = if mirror { mirror_point(q) } else { q };
        list.push(Support {
            id,
            x: q[0],
            y: q[1],
            z: q[2],
            source: "auto".into(),
            tip: None,
        });
        id += 1;
    }
    // a sprue must not hang loose: if the planner left its end alone, one contact goes under it
    if let Some((end, contact)) = stub_ends {
        let all: Vec<V3> = list.iter().map(|s| [s.x, s.y, s.z]).collect();
        if !holds_end(&all, end) {
            list.push(Support { id, x: contact[0], y: contact[1], z: contact[2], source: "auto".into(), tip: None });
            id += 1;
        }
    }
    let added = list.len() - manual.len();
    Ok(AutoResult {
        supports: list,
        next_id: id,
        stats: AutoStats {
            added,
            kept: manual.len(),
            zones: Default::default(),
        },
    })
}

/// What a slice was asked for.
pub struct SliceJob<'a> {
    pub name: &'a str,
    /// The model, already cut.
    pub mesh: &'a Mesh,
    pub params: PrintParams,
    pub supports: &'a [Support],
    pub sprue: Option<SprueSpec>,
    /// Wall and drain hole diameter, mm.
    pub hollow: Option<(f64, f64)>,
    pub printer: &'a PrinterSpec,
    pub resin: &'a ResinSpec,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sliced {
    #[serde(skip)]
    pub bytes: Vec<u8>,
    /// The extension the file is named with.
    pub extension: String,
    pub contacts: usize,
    pub sprue: bool,
    pub hollowed: bool,
    pub size: [f64; 3],
    pub ms: u64,
    pub notes: Vec<String>,
}

fn plate_error(job: &SliceJob, size: V3, lo: V3, hi: V3) -> Option<String> {
    let p = job.printer;
    let (cx, cy) = (p.plate[0] / 2.0, p.plate[1] / 2.0);
    let off = lo[0] + cx < -1e-6
        || hi[0] + cx > p.plate[0] + 1e-6
        || lo[1] + cy < -1e-6
        || hi[1] + cy > p.plate[1] + 1e-6
        || size[2] > p.bed[2] + 1e-6;
    off.then(|| {
        format!(
            "the piece ({} mm, offset {}, {}) does not fit the {} plate: use `arrange`, `place --reset`, tilt it or scale it down",
            size.map(|v| format!("{v:.1}")).join(" x "),
            job.params.place[0],
            job.params.place[1],
            p.name
        )
    })
}

/// Slices the piece into a printer file. Supports and the sprue are applied here; hollowing is the engine's.
pub fn slice(job: &SliceJob) -> Result<Sliced, String> {
    let t0 = Instant::now();
    let printer = job.printer;
    let Some(machine_toml) = printer.toml.as_deref() else {
        return Err(format!(
            "{} has no slicer machine profile: import one (`library add URL|FILE`) or pick a printer that has one (`library ls`)",
            printer.name
        ));
    };
    let mut notes = Vec::new();
    let prep = prepare(
        job.mesh,
        job.supports,
        &job.params,
        job.sprue.as_ref(),
        printer,
    )?;
    if prep.sprue {
        notes.push("sprue added".to_string());
    }
    if prep.points.is_empty() {
        notes.push(
            "no supports: run `supports auto` first unless the piece needs none (islands may fail)"
                .to_string(),
        );
    }
    let verts = supports::print_verts(&prep.model, &job.params);
    let (lo, hi) = supports::bounds(&verts).ok_or("the model is empty")?;
    let size = [
        hi[0] - lo[0],
        hi[1] - lo[1],
        hi[2] - lo[2] + job.params.lift,
    ];
    if let Some(e) = plate_error(job, size, lo, hi) {
        return Err(e);
    }
    let lacking = resin_missing(job.resin);
    if !lacking.is_empty() {
        return Err(format!(
            "no resin set (missing {}): pick one from the library with `set printing.resin.preset=NAME` or set the numbers by hand with `set printing.resin.exposure=...`",
            lacking.join(", ")
        ));
    }

    let name = job.name;
    let format = manifest_format(printer);
    let mut mesh = prep.mesh;
    let mut st = stand(printer, &job.resin.name, name, &job.params, format);
    // the engine hollows the piece as it stands on the plate, so the drain holes sit at the low points
    let mut hollowed_now = false;
    if let Some((wall, drain)) = job.hollow {
        let project = build_project(&mesh, &prep.points, &st)?;
        let h = hollowed(&project, wall, drain)?;
        if h.tris.is_empty() {
            return Err("hollowing failed: the model is not a closed solid".into());
        }
        mesh = h;
        hollowed_now = true;
        notes.push(format!(
            "hollowed by the slicer engine ({wall} mm wall, {drain} mm drain holes)"
        ));
    }
    st.format = format;
    let project = build_project(&mesh, &prep.points, &st)?;

    let machine = Machine::from_toml(machine_toml, &resin_toml(job.resin, &printer.id))
        .map_err(|e| chain(&e))?;
    let project = read_from(Cursor::new(project)).map_err(|e| chain(&e))?;
    let created = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let plate = open_plate(
        &project,
        &machine,
        &Opening {
            plate: project.manifest.active_plate,
            raster_window: 64,
            created_unix_s: created,
        },
    )
    .map_err(|e| chain(&e))?;
    let engine_ext = plate.format.extension();
    let run = Run::of(&plate).map_err(|e| chain(&e))?;
    drop(plate);
    drop(project);
    let mut sink = Cursor::new(Vec::new());
    run.write("plate", &mut sink, &mut ())
        .map_err(|e| chain(&e))?;
    // Phrozen machines read .prz (a goo container under their own extension)
    let extension = match printer.output.as_deref() {
        Some(o) if !o.is_empty() => o.to_string(),
        _ => engine_ext.to_string(),
    };
    Ok(Sliced {
        bytes: sink.into_inner(),
        extension,
        contacts: prep.points.len(),
        sprue: prep.sprue,
        hollowed: hollowed_now,
        size,
        ms: t0.elapsed().as_millis() as u64,
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SONIC: &str = include_str!("../../../src/print/presets/phrozen-sonic-mini-8k-s.toml");
    const MARS: &str = include_str!("../../../src/print/presets/elegoo-mars-5-ultra.toml");

    fn cuboid(x: f64, y: f64, z: f64) -> Mesh {
        let v = vec![
            [0.0, 0.0, 0.0],
            [x, 0.0, 0.0],
            [x, y, 0.0],
            [0.0, y, 0.0],
            [0.0, 0.0, z],
            [x, 0.0, z],
            [x, y, z],
            [0.0, y, z],
        ];
        let t = vec![
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ];
        Mesh { verts: v, tris: t }
    }

    /// Made-up numbers for tests only: the app ships no exposure of its own.
    fn resin() -> ResinSpec {
        ResinSpec {
            name: "Test".into(),
            layer_height: 0.05,
            exposure: 2.5,
            bottom_exposure: 20.0,
            bottom_layers: 5.0,
            lift_distance: 5.0,
            lift_speed: 120.0,
            retract_speed: 180.0,
        }
    }

    fn printer(toml: &str, id: &str, output: Option<&str>) -> PrinterSpec {
        PrinterSpec {
            id: id.into(),
            name: id.into(),
            plate: [165.792, 71.28],
            bed: [165.792, 71.28, 170.0],
            toml: Some(toml.into()),
            output: output.map(Into::into),
        }
    }

    fn params() -> PrintParams {
        serde_json::from_value(json!({
            "tilt": 0, "lift": 3, "tip": 0.2, "base": 0.4, "raft": 0, "raftRadius": 3
        }))
        .expect("print params")
    }

    fn job<'a>(
        mesh: &'a Mesh,
        p: &'a PrinterSpec,
        r: &'a ResinSpec,
        sup: &'a [Support],
    ) -> SliceJob<'a> {
        SliceJob {
            name: "box",
            mesh,
            params: params(),
            supports: sup,
            sprue: None,
            hollow: None,
            printer: p,
            resin: r,
        }
    }

    #[test]
    fn the_mesh_blob_has_its_magic_and_counts() {
        let b = encode_mesh(&cuboid(2.0, 3.0, 4.0));
        assert_eq!(&b[..4], b"ENCM");
        assert_eq!(u32::from_le_bytes(b[4..8].try_into().unwrap()), 8);
        assert_eq!(u32::from_le_bytes(b[8..12].try_into().unwrap()), 12);
        assert_eq!(b.len(), 12 + 8 * 12 + 12 * 12);
    }

    #[test]
    fn the_piece_stands_on_the_plate_with_its_lift_and_offset() {
        let [x, y, z] = placement(
            &cuboid(10.0, 10.0, 10.0),
            0.0,
            3.0,
            [100.0, 60.0],
            [7.0, -4.0],
            0.0,
            1.0,
        );
        assert!((x - 57.0).abs() < 1e-9 && (y - 26.0).abs() < 1e-9 && (z - 3.0).abs() < 1e-9);
        // scaled by 2, the lowest point is still on the plane
        let [_, _, z] = placement(
            &cuboid(10.0, 10.0, 10.0),
            0.0,
            2.0,
            [100.0, 60.0],
            [0.0, 0.0],
            0.0,
            2.0,
        );
        assert!((z - 2.0).abs() < 1e-9);
    }

    #[test]
    fn turn_then_tilt_like_the_viewer() {
        let [qx, qy, qz, qw] = quat(std::f64::consts::FRAC_PI_4, std::f64::consts::FRAC_PI_8); // 90 deg tilt, 45 deg spin
        let v = [1.0, 0.0, 0.0];
        let t = [
            2.0 * (qy * v[2] - qz * v[1]),
            2.0 * (qz * v[0] - qx * v[2]),
            2.0 * (qx * v[1] - qy * v[0]),
        ];
        let r = [
            v[0] + qw * t[0] + (qy * t[2] - qz * t[1]),
            v[1] + qw * t[1] + (qz * t[0] - qx * t[2]),
            v[2] + qw * t[2] + (qx * t[1] - qy * t[0]),
        ];
        let h = std::f64::consts::FRAC_1_SQRT_2;
        assert!((r[0] - h).abs() < 1e-9 && r[1].abs() < 1e-9 && (r[2] - h).abs() < 1e-9);
    }

    #[test]
    fn the_project_holds_the_points_tip_and_tilt() {
        let p = printer(SONIC, "phrozen-sonic-mini-8k-s", Some("prz"));
        let mut st = stand(&p, "One", "x", &params(), "goo");
        st.tilt = 90.0;
        st.tip = 0.3;
        let bytes = build_project(&cuboid(5.0, 5.0, 5.0), &[[1.0, 2.0, 3.0]], &st).unwrap();
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut text = String::new();
        std::io::Read::read_to_string(&mut zip.by_name("project.json").unwrap(), &mut text)
            .unwrap();
        let m: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(m["printer"], "phrozen-sonic-mini-8k-s");
        assert_eq!(
            m["objects"][0]["supports"]["points"][0],
            json!({ "contact": [1.0, 2.0, 3.0], "group": 0 })
        );
        assert_eq!(
            m["supports"]["groups"][0]["profile"]["tip"]["contact_diameter_mm"],
            0.3
        );
        assert!(
            (m["objects"][0]["transform"]["rotation"][0]
                .as_f64()
                .unwrap()
                - std::f64::consts::FRAC_1_SQRT_2)
                .abs()
                < 1e-9
        );
        assert!(zip.by_name("models/0/source.mesh").is_ok());
    }

    #[test]
    fn the_resin_template_is_filled() {
        let mut r = resin();
        r.name = "One".into();
        r.exposure = 1.8;
        r.layer_height = 0.03;
        let t = resin_toml(&r, "x");
        assert!(t.contains("name = \"One\"\n"));
        assert!(t.contains("\nexposure_s = 1.8\n"));
        assert!(t.contains("\nlayer_height_mm = 0.03\n"));
        assert!(t.contains("last_printer = \"x\""));
        assert!(Machine::from_toml(SONIC, &t).is_ok());
    }

    #[test]
    fn a_resin_without_numbers_is_refused() {
        let empty = ResinSpec {
            name: String::new(),
            exposure: 0.0,
            bottom_exposure: 0.0,
            bottom_layers: 0.0,
            lift_distance: 0.0,
            ..resin()
        };
        assert!(resin_missing(&empty).contains(&"printing.resin.exposure"));
        assert!(resin_missing(&resin()).is_empty());
        let p = printer(SONIC, "phrozen-sonic-mini-8k-s", Some("prz"));
        let m = cuboid(10.0, 10.0, 10.0);
        let err = slice(&job(&m, &p, &empty, &[])).unwrap_err();
        assert!(err.contains("no resin set"), "{err}");
    }

    #[test]
    fn a_printer_without_a_profile_or_a_piece_off_the_plate_is_refused() {
        let m = cuboid(10.0, 10.0, 10.0);
        let r = resin();
        let mut p = printer(SONIC, "phrozen-sonic-mini-8k-s", Some("prz"));
        p.toml = None;
        assert!(
            slice(&job(&m, &p, &r, &[]))
                .unwrap_err()
                .contains("no slicer machine profile")
        );
        let p = printer(SONIC, "phrozen-sonic-mini-8k-s", Some("prz"));
        let mut j = job(&m, &p, &r, &[]);
        j.params.place = [200.0, 0.0];
        assert!(slice(&j).unwrap_err().contains("does not fit"));
    }

    #[test]
    fn a_box_is_sliced_to_a_goo_container_named_prz() {
        let m = cuboid(10.0, 10.0, 10.0);
        let r = resin();
        let p = printer(SONIC, "phrozen-sonic-mini-8k-s", Some("prz"));
        // a flat-bottomed box on its lift needs a few contacts under it
        let sup = [
            Support {
                id: 1,
                x: 2.0,
                y: 2.0,
                z: 0.0,
                source: "manual".into(),
                tip: None,
            },
            Support {
                id: 2,
                x: 8.0,
                y: 8.0,
                z: 0.0,
                source: "manual".into(),
                tip: None,
            },
        ];
        let out = slice(&job(&m, &p, &r, &sup)).unwrap();
        assert_eq!(out.extension, "prz");
        assert_eq!(out.contacts, 2);
        assert!(out.bytes.len() > 1000, "{} bytes", out.bytes.len());
        // goo header: the magic tag follows the version
        let tag = [0x07u8, 0, 0, 0, b'D', b'L', b'P', 0];
        assert!(
            out.bytes[..64].windows(8).any(|w| w == tag),
            "no goo magic in {:?}",
            &out.bytes[..32]
        );
        // supports add layers and material under the piece, so the file differs
        let bare = slice(&job(&m, &p, &r, &[])).unwrap();
        assert_ne!(bare.bytes.len(), out.bytes.len());
    }

    #[test]
    fn an_elegoo_profile_keeps_its_own_extension() {
        let m = cuboid(10.0, 10.0, 10.0);
        let r = resin();
        let mut p = printer(MARS, "elegoo-mars-5-ultra", Some("goo"));
        p.plate = [153.36, 77.76];
        p.bed = [153.36, 77.76, 165.0];
        let out = slice(&job(&m, &p, &r, &[])).unwrap();
        assert_eq!(out.extension, "goo");
        assert!(out.bytes.len() > 1000);
    }

    #[test]
    fn the_engine_places_supports_under_a_sphere_and_keeps_the_stored_ones() {
        // a ball hangs over the plate with its lower half
        let (nu, nv, r) = (24usize, 32usize, 5.0);
        let mut m = Mesh::new();
        m.verts.push([0.0, 0.0, -r]);
        for i in 1..nu {
            let th = std::f64::consts::PI * i as f64 / nu as f64;
            for j in 0..nv {
                let ph = 2.0 * std::f64::consts::PI * j as f64 / nv as f64;
                m.verts.push([
                    r * th.sin() * ph.cos(),
                    r * th.sin() * ph.sin(),
                    -r * th.cos(),
                ]);
            }
        }
        m.verts.push([0.0, 0.0, r]);
        let top = m.verts.len() as u32 - 1;
        for j in 0..nv as u32 {
            let k = (j + 1) % nv as u32;
            m.tris.push([0, 1 + k, 1 + j]);
            for i in 0..(nu as u32 - 2) {
                let a = 1 + i * nv as u32;
                let b = a + nv as u32;
                m.tris.push([a + j, a + k, b + k]);
                m.tris.push([a + j, b + k, b + j]);
            }
            let last = 1 + (nu as u32 - 2) * nv as u32;
            m.tris.push([last + j, last + k, top]);
        }
        assert!(m.signed_volume() > 0.0);
        let mut p = params();
        p.lift = 3.0;
        let r = engine_supports(
            &m,
            &p,
            &[],
            None,
            1,
            "phrozen-sonic-mini-8k-s",
            [165.792, 71.28],
        )
        .unwrap();
        assert!(!r.supports.is_empty() && r.stats.added == r.supports.len());
        assert!(r.supports.iter().all(|s| s.source == "auto"
            && s.z < 2.0
            && (s.x.hypot(s.y).hypot(s.z) - 5.0).abs() < 0.6));
        let keep = [Support {
            id: 9,
            x: 0.0,
            y: 0.0,
            z: -5.0,
            source: "manual".into(),
            tip: None,
        }];
        let r = engine_supports(
            &m,
            &p,
            &keep,
            None,
            10,
            "phrozen-sonic-mini-8k-s",
            [165.792, 71.28],
        )
        .unwrap();
        assert_eq!(r.supports[0].id, 9);
        assert_eq!(r.stats.kept, 1);
        assert!(r.supports.len() > 1 && r.supports[1].id == 10);
    }

    #[test]
    fn a_sprue_added_after_the_supports_is_held_up_too() {
        // a ball hangs over the plate with its lower half
        let (nu, nv, r) = (24usize, 32usize, 5.0);
        let mut m = Mesh::new();
        m.verts.push([0.0, 0.0, -r]);
        for i in 1..nu {
            let th = std::f64::consts::PI * i as f64 / nu as f64;
            for j in 0..nv {
                let ph = 2.0 * std::f64::consts::PI * j as f64 / nv as f64;
                m.verts.push([
                    r * th.sin() * ph.cos(),
                    r * th.sin() * ph.sin(),
                    -r * th.cos(),
                ]);
            }
        }
        m.verts.push([0.0, 0.0, r]);
        let top = m.verts.len() as u32 - 1;
        for j in 0..nv as u32 {
            let k = (j + 1) % nv as u32;
            m.tris.push([0, 1 + k, 1 + j]);
            for i in 0..(nu as u32 - 2) {
                let a = 1 + i * nv as u32;
                let b = a + nv as u32;
                m.tris.push([a + j, a + k, b + k]);
                m.tris.push([a + j, b + k, b + j]);
            }
            let last = 1 + (nu as u32 - 2) * nv as u32;
            m.tris.push([last + j, last + k, top]);
        }
        let mut p = params();
        p.lift = 3.0;
        let plate = [165.792, 71.28];
        let plain = engine_supports(&m, &p, &[], None, 1, "phrozen-sonic-mini-8k-s", plate).unwrap();
        // the stub sticks out of the underside, so it hangs over the plate
        let spec = SprueSpec { diameter: 2.0, length: 5.0, at: Some([0.0, 0.0, -5.0]) };
        let with = engine_supports(&m, &p, &[], Some(&spec), 1, "phrozen-sonic-mini-8k-s", plate).unwrap();
        let (stub, _) = meshtools::plan_sprue(&m, &spec).unwrap();
        let (lo, hi) = bbox(&stub).unwrap();
        eprintln!("stub {lo:?} {hi:?} plain {} with {}", plain.supports.len(), with.supports.len());
        let near = |s: &Support| (0..3).all(|k| [s.x, s.y, s.z][k] >= lo[k] - 1.0 && [s.x, s.y, s.z][k] <= hi[k] + 1.0);
        eprintln!("near plain {} with {}", plain.supports.iter().filter(|s| near(s)).count(), with.supports.iter().filter(|s| near(s)).count());
        let tip = |s: &Support| s.z < -8.5;
        eprintln!("tip plain {} with {}", plain.supports.iter().filter(|s| tip(s)).count(), with.supports.iter().filter(|s| tip(s)).count());
        assert!(with.supports.iter().any(tip), "nothing holds the stub tip");
    }
}

