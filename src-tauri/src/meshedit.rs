//! Editing an imported mesh with local, numeric operations the agent can call (`mesh-sculpt`,
//! `mesh-move`, `mesh-scale`, `mesh-refine`). They are the brushes of the Sculpt window with the
//! pointer replaced by a point and a radius, so a user's strokes and an agent's commands do the
//! same thing: displace the vertices near a point by a smooth falloff.
//!
//! Everything is in the mesh's own coordinates (the file's units, before any transform in the
//! OpenSCAD source). Amounts are in those units, so "raise by 0.4" means 0.4 mm on a mm file.

use std::collections::{HashMap, HashSet};

use openrscad_geom::Mesh;
use serde::{Deserialize, Serialize};

use crate::bvh::moller;

type V3 = [f64; 3];

/// Same ceiling as the Sculpt window.
pub const MAX_TRIANGLES: usize = 2_000_000;
const WELD_EPS: f64 = 1e-4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Push along one direction (the surface normal there, unless given).
    Draw,
    /// Push every vertex along its own normal: thickens or thins.
    Inflate,
    /// Relax toward the neighbours.
    Smooth,
    /// Press onto the average plane of the patch.
    Flatten,
}

impl Mode {
    pub fn parse(s: &str) -> Result<Mode, String> {
        Ok(match s {
            "draw" => Mode::Draw,
            "inflate" => Mode::Inflate,
            "smooth" => Mode::Smooth,
            "flatten" => Mode::Flatten,
            _ => return Err(format!("unknown mode {s:?}; use draw, inflate, smooth or flatten")),
        })
    }
}

/// Where an operation acts: a sphere with a smooth falloff, or the whole mesh.
#[derive(Debug, Clone, Copy)]
pub struct Region {
    pub center: V3,
    /// Infinite for the whole mesh.
    pub radius: f64,
}

/// How the effect of a brush fades from the centre to the edge of its radius.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Falloff {
    /// Full effect everywhere inside the radius, none outside: the patch moves as one piece.
    None,
    Linear,
    #[default]
    Smooth,
}

impl Falloff {
    pub fn parse(s: &str) -> Result<Falloff, String> {
        Ok(match s {
            "none" => Falloff::None,
            "linear" => Falloff::Linear,
            "smooth" => Falloff::Smooth,
            _ => return Err(format!("unknown falloff {s:?}; use none, linear or smooth")),
        })
    }
}

/// `(1 - t²)²`: 1 at the centre, 0 at the edge. The Sculpt window uses the same curve.
fn falloff(t: f64) -> f64 {
    let s = 1.0 - t * t;
    s * s
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn mul(a: V3, k: f64) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn len(a: V3) -> f64 {
    dot(a, a).sqrt()
}
fn unit(a: V3) -> Option<V3> {
    let l = len(a);
    (l > 1e-12).then(|| mul(a, 1.0 / l))
}

/// Weight of `p` for the region: 0 outside, up to 1 at the centre.
fn weight(r: &Region, p: V3) -> f64 {
    weight_with(r, p, Falloff::Smooth)
}

fn weight_with(r: &Region, p: V3, f: Falloff) -> f64 {
    if r.radius.is_infinite() {
        return 1.0;
    }
    let d = len(sub(p, r.center));
    if d >= r.radius {
        return 0.0;
    }
    match f {
        Falloff::None => 1.0,
        Falloff::Linear => 1.0 - d / r.radius,
        Falloff::Smooth => falloff(d / r.radius),
    }
}

/// Reads an STL the way the Sculpt window does: coincident corners welded into one surface.
pub fn load(bytes: &[u8]) -> Mesh {
    Mesh::from_stl(bytes).welded(WELD_EPS)
}

pub fn bounds(m: &Mesh) -> Option<(V3, V3)> {
    m.bbox()
}

/// Area-weighted vertex normals, unit length (zero for a vertex with no usable triangle).
pub fn vertex_normals(m: &Mesh) -> Vec<V3> {
    let mut n = vec![[0.0; 3]; m.verts.len()];
    for t in &m.tris {
        let [a, b, c] = t.map(|i| m.verts[i as usize]);
        let f = cross(sub(b, a), sub(c, a)); // length = 2 × area
        for &i in t {
            n[i as usize] = add(n[i as usize], f);
        }
    }
    n.into_iter().map(|v| unit(v).unwrap_or([0.0; 3])).collect()
}

/// For each vertex, the vertices it shares an edge with.
fn neighbours(m: &Mesh) -> Vec<Vec<u32>> {
    let mut nb: Vec<Vec<u32>> = vec![Vec::new(); m.verts.len()];
    for t in &m.tris {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            nb[a as usize].push(b);
            nb[b as usize].push(a);
        }
    }
    for l in &mut nb {
        l.sort_unstable();
        l.dedup();
    }
    nb
}

