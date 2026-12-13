//! Mesh files imported into the open project (`import("ring.stl")`).
//!
//! The project does not read the file system: an imported STL is copied into the project, stored
//! in the `.fc` archive under `assets/`, and served to `import()` from memory by name. There is one
//! open project per app, so the store is process-wide; `open_project` replaces its contents and
//! `save_project` writes them out.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use openrscad_geom::Mesh;
use serde::Serialize;

use crate::meshedit::MeshOp;
use crate::meshtools::{self, RepairReport};

type Store = BTreeMap<String, Arc<Vec<u8>>>;

/// Counts the changes made to the stored files (see `fingerprint`).
static REVISION: AtomicU64 = AtomicU64::new(0);

fn changed() {
    REVISION.fetch_add(1, Ordering::SeqCst);
}

fn store() -> &'static Mutex<Store> {
    static S: OnceLock<Mutex<Store>> = OnceLock::new();
    S.get_or_init(Default::default)
}

fn lock() -> std::sync::MutexGuard<'static, Store> {
    store().lock().unwrap_or_else(|p| p.into_inner())
}

/// The store is process-wide, so tests that use it take turns.
#[cfg(test)]
pub static TEST_TURN: Mutex<()> = Mutex::new(());

/// Non-destructive edits of imported meshes: for a file that was edited from the command line, the
/// mesh as it was imported and the operations applied to it since. The stored file is always the
/// result of replaying them, so a step can be undone or dropped later. They travel in the project
/// archive next to the file, as `NAME.base` and `NAME.ops.json`.
#[derive(Default)]
struct Edits {
    base: BTreeMap<String, Arc<Vec<u8>>>,
    ops: BTreeMap<String, Vec<MeshOp>>,
}

fn edits() -> std::sync::MutexGuard<'static, Edits> {
    static E: OnceLock<Mutex<Edits>> = OnceLock::new();
    E.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner())
}

/// Replaces everything (a project was opened, or a new one started).
pub fn replace_all(files: impl IntoIterator<Item = (String, Vec<u8>)>) {
    let mut store = Store::new();
    let mut e = Edits::default();
    for (name, bytes) in files {
        if let Some(n) = name.strip_suffix(".base") {
            e.base.insert(n.to_owned(), Arc::new(bytes));
        } else if let Some(n) = name.strip_suffix(".ops.json") {
            if let Ok(list) = serde_json::from_slice::<Vec<MeshOp>>(&bytes) {
                e.ops.insert(n.to_owned(), list);
            }
        } else {
            store.insert(name, Arc::new(bytes));
        }
    }
    // a record without its file or its base cannot be replayed: forget it
    e.ops.retain(|n, l| !l.is_empty() && store.contains_key(n) && e.base.contains_key(n));
    e.base.retain(|n, _| e.ops.contains_key(n));
    *lock() = store;
    *edits() = e;
    changed();
    crate::engine::scad::forget_warm();
}

/// Everything to save in the project: the files, and the edit records next to them.
pub fn all() -> BTreeMap<String, Arc<Vec<u8>>> {
    let mut out = lock().clone();
    let e = edits();
    for (n, b) in &e.base {
        out.insert(format!("{n}.base"), b.clone());
    }
    for (n, l) in &e.ops {
        if let Ok(j) = serde_json::to_vec(l) {
            out.insert(format!("{n}.ops.json"), Arc::new(j));
        }
    }
    out
}

/// The file `name` as `import()` asked for it. Only the last path segment counts, so a model can't
/// name its way out of the store.
pub fn get(name: &str) -> Option<Arc<Vec<u8>>> {
    let base = name.rsplit(['/', '\\']).next()?;
    lock().get(base).cloned()
}

pub fn remove(name: &str) -> bool {
    let mut e = edits();
    e.base.remove(name);
    e.ops.remove(name);
    drop(e);
    let had = lock().remove(name).is_some();
    if had {
        changed();
    }
    had
}

/// The operations applied to `name` since it was imported, oldest first.
pub fn ops(name: &str) -> Vec<MeshOp> {
    edits().ops.get(name).cloned().unwrap_or_default()
}

/// Stores `bytes` as the result of `op` applied to the current file, and records the step. The first
/// step keeps the file as it was as the base.
pub fn push_op(name: &str, op: MeshOp, bytes: Vec<u8>) -> Option<AssetInfo> {
    let old = get(name)?;
    let info = replace_stl_keeping_edits(name, bytes)?;
    let mut e = edits();
    e.base.entry(name.to_owned()).or_insert(old);
    e.ops.entry(name.to_owned()).or_default().push(op);
    Some(info)
}

/// Changes the operation list of `name` with `change` and rebuilds the file from its base. With an
/// empty list the base comes back. On an error nothing changes.
pub fn rewind(name: &str, change: impl FnOnce(&mut Vec<MeshOp>) -> Result<(), String>) -> Result<AssetInfo, String> {
    let (base, mut list) = {
        let e = edits();
        match (e.base.get(name), e.ops.get(name)) {
            (Some(b), Some(l)) if !l.is_empty() => (b.clone(), l.clone()),
            _ => return Err("that file has no mesh-* edits to undo".into()),
        }
    };
    change(&mut list)?;
    let bytes = if list.is_empty() {
        base.to_vec()
    } else {
        let mut m = crate::meshedit::load(&base);
        for op in &list {
            crate::meshedit::run(&mut m, op)?;
        }
        m.to_binary_stl()
    };
    let info = replace_stl_keeping_edits(name, bytes).ok_or("could not store the rebuilt mesh")?;
    let mut e = edits();
    if list.is_empty() {
        e.base.remove(name);
        e.ops.remove(name);
    } else {
        e.ops.insert(name.to_owned(), list);
    }
    Ok(info)
}

/// Changes whenever the stored files change, so cached renders of a model that imports them go stale. It is a count
/// of the changes made, not a hash of the bytes: every render and every layout asks for it, and hashing a 100 MB mesh
/// each time was a cost of its own.
pub fn fingerprint() -> u64 {
    REVISION.load(Ordering::SeqCst)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetInfo {
    pub name: String,
    pub bytes: usize,
    pub triangles: usize,
    /// Axis-aligned bounds in the file's own units: `[min, max]`.
    pub bounds: Option<[[f64; 3]; 2]>,
    /// Set when the file was open or non-manifold and was repaired on the way in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repair: Option<RepairReport>,
}

fn info(name: &str, bytes: &[u8]) -> AssetInfo {
    let mesh = Mesh::from_stl(bytes);
    let mut bounds: Option<[[f64; 3]; 2]> = None;
    for &p in &mesh.verts {
        let b = bounds.get_or_insert([p, p]);
        for k in 0..3 {
            b[0][k] = b[0][k].min(p[k]);
            b[1][k] = b[1][k].max(p[k]);
        }
    }
    AssetInfo { name: name.to_owned(), bytes: bytes.len(), triangles: mesh.tris.len(), bounds, repair: None }
}

/// What was worked out about each stored file, kept while the file is the same one (an `Arc` held here cannot be freed
/// and reused for other bytes), so listing the files does not parse every mesh again.
fn info_cache() -> std::sync::MutexGuard<'static, BTreeMap<String, (Arc<Vec<u8>>, AssetInfo)>> {
    static C: OnceLock<Mutex<BTreeMap<String, (Arc<Vec<u8>>, AssetInfo)>>> = OnceLock::new();
    C.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner())
}

pub fn list() -> Vec<AssetInfo> {
    let files: Vec<(String, Arc<Vec<u8>>)> = lock().iter().map(|(n, b)| (n.clone(), b.clone())).collect();
    let mut cache = info_cache();
    cache.retain(|n, _| files.iter().any(|(m, _)| m == n));
    files
        .into_iter()
        .map(|(name, bytes)| match cache.get(&name) {
            Some((held, known)) if Arc::ptr_eq(held, &bytes) => known.clone(),
            _ => {
                let fresh = info(&name, &bytes);
                cache.insert(name, (bytes, fresh.clone()));
                fresh
            }
        })
        .collect()
}

/// A file name usable inside `import("...")` and a zip entry: letters, digits, `.`, `-`, `_`.
fn clean_name(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let stem = base.strip_suffix(".stl").or_else(|| base.strip_suffix(".STL")).unwrap_or(base);
    let mut s: String = stem
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    if s.is_empty() {
        s = "mesh".into();
    }
    format!("{s}.stl")
}