/// The centres an operation runs at: the one given, plus its reflections across the planes through
/// the mesh's middle for each mirrored axis. The `V3` says which components of a direction or a
/// displacement flip with it.
pub fn mirrored(m: &Mesh, center: V3, axes: [bool; 3]) -> Vec<(V3, V3)> {
    let mid = bounds(m).map_or([0.0; 3], |(lo, hi)| mul(add(lo, hi), 0.5));
    let mut out = vec![(center, [1.0; 3])];
    for k in 0..3 {
        if !axes[k] {
            continue;
        }
        let more: Vec<(V3, V3)> = out
            .iter()
            .map(|&(mut c, mut s)| {
                c[k] = 2.0 * mid[k] - c[k];
                s[k] = -s[k];
                (c, s)
            })
            .collect();
        out.extend(more);
    }
    out
}

/// Reads the mirror letters of `--mirror`: any of x, y, z.
pub fn parse_axes(s: &str) -> Result<[bool; 3], String> {
    let mut a = [false; 3];
    for c in s.chars() {
        match c.to_ascii_lowercase() {
            'x' => a[0] = true,
            'y' => a[1] = true,
            'z' => a[2] = true,
            ',' | ' ' => {}
            _ => return Err(format!("{s:?} is not a list of axes; use letters from x, y, z")),
        }
    }
    Ok(a)
}

// ------------------------------------------------------------------ subdividing

/// Splits edges longer than `max_edge` whose midpoint lies inside the region, longest edge of each
/// triangle first, until none is left (or the triangle ceiling is reached). Returns the triangles
/// added. New vertices sit on the old edges, so the shape does not change; it only gets room.
pub fn refine(m: &mut Mesh, region: &Region, max_edge: f64, max_tris: usize) -> usize {
    let start = m.tris.len();
    for _ in 0..12 {
        let key = |a: u32, b: u32| if a < b { (a, b) } else { (b, a) };
        let mut split: HashSet<(u32, u32)> = HashSet::new();
        for t in &m.tris {
            let mut best = (0.0, 0usize);
            for k in 0..3 {
                let l = len(sub(m.verts[t[k] as usize], m.verts[t[(k + 1) % 3] as usize]));
                if l > best.0 {
                    best = (l, k);
                }
            }
            if best.0 <= max_edge {
                continue;
            }
            let (a, b) = (t[best.1], t[(best.1 + 1) % 3]);
            let mid = mul(add(m.verts[a as usize], m.verts[b as usize]), 0.5);
            if weight(region, mid) > 0.0 || region.radius.is_infinite() {
                split.insert(key(a, b));
            }
        }
        if split.is_empty() || m.tris.len() + split.len() * 2 > max_tris {
            break;
        }
        let mut mids: HashMap<(u32, u32), u32> = HashMap::new();
        for &(a, b) in &split {
            let p = mul(add(m.verts[a as usize], m.verts[b as usize]), 0.5);
            m.verts.push(p);
            mids.insert((a, b), (m.verts.len() - 1) as u32);
        }
        let mut out: Vec<[u32; 3]> = Vec::with_capacity(m.tris.len() + split.len() * 2);
        for &t in &m.tris {
            let mid = [
                mids.get(&key(t[0], t[1])).copied(),
                mids.get(&key(t[1], t[2])).copied(),
                mids.get(&key(t[2], t[0])).copied(),
            ];
            let hit = mid.iter().filter(|x| x.is_some()).count();
            match hit {
                0 => out.push(t),
                3 => {
                    let [ab, bc, ca] = mid.map(Option::unwrap);
                    out.extend([[t[0], ab, ca], [ab, t[1], bc], [ca, bc, t[2]], [ab, bc, ca]]);
                }
                1 => {
                    // rotate so the split edge is the first one: (a, b) with c opposite
                    let k = mid.iter().position(Option::is_some).unwrap();
                    let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
                    let ab = mid[k].unwrap();
                    out.extend([[a, ab, c], [ab, b, c]]);
                }
                _ => {
                    // rotate so the edge left whole is (b, c); a is where the two cuts meet
                    let k = mid.iter().position(Option::is_none).unwrap();
                    let (a, b, c) = (t[(k + 2) % 3], t[k], t[(k + 1) % 3]);
                    let ab = mid[(k + 2) % 3].unwrap();
                    let ca = mid[(k + 1) % 3].unwrap();
                    out.push([a, ab, ca]);
                    // the quad ab, b, c, ca, cut along its shorter diagonal
                    let d1 = len(sub(m.verts[b as usize], m.verts[ca as usize]));
                    let d2 = len(sub(m.verts[ab as usize], m.verts[c as usize]));
                    if d1 <= d2 {
                        out.extend([[ab, b, ca], [b, c, ca]]);
                    } else {
                        out.extend([[ab, b, c], [ab, c, ca]]);
                    }
                }
            }
        }
        m.tris = out;
    }
    m.tris.len().saturating_sub(start)
}

// ------------------------------------------------------------------ the brushes

/// What a brush did, for the agent's report.
#[derive(Debug, Default, Clone)]
pub struct Moved {
    pub vertices: usize,
    /// Largest displacement of any vertex.
    pub max: f64,
}

fn apply(m: &mut Mesh, delta: &[V3]) -> Moved {
    let mut r = Moved::default();
    for (p, d) in m.verts.iter_mut().zip(delta) {
        let l = len(*d);
        if l > 0.0 {
            *p = add(*p, *d);
            r.vertices += 1;
            r.max = r.max.max(l);
        }
    }
    r
}

/// The surface direction at a centre: the weighted mean of the normals of the vertices close to it
/// (the inner third of the brush, so a steep patch does not tilt it).
fn patch_normal(m: &Mesh, nor: &[V3], reg: &Region) -> V3 {
    let inner = Region { center: reg.center, radius: reg.radius * 0.35 };
    let mut s = [0.0; 3];
    for (p, n) in m.verts.iter().zip(nor) {
        s = add(s, mul(*n, weight(&inner, *p)));
    }
    unit(s).unwrap_or([0.0, 0.0, 1.0])
}

/// One brush at one or more centres (mirrors). `amount` is a distance for draw and inflate (negative
/// goes in), and a strength from 0 to 1 for smooth and flatten.
pub fn brush(
    m: &mut Mesh,
    mode: Mode,
    at: &[(V3, V3)],
    radius: f64,
    amount: f64,
    dir: Option<V3>,
    passes: usize,
) -> Moved {
    let nor = vertex_normals(m);
    let mut delta = vec![[0.0; 3]; m.verts.len()];
    match mode {
        Mode::Draw | Mode::Inflate => {
            for &(c, sign) in at {
                let reg = Region { center: c, radius };
                let d = dir
                    .and_then(|d| unit([d[0] * sign[0], d[1] * sign[1], d[2] * sign[2]]))
                    .unwrap_or_else(|| patch_normal(m, &nor, &reg));
                for (i, p) in m.verts.iter().enumerate() {
                    let w = weight(&reg, *p);
                    if w > 0.0 {
                        let along = if mode == Mode::Draw { d } else { nor[i] };
                        delta[i] = add(delta[i], mul(along, amount * w));
                    }
                }
            }
            apply(m, &delta)
        }
        Mode::Flatten => {
            let k = amount.clamp(0.0, 1.0);
            for &(c, sign) in at {
                let reg = Region { center: c, radius };
                let mut mean = [0.0; 3];
                let mut total = 0.0;
                for (p, _) in m.verts.iter().zip(&nor) {
                    let w = weight(&reg, *p);
                    mean = add(mean, mul(*p, w));
                    total += w;
                }
                if total <= 0.0 {
                    continue;
                }
                let origin = mul(mean, 1.0 / total);
                let d = dir
                    .and_then(|d| unit([d[0] * sign[0], d[1] * sign[1], d[2] * sign[2]]))
                    .unwrap_or_else(|| patch_normal(m, &nor, &reg));
                for (i, p) in m.verts.iter().enumerate() {
                    let w = weight(&reg, *p);
                    if w > 0.0 {
                        let off = dot(sub(*p, origin), d);
                        delta[i] = sub(delta[i], mul(d, off * (k * w).min(1.0)));
                    }
                }
            }
            apply(m, &delta)
        }
        Mode::Smooth => {
            let k = amount.clamp(0.0, 1.0);
            let nb = neighbours(m);
            let regs: Vec<Region> = at.iter().map(|&(c, _)| Region { center: c, radius }).collect();
            let w: Vec<f64> = m
                .verts
                .iter()
                .map(|p| regs.iter().map(|r| weight(r, *p)).fold(0.0, f64::max))
                .collect();
            let before = m.verts.clone();
            for _ in 0..passes.max(1) {
                let cur = m.verts.clone();
                for i in 0..cur.len() {
                    if w[i] <= 0.0 || nb[i].is_empty() {
                        continue;
                    }
                    let mut s = [0.0; 3];
                    for &j in &nb[i] {
                        s = add(s, cur[j as usize]);
                    }
                    let avg = mul(s, 1.0 / nb[i].len() as f64);
                    m.verts[i] = add(cur[i], mul(sub(avg, cur[i]), (k * w[i]).min(1.0)));
                }
            }
            let mut r = Moved::default();
            for (a, b) in before.iter().zip(&m.verts) {
                let l = len(sub(*b, *a));
                if l > 0.0 {
                    r.vertices += 1;
                    r.max = r.max.max(l);
                }
            }
            r
        }
    }
}