/// The bytes with open or non-manifold geometry repaired, plus what was done. The file is kept
/// as it came when it is already clean or when repairing would not leave it better.
fn repaired(bytes: Vec<u8>) -> (Vec<u8>, Option<RepairReport>) {
    let mesh = Mesh::from_stl(&bytes);
    if meshtools::is_clean(&meshtools::analyze(&mesh)) {
        return (bytes, None);
    }
    let (fixed, report) = meshtools::repair(&mesh);
    let defects = |s: &meshtools::MeshStats| s.open_edges + s.non_manifold_edges + s.winding_edges;
    if fixed.tris.is_empty() || defects(&report.after) >= defects(&report.before) {
        return (bytes, None);
    }
    (fixed.to_binary_stl(), Some(report))
}

/// Repairs the stored file `name` in place. Returns None if there is no such file; the report's
/// `after` shows what is left when the damage was more than could be fixed.
pub fn repair(name: &str) -> Option<(AssetInfo, bool)> {
    let bytes = get(name)?;
    let (new, report) = repaired(bytes.to_vec());
    let changed = report.is_some();
    let mut g = lock();
    if changed {
        g.insert(name.to_owned(), Arc::new(new.clone()));
    }
    drop(g);
    if changed {
        self::changed();
    }
    Some((AssetInfo { repair: report, ..info(name, &new) }, changed))
}

/// Replaces the bytes of the stored file `name` (a sculpted version of it, from the Sculpt window). Returns None if there
/// is no such file or the new bytes hold no triangles; the old file is then left as it was.
pub fn replace_stl(name: &str, bytes: Vec<u8>) -> Option<AssetInfo> {
    let probe = replace_stl_keeping_edits(name, bytes)?;
    // a hand-sculpted file cannot be replayed from the list: it becomes the new starting point
    let mut e = edits();
    e.base.remove(name);
    e.ops.remove(name);
    Some(probe)
}

fn replace_stl_keeping_edits(name: &str, bytes: Vec<u8>) -> Option<AssetInfo> {
    let probe = info(name, &bytes);
    if probe.triangles == 0 {
        return None;
    }
    let mut g = lock();
    let slot = g.get_mut(name)?;
    *slot = Arc::new(bytes);
    drop(g);
    changed();
    Some(probe)
}

/// Adds an STL (binary or ASCII) under a name derived from `file_name`, never replacing another
/// file: a clash gets `-2`, `-3`, ... Rejects files with no triangles.
pub fn add_stl(file_name: &str, bytes: Vec<u8>) -> Result<AssetInfo, String> {
    let mut probe = info("", &bytes);
    if probe.triangles == 0 {
        return Err("this file has no triangles; only STL (binary or ASCII) can be imported".into());
    }
    let (bytes, report) = repaired(bytes);
    if report.is_some() {
        probe = AssetInfo { repair: report, ..info("", &bytes) };
    }
    let wanted = clean_name(file_name);
    let mut g = lock();
    let mut name = wanted.clone();
    let stem = wanted.trim_end_matches(".stl").to_owned();
    let mut n = 2;
    while g.contains_key(&name) {
        name = format!("{stem}-{n}.stl");
        n += 1;
    }
    g.insert(name.clone(), Arc::new(bytes));
    drop(g);
    changed();
    Ok(AssetInfo { name, ..probe })
}

#[cfg(test)]
mod tests {
    use super::*;

    use super::TEST_TURN as TURN;

    fn tetra() -> Vec<u8> {
        let tris = [
            [[0., 0., 0.], [10., 0., 0.], [0., 10., 0.]],
            [[0., 0., 0.], [0., 0., 10.], [10., 0., 0.]],
            [[0., 0., 0.], [0., 10., 0.], [0., 0., 10.]],
            [[10., 0., 0.], [0., 0., 10.], [0., 10., 0.]],
        ];
        let mut out = vec![0u8; 80];
        out.extend((tris.len() as u32).to_le_bytes());
        for t in tris {
            out.extend([0u8; 12]);
            for v in t {
                for c in v {
                    out.extend((c as f32).to_le_bytes());
                }
            }
            out.extend([0u8; 2]);
        }
        out
    }

    #[test]
    fn names_are_cleaned_and_unique() {
        assert_eq!(clean_name("/a/b/My Ring (v2).STL"), "My_Ring__v2_.stl");
        assert_eq!(clean_name(""), "mesh.stl");
    }