/// Moves the patch under each centre by `by` (mirrored centres move by the mirrored vector).
pub fn grab(m: &mut Mesh, at: &[(V3, V3)], radius: f64, by: V3, fall: Falloff) -> Moved {
    let mut delta = vec![[0.0; 3]; m.verts.len()];
    for &(c, sign) in at {
        let reg = Region { center: c, radius };
        let v = [by[0] * sign[0], by[1] * sign[1], by[2] * sign[2]];
        for (i, p) in m.verts.iter().enumerate() {
            let w = weight_with(&reg, *p, fall);
            if w > 0.0 {
                delta[i] = add(delta[i], mul(v, w));
            }
        }
    }
    apply(m, &delta)
}

/// Scales the surface about each centre by `factor` on the chosen axes, fading to nothing at the
/// edge of the region. With an infinite radius it scales the whole mesh about the centre.
pub fn scale(m: &mut Mesh, at: &[(V3, V3)], radius: f64, factor: f64, axes: [bool; 3]) -> Moved {
    let mut delta = vec![[0.0; 3]; m.verts.len()];
    for &(c, _) in at {
        let reg = Region { center: c, radius };
        for (i, p) in m.verts.iter().enumerate() {
            let w = weight(&reg, *p);
            if w > 0.0 {
                let off = sub(*p, c);
                for k in 0..3 {
                    if axes[k] {
                        delta[i][k] += off[k] * (factor - 1.0) * w;
                    }
                }
            }
        }
    }
    apply(m, &delta)
}

// ------------------------------------------------------------------ the operation list

/// One recorded edit of an imported mesh. The list of these, replayed on the file as it was
/// imported, gives the file as it is now, so any step can be dropped or undone later. `radius` is
/// None for "the whole mesh"; `edge` is None for the default (radius / 8); `refine` says whether
/// triangles around the centres were split first.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum MeshOp {
    Sculpt {
        mode: String,
        at: V3,
        radius: Option<f64>,
        amount: f64,
        dir: Option<V3>,
        passes: usize,
        mirror: [bool; 3],
        edge: Option<f64>,
        refine: bool,
    },
    Move {
        at: V3,
        radius: f64,
        by: V3,
        mirror: [bool; 3],
        edge: Option<f64>,
        refine: bool,
        #[serde(default)]
        falloff: Falloff,
    },
    /// The vertex nearest to `at` moves by `by`, alone.
    Vertex { at: V3, by: V3, mirror: [bool; 3] },
    Scale {
        at: Option<V3>,
        radius: Option<f64>,
        factor: f64,
        axes: [bool; 3],
        mirror: [bool; 3],
        edge: Option<f64>,
        refine: bool,
    },
    Refine { at: V3, radius: f64, edge: f64 },
}

fn axes_text(a: [bool; 3]) -> String {
    ["x", "y", "z"].iter().zip(a).filter(|(_, on)| *on).map(|(l, _)| *l).collect()
}

fn pt(v: V3) -> String {
    format!("{},{},{}", fmt(v[0]), fmt(v[1]), fmt(v[2]))
}

fn fmt(v: f64) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

impl MeshOp {
    /// One line for `mesh-ops`.
    pub fn describe(&self) -> String {
        let reach = |r: &Option<f64>| r.map_or("--all".to_string(), |r| format!("--radius {}", fmt(r)));
        let mir = |m: &[bool; 3]| if m.iter().any(|b| *b) { format!(" --mirror {}", axes_text(*m)) } else { String::new() };
        match self {
            MeshOp::Sculpt { mode, at, radius, amount, dir, passes, mirror, .. } => format!(
                "sculpt {mode} --at {} {} --amount {}{}{}{}",
                pt(*at),
                reach(radius),
                fmt(*amount),
                dir.map_or(String::new(), |d| format!(" --dir {}", pt(d))),
                if mode == "smooth" { format!(" --passes {passes}") } else { String::new() },
                mir(mirror)
            ),
            MeshOp::Move { at, radius, by, mirror, falloff, .. } => format!(
                "move --at {} --radius {} --by {}{}{}",
                pt(*at),
                fmt(*radius),
                pt(*by),
                if *falloff == Falloff::Smooth { String::new() } else { format!(" --falloff {falloff:?}").to_lowercase() },
                mir(mirror)
            ),
            MeshOp::Vertex { at, by, mirror } => format!("vertex --at {} --by {}{}", pt(*at), pt(*by), mir(mirror)),
            MeshOp::Scale { at, radius, factor, axes, mirror, .. } => format!(
                "scale --factor {}{}{} {}{}",
                fmt(*factor),
                if *axes == [true; 3] { String::new() } else { format!(" --axis {}", axes_text(*axes)) },
                at.map_or(String::new(), |a| format!(" --at {}", pt(a))),
                reach(radius),
                mir(mirror)
            ),
            MeshOp::Refine { at, radius, edge } => format!("refine --at {} --radius {} --edge {}", pt(*at), fmt(*radius), fmt(*edge)),
        }
    }
}

/// What running an operation did.
#[derive(Debug, Default, Clone)]
pub struct Ran {
    pub moved: Moved,
    /// Triangles added by splitting.
    pub added: usize,
}

fn split_around(m: &mut Mesh, at: &[(V3, V3)], radius: Option<f64>, edge: Option<f64>, refine_on: bool) -> usize {
    let Some(radius) = radius.filter(|_| refine_on) else { return 0 };
    let diag = bounds(m).map_or(1.0, |(lo, hi)| len(sub(hi, lo)));
    let edge = edge.unwrap_or((radius / 8.0).max(diag / 1500.0));
    at.iter().map(|&(c, _)| refine(m, &Region { center: c, radius }, edge, MAX_TRIANGLES)).sum()
}