    #[test]
    fn import_renders_and_can_be_cut() {
        let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
        replace_all([]);
        let a = add_stl("part.stl", tetra()).unwrap();
        let b = add_stl("part.stl", tetra()).unwrap();
        assert_eq!(a.name, "part.stl");
        assert_eq!(b.name, "part-2.stl");
        assert_eq!(a.triangles, 4);
        assert_eq!(a.bounds.unwrap()[1], [10.0, 10.0, 10.0]);
        assert!(get("../../part.stl").is_some());
        assert!(add_stl("bad.stl", vec![1, 2, 3]).is_err());

        let whole = crate::render::render_plain("import(\"part.stl\");".into()).unwrap();
        let cut = crate::render::render_plain(
            "difference(){ import(\"part.stl\"); translate([-1,-1,5]) cube(20); }".into(),
        )
        .unwrap();
        assert!(!whole.mesh.tris.is_empty());
        assert!(!cut.mesh.tris.is_empty());
        assert_ne!(whole.mesh.tris.len(), cut.mesh.tris.len());
        replace_all([]);
    }

    /// The shape of source the Import dialog writes (see `src/importScad.ts`): variables, then a
    /// `difference()` with half-space and box cutters.
    #[test]
    fn dialog_style_cuts_remove_the_right_sections() {
        let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
        replace_all([]);
        add_stl("part.stl", tetra()).unwrap();
        let zmax = |src: &str| {
            let m = crate::render::render_plain(src.into()).unwrap().mesh;
            m.verts.iter().map(|v| v[2]).fold(f64::MIN, f64::max)
        };
        let xmin = |src: &str| {
            let m = crate::render::render_plain(src.into()).unwrap().mesh;
            m.verts.iter().map(|v| v[0]).fold(f64::MAX, f64::min)
        };
        let above = "part_cut1_z = 5; // [-1:0.1:11]\n\
            difference() {\n  import(\"part.stl\");\n  translate([-110, -110, part_cut1_z]) cube([110 * 2, 110 * 2, 110]);\n}\n";
        assert!((zmax(above) - 5.0).abs() < 1e-6, "{}", zmax(above));
        let below = "part_cut2_x = 2; // [-1:0.1:11]\n\
            difference() {\n  import(\"part.stl\");\n  translate([part_cut2_x - 110, -110, -110]) cube([110, 110 * 2, 110 * 2]);\n}\n";
        assert!((xmin(below) - 2.0).abs() < 1e-6, "{}", xmin(below));
        replace_all([]);
    }

    #[test]
    fn the_fingerprint_moves_with_every_change_and_only_then() {
        let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
        replace_all([]);
        let f0 = fingerprint();
        let name = add_stl("fp.stl", tetra()).unwrap().name;
        let f1 = fingerprint();
        assert_ne!(f0, f1, "adding a file");
        let _ = get(&name);
        let _ = list();
        assert_eq!(fingerprint(), f1, "reading changes nothing");
        replace_stl(&name, tetra()).unwrap();
        let f2 = fingerprint();
        assert_ne!(f1, f2, "replacing a file");
        assert!(remove(&name));
        assert_ne!(f2, fingerprint(), "removing a file");
        let f3 = fingerprint();
        assert!(!remove(&name));
        assert_eq!(f3, fingerprint(), "removing nothing changes nothing");
        replace_all([]);
    }

    #[test]
    fn the_listing_is_remembered_until_a_file_changes() {
        let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
        replace_all([]);
        let name = add_stl("listed.stl", tetra()).unwrap().name;
        let first = list();
        let again = list();
        assert_eq!(first.len(), 1);
        assert_eq!((first[0].triangles, first[0].bytes), (again[0].triangles, again[0].bytes));
        // a different mesh under the same name is not answered from memory
        let bigger = {
            let mut m = Mesh::from_stl(&tetra());
            let extra = m.tris.clone();
            let base = m.verts.len() as u32;
            m.verts.extend(m.verts.clone().iter().map(|v| [v[0] + 10.0, v[1], v[2]]));
            m.tris.extend(extra.iter().map(|t| [t[0] + base, t[1] + base, t[2] + base]));
            m.to_binary_stl()
        };
        replace_stl(&name, bigger).unwrap();
        let after = list();
        assert_eq!(after[0].triangles, first[0].triangles * 2);
        assert!(remove(&name));
        assert!(list().is_empty());
        replace_all([]);
    }
}