/// Runs one operation on a mesh. Errors are things the caller got wrong (an unknown mode).
pub fn run(m: &mut Mesh, op: &MeshOp) -> Result<Ran, String> {
    match op {
        MeshOp::Sculpt { mode, at, radius, amount, dir, passes, mirror, edge, refine } => {
            let mode = Mode::parse(mode)?;
            let centres = mirrored(m, *at, *mirror);
            let added = split_around(m, &centres, *radius, *edge, *refine);
            let moved = brush(m, mode, &centres, radius.unwrap_or(f64::INFINITY), *amount, *dir, *passes);
            Ok(Ran { moved, added })
        }
        MeshOp::Move { at, radius, by, mirror, edge, refine, falloff } => {
            let centres = mirrored(m, *at, *mirror);
            let added = split_around(m, &centres, Some(*radius), *edge, *refine);
            Ok(Ran { moved: grab(m, &centres, *radius, *by, *falloff), added })
        }
        MeshOp::Vertex { at, by, mirror } => {
            let mut delta = vec![[0.0; 3]; m.verts.len()];
            for (c, sign) in mirrored(m, *at, *mirror) {
                if let Some(i) = nearest_vertex(m, c) {
                    delta[i] = add(delta[i], [by[0] * sign[0], by[1] * sign[1], by[2] * sign[2]]);
                }
            }
            Ok(Ran { moved: apply(m, &delta), added: 0 })
        }
        MeshOp::Scale { at, radius, factor, axes, mirror, edge, refine } => {
            let mid = bounds(m).map_or([0.0; 3], |(lo, hi)| mul(add(lo, hi), 0.5));
            let centres = mirrored(m, at.unwrap_or(mid), *mirror);
            let added = split_around(m, &centres, *radius, *edge, *refine);
            Ok(Ran { moved: scale(m, &centres, radius.unwrap_or(f64::INFINITY), *factor, *axes), added })
        }
        MeshOp::Refine { at, radius, edge } => {
            let added = refine(m, &Region { center: *at, radius: *radius }, *edge, MAX_TRIANGLES);
            Ok(Ran { moved: Moved::default(), added })
        }
    }
}

// ------------------------------------------------------------------ single vertices

/// Index of the vertex nearest to `p`.
pub fn nearest_vertex(m: &Mesh, p: V3) -> Option<usize> {
    m.verts
        .iter()
        .enumerate()
        .map(|(i, v)| (i, len(sub(*v, p))))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// A vertex as the agent sees it.
#[derive(Debug, Clone)]
pub struct VertexInfo {
    pub point: V3,
    pub normal: V3,
    /// Distance from the query point.
    pub dist: f64,
    /// Length of the longest edge at the vertex: how coarse the mesh is there.
    pub edge: f64,
}

/// The `limit` vertices nearest to `p` within `radius`, nearest first, and how many lie within it.
pub fn vertices_near(m: &Mesh, p: V3, radius: f64, limit: usize) -> (Vec<VertexInfo>, usize) {
    let nor = vertex_normals(m);
    let mut edge = vec![0.0f64; m.verts.len()];
    for t in &m.tris {
        for k in 0..3 {
            let (a, b) = (t[k] as usize, t[(k + 1) % 3] as usize);
            let l = len(sub(m.verts[a], m.verts[b]));
            edge[a] = edge[a].max(l);
            edge[b] = edge[b].max(l);
        }
    }
    let mut found: Vec<VertexInfo> = m
        .verts
        .iter()
        .enumerate()
        .filter_map(|(i, v)| {
            let d = len(sub(*v, p));
            (d <= radius).then(|| VertexInfo { point: *v, normal: nor[i], dist: d, edge: edge[i] })
        })
        .collect();
    let total = found.len();
    found.sort_by(|a, b| a.dist.total_cmp(&b.dist));
    found.truncate(limit);
    (found, total)
}

// ------------------------------------------------------------------ reading the surface

/// What lies at a point of the mesh.
#[derive(Debug, Clone)]
pub struct Surface {
    pub point: V3,
    pub normal: V3,
    /// Distance from the origin of the query.
    pub dist: f64,
}

fn tri_normal(m: &Mesh, t: &[u32; 3]) -> V3 {
    let [a, b, c] = t.map(|i| m.verts[i as usize]);
    unit(cross(sub(b, a), sub(c, a))).unwrap_or([0.0, 0.0, 1.0])
}

/// The first surface along a ray, or with no direction the vertex nearest to the point.
pub fn probe(m: &Mesh, from: V3, dir: Option<V3>) -> Option<Surface> {
    match dir {
        Some(d) => {
            let d = unit(d)?;
            let mut best: Option<(f64, usize)> = None;
            for (ti, t) in m.tris.iter().enumerate() {
                let [a, b, c] = t.map(|i| m.verts[i as usize]);
                if let Some(h) = moller(from, d, a, b, c)
                    && h > 0.0
                    && best.is_none_or(|(bh, _)| h < bh)
                {
                    best = Some((h, ti));
                }
            }
            best.map(|(h, ti)| Surface {
                point: add(from, mul(d, h)),
                normal: tri_normal(m, &m.tris[ti]),
                dist: h,
            })
        }
        None => {
            let nor = vertex_normals(m);
            let (i, dist) = m
                .verts
                .iter()
                .enumerate()
                .map(|(i, v)| (i, len(sub(*v, from))))
                .min_by(|a, b| a.1.total_cmp(&b.1))?;
            Some(Surface { point: m.verts[i], normal: nor[i], dist })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flat square plate of `n`×`n` cells, 10 wide, in the z = 0 plane, normals up.
    fn plate(n: u32) -> Mesh {
        let mut m = Mesh::new();
        for j in 0..=n {
            for i in 0..=n {
                m.verts.push([i as f64 * 10.0 / n as f64, j as f64 * 10.0 / n as f64, 0.0]);
            }
        }
        let at = |i: u32, j: u32| j * (n + 1) + i;
        for j in 0..n {
            for i in 0..n {
                m.tris.push([at(i, j), at(i + 1, j), at(i + 1, j + 1)]);
                m.tris.push([at(i, j), at(i + 1, j + 1), at(i, j + 1)]);
            }
        }
        m
    }

    fn zmax(m: &Mesh) -> f64 {
        m.verts.iter().map(|v| v[2]).fold(f64::MIN, f64::max)
    }

    #[test]
    fn draw_raises_the_centre_and_nothing_outside_the_radius() {
        let mut m = plate(20);
        let at = mirrored(&m, [5.0, 5.0, 0.0], [false; 3]);
        let r = brush(&mut m, Mode::Draw, &at, 3.0, 1.0, None, 1);
        assert!((zmax(&m) - 1.0).abs() < 1e-9, "{}", zmax(&m));
        assert!(r.vertices > 5 && r.max <= 1.0 + 1e-9);
        let far = m.verts.iter().filter(|v| len(sub(**v, [5.0, 5.0, 0.0])) >= 3.0);
        assert!(far.into_iter().all(|v| v[2] == 0.0));
        // going in is a negative amount
        brush(&mut m, Mode::Draw, &at, 3.0, -2.0, None, 1);
        let low = m.verts.iter().map(|v| v[2]).fold(f64::MAX, f64::min);
        assert!(low < -0.5, "{low}"); // the bump now sits 1 mm off the brush centre, so the falloff is under 1
    }

    #[test]
    fn smooth_and_flatten_pull_a_bump_back_down() {
        let mut m = plate(20);
        let at = mirrored(&m, [5.0, 5.0, 0.0], [false; 3]);
        brush(&mut m, Mode::Draw, &at, 3.0, 1.0, None, 1);
        let high = zmax(&m);
        brush(&mut m, Mode::Smooth, &at, 4.0, 1.0, None, 4);
        assert!(zmax(&m) < high * 0.8, "{} vs {high}", zmax(&m));
        brush(&mut m, Mode::Flatten, &at, 4.0, 1.0, None, 1);
        assert!(zmax(&m) < high * 0.8);
    }

    #[test]
    fn mirror_acts_on_both_sides() {
        let m = plate(10);
        let at = mirrored(&m, [2.0, 5.0, 0.0], [true, false, false]);
        assert_eq!(at.len(), 2);
        assert!((at[1].0[0] - 8.0).abs() < 1e-9 && at[1].1[0] == -1.0);
        let mut m = m;
        grab(&mut m, &at, 2.0, [1.0, 0.0, 0.0], Falloff::Smooth);
        let left = m.verts.iter().filter(|v| v[0] < 5.0).map(|v| v[0]).fold(f64::MIN, f64::max);
        let right = m.verts.iter().filter(|v| v[0] > 5.0).map(|v| v[0]).fold(f64::MAX, f64::min);
        assert!(left < 5.0 && right > 5.0);
    }

    #[test]
    fn refine_adds_room_without_changing_the_shape() {
        let mut m = plate(2);
        let area = |m: &Mesh| m.surface_area();
        let before = area(&m);
        let added = refine(&mut m, &Region { center: [5.0, 5.0, 0.0], radius: 4.0 }, 1.0, MAX_TRIANGLES);
        assert!(added > 10);
        assert!((area(&m) - before).abs() < 1e-6);
        assert!(m.verts.iter().all(|v| v[2] == 0.0));
        // closed seams: every interior edge is shared by two triangles
        let mut e: HashMap<(u32, u32), u32> = HashMap::new();
        for t in &m.tris {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                *e.entry((a.min(b), a.max(b))).or_default() += 1;
            }
        }
        assert!(e.values().all(|&n| n <= 2));
        // no cracks: no vertex sits in the middle of someone else's edge, so the open boundary
        // is still only the outline of the plate (4 × 2 edges, now possibly split once or twice)
        let open = e.values().filter(|&&n| n == 1).count();
        assert!((8..=24).contains(&open), "{open}");
    }

    #[test]
    fn scale_about_a_point_and_probe() {
        let mut m = plate(10);
        let at = mirrored(&m, [5.0, 5.0, 0.0], [false; 3]);
        scale(&mut m, &at, f64::INFINITY, 2.0, [true, true, false]);
        let (lo, hi) = bounds(&m).unwrap();
        assert!((hi[0] - lo[0] - 20.0).abs() < 1e-9);
        let s = probe(&m, [0.0, 0.0, 5.0], Some([0.0, 0.0, -1.0])).unwrap();
        assert!((s.dist - 5.0).abs() < 1e-9 && s.normal[2].abs() > 0.99);
        let s = probe(&m, [4.9, 5.1, 3.0], None).unwrap();
        assert!(s.dist >= 3.0);
    }

    #[test]
    fn one_vertex_moves_alone_and_a_hard_falloff_moves_a_patch_rigidly() {
        let mut m = plate(10);
        let before = m.verts.clone();
        let op = MeshOp::Vertex { at: [5.2, 4.9, 0.0], by: [0.0, 0.0, 1.0], mirror: [false; 3] };
        let r = run(&mut m, &op).unwrap();
        assert_eq!(r.moved.vertices, 1);
        let moved: Vec<usize> = (0..m.verts.len()).filter(|&i| m.verts[i] != before[i]).collect();
        assert_eq!(moved.len(), 1);
        assert_eq!(before[moved[0]], [5.0, 5.0, 0.0]);
        // mirrored across x: the vertex at x = 5 is its own mirror and moves once, not twice
        let mut m = plate(10);
        let op = MeshOp::Vertex { at: [2.0, 5.0, 0.0], by: [0.0, 0.0, 1.0], mirror: [true, false, false] };
        assert_eq!(run(&mut m, &op).unwrap().moved.vertices, 2);
        let mut m = plate(10);
        let at = mirrored(&m, [5.0, 5.0, 0.0], [false; 3]);
        grab(&mut m, &at, 2.0, [0.0, 0.0, 1.0], Falloff::None);
        let lifted: Vec<f64> = m.verts.iter().filter(|v| v[2] != 0.0).map(|v| v[2]).collect();
        assert!(lifted.len() > 5 && lifted.iter().all(|z| *z == 1.0));
        let (near, total) = vertices_near(&m, [5.0, 5.0, 1.0], 1.5, 3);
        assert_eq!(near.len(), 3);
        assert!(total > 3 && near[0].dist <= near[1].dist && near[0].edge > 0.9);
        let json = serde_json::to_string(&op).unwrap();
        assert_eq!(serde_json::from_str::<MeshOp>(&json).unwrap(), op);
        // a Move saved before falloff existed still loads, as smooth
        let old = r#"{"op":"move","at":[0,0,0],"radius":1,"by":[0,0,1],"mirror":[false,false,false],"edge":null,"refine":true}"#;
        assert!(matches!(serde_json::from_str::<MeshOp>(old).unwrap(), MeshOp::Move { falloff: Falloff::Smooth, .. }));
    }

    #[test]
    fn stl_roundtrip_keeps_the_edit() {
        let mut m = plate(4);
        let at = mirrored(&m, [5.0, 5.0, 0.0], [false; 3]);
        grab(&mut m, &at, 6.0, [0.0, 0.0, 2.0], Falloff::Smooth);
        let back = load(&m.to_binary_stl());
        assert!((zmax(&back) - 2.0).abs() < 1e-4);
        assert_eq!(back.tris.len(), m.tris.len());
    }
}
