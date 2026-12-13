//! Preview mesh with everything the viewer needs already computed (smooth or flat normals, feature
//! edges, volume), so the UI thread only wraps the buffers.
//!
//! Layout, all little-endian and 4-byte aligned:
//! `u32 vertices | u32 triangles | u32 indexed (0 or 1) | u32 edge vertices | f32 volume |`
//! `f32 xyz positions | f32 xyz normals | u32 abc indices (only when indexed) | f32 xyz edge segments`.

use openrscad_geom::Mesh;
use rayon::prelude::*;

/// Size of the fixed header; a payload no longer than this holds no geometry.
pub const HEADER: usize = 20;

pub enum Shading {
    /// Smooth normals across edges flatter than `crease` (radians), indexed, with feature edges
    /// sharper than `edge_angle` (radians) as line segments. Same result as three.js'
    /// `toCreasedNormals` + `EdgesGeometry`.
    Creased { crease: f64, edge_angle: f64 },
    /// One normal per face, unindexed, no edges.
    Flat,
}

type V3 = [f64; 3];

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn unit(a: V3) -> V3 {
    let l = dot(a, a).sqrt();
    if l > 0.0 { [a[0] / l, a[1] / l, a[2] / l] } else { [0.0; 3] }
}

/// Volume from signed tetrahedra; assumes a closed mesh.
fn volume(mesh: &Mesh) -> f64 {
    // fixed-size chunks, summed in order: the same result on every run whatever the thread count
    let parts: Vec<f64> = mesh
        .tris
        .par_chunks(8192)
        .map(|ts| {
            let mut v = 0.0;
            for t in ts {
                let (a, b, c) = (mesh.verts[t[0] as usize], mesh.verts[t[1] as usize], mesh.verts[t[2] as usize]);
                v += dot(a, cross(b, c)) / 6.0;
            }
            v
        })
        .collect();
    parts.iter().sum::<f64>().abs()
}

fn push_f32(out: &mut Vec<u8>, v: [f64; 3]) {
    for c in v {
        out.extend_from_slice(&(c as f32).to_le_bytes());
    }
}

fn push_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

pub fn encode(mesh: &Mesh, shading: &Shading) -> Vec<u8> {
    if mesh.tris.is_empty() {
        return Vec::new();
    }
    let face_n: Vec<V3> = mesh
        .tris
        .par_iter()
        .map(|t| {
            let (a, b, c) = (mesh.verts[t[0] as usize], mesh.verts[t[1] as usize], mesh.verts[t[2] as usize]);
            cross(sub(b, a), sub(c, a)) // length is twice the area
        })
        .collect();
    let vol = volume(mesh);

    match shading {
        Shading::Flat => {
            let nt = mesh.tris.len();
            let mut out = Vec::with_capacity(HEADER + nt * 72);
            for v in [nt as u32 * 3, nt as u32, 0, 0] {
                push_u32(&mut out, v);
            }
            out.extend_from_slice(&(vol as f32).to_le_bytes());
            for t in &mesh.tris {
                for &i in t {
                    push_f32(&mut out, mesh.verts[i as usize]);
                }
            }
            for n in &face_n {
                let n = unit(*n);
                for _ in 0..3 {
                    push_f32(&mut out, n);
                }
            }
            out
        }
        Shading::Creased { crease, edge_angle } => {
            let (verts, normals, indices) = creased(mesh, &face_n, crease.cos());
            let edges = feature_edges(mesh, &face_n, edge_angle.cos());
            let mut out = Vec::with_capacity(HEADER + verts.len() * 24 + indices.len() * 4 + edges.len() * 12);
            for v in [verts.len() as u32, mesh.tris.len() as u32, 1, edges.len() as u32] {
                push_u32(&mut out, v);
            }
            out.extend_from_slice(&(vol as f32).to_le_bytes());
            for v in &verts {
                push_f32(&mut out, *v);
            }
            for n in &normals {
                push_f32(&mut out, *n);
            }
            for i in &indices {
                push_u32(&mut out, *i);
            }
            for e in &edges {
                push_f32(&mut out, *e);
            }
            out
        }
    }
}

/// Splits vertices where the surrounding faces disagree by more than the crease angle, and averages
/// (area-weighted) the normals of the faces that agree. Corners of one vertex whose normals come
/// out the same share an output vertex.
fn creased(mesh: &Mesh, face_n: &[V3], cos: f64) -> (Vec<V3>, Vec<V3>, Vec<u32>) {
    let nv = mesh.verts.len();
    // faces around each vertex, as a flat list with offsets
    let mut start = vec![0u32; nv + 1];
    for t in &mesh.tris {
        for &i in t {
            start[i as usize + 1] += 1;
        }
    }
    for i in 0..nv {
        start[i + 1] += start[i];
    }
    let mut fill = start.clone();
    let mut around = vec![0u32; mesh.tris.len() * 3];
    for (f, t) in mesh.tris.iter().enumerate() {
        for &i in t {
            around[fill[i as usize] as usize] = f as u32;
            fill[i as usize] += 1;
        }
    }
    let unit_n: Vec<V3> = face_n.par_iter().map(|n| unit(*n)).collect();

    // Vertices go in blocks, each worked out on its own thread: the output vertices a block makes, and which
    // corner of which face takes which of them. Blocks are joined in order, so the result is the one a single
    // pass would give.
    const BLOCK: usize = 4096;
    struct Block {
        src: Vec<u32>,
        normals: Vec<V3>,
        assigns: Vec<(u32, u32)>,
    }
    let blocks: Vec<Block> = (0..nv)
        .step_by(BLOCK)
        .collect::<Vec<_>>()
        .into_par_iter()
        .map(|b0| {
            let b1 = (b0 + BLOCK).min(nv);
            let mut blk = Block { src: Vec::new(), normals: Vec::new(), assigns: Vec::new() };
            let mut made: Vec<u32> = Vec::new(); // this block's output vertices of the current input vertex
            for v in b0..b1 {
                made.clear();
                let faces = &around[start[v] as usize..start[v + 1] as usize];
                for &f in faces {
                    let un = unit_n[f as usize];
                    let mut sum = [0.0; 3];
                    for &g in faces {
                        if dot(un, unit_n[g as usize]) >= cos - 1e-12 {
                            let n = face_n[g as usize];
                            sum = [sum[0] + n[0], sum[1] + n[1], sum[2] + n[2]];
                        }
                    }
                    let n = unit(sum);
                    let out = match made.iter().find(|&&o| dot(blk.normals[o as usize], n) > 0.9999) {
                        Some(&o) => o,
                        None => {
                            blk.src.push(v as u32);
                            blk.normals.push(n);
                            made.push(blk.normals.len() as u32 - 1);
                            blk.normals.len() as u32 - 1
                        }
                    };
                    let t = &mesh.tris[f as usize];
                    let corner = t.iter().position(|&i| i as usize == v).unwrap_or(0);
                    blk.assigns.push((f * 3 + corner as u32, out));
                }
            }
            blk
        })
        .collect();

    let total: usize = blocks.iter().map(|b| b.normals.len()).sum();
    let mut verts: Vec<V3> = Vec::with_capacity(total);
    let mut normals: Vec<V3> = Vec::with_capacity(total);
    let mut indices = vec![0u32; mesh.tris.len() * 3];
    for blk in &blocks {
        let base = verts.len() as u32;
        verts.extend(blk.src.iter().map(|&s| mesh.verts[s as usize]));
        normals.extend_from_slice(&blk.normals);
        for &(slot, local) in &blk.assigns {
            indices[slot as usize] = base + local;
        }
    }
    (verts, normals, indices)
}

/// Segments (as vertex pairs) of edges that bound one face or join two faces meeting at more
/// than the threshold angle.
fn feature_edges(mesh: &Mesh, face_n: &[V3], cos: f64) -> Vec<V3> {
    let mut half: Vec<(u64, u32)> = mesh
        .tris
        .par_iter()
        .enumerate()
        .flat_map_iter(|(f, t)| {
            (0..3).map(move |k| {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                let (lo, hi) = if a < b { (a, b) } else { (b, a) };
                ((((lo as u64) << 32) | hi as u64), f as u32)
            })
        })
        .collect();
    half.par_sort_unstable();
    let mut out = Vec::new();
    let mut i = 0;
    while i < half.len() {
        let mut j = i + 1;
        while j < half.len() && half[j].0 == half[i].0 {
            j += 1;
        }
        let sharp = j - i == 1 || {
            let (a, b) = (unit(face_n[half[i].1 as usize]), unit(face_n[half[i + 1].1 as usize]));
            dot(a, b) <= cos
        };
        if sharp {
            let key = half[i].0;
            out.push(mesh.verts[(key >> 32) as usize]);
            out.push(mesh.verts[(key & 0xffff_ffff) as usize]);
        }
        i = j;
    }
    out
}

/// An indexed payload (see `encode`, `Shading::Creased`) carried through an affine map `p -> lin * p + shift` that is
/// a similarity (turns, a uniform scale, a mirror): positions and edge segments move, normals turn with it, and a
/// mirror swaps two corners of every triangle so the faces still point outwards. Shading and edges stay valid under
/// such a map, so a tilted or turned copy of a piece costs one pass instead of a new shading. `None` when the payload
/// is not an indexed one of the expected size.
pub fn transform(payload: &[u8], lin: [[f64; 3]; 3], shift: V3) -> Option<Vec<u8>> {
    if payload.len() < HEADER {
        return None;
    }
    let u = |at: usize| u32::from_le_bytes([payload[at], payload[at + 1], payload[at + 2], payload[at + 3]]);
    let (nv, nt, indexed, ne) = (u(0) as usize, u(4) as usize, u(8), u(12) as usize);
    if indexed != 1 || payload.len() != HEADER + nv * 24 + nt * 12 + ne * 12 {
        return None;
    }
    let det = dot(lin[0], cross(lin[1], lin[2]));
    if det == 0.0 || !det.is_finite() {
        return None;
    }
    let f = |at: usize| f32::from_le_bytes([payload[at], payload[at + 1], payload[at + 2], payload[at + 3]]) as f64;
    let vec3 = |at: usize| [f(at), f(at + 4), f(at + 8)];
    let apply = |m: &[[f64; 3]; 3], p: V3| [dot(m[0], p), dot(m[1], p), dot(m[2], p)];

    let mut out = Vec::with_capacity(payload.len());
    out.extend_from_slice(&payload[..16]);
    out.extend_from_slice(&((f(16) * det.abs()) as f32).to_le_bytes());
    let pos = HEADER;
    let nor = pos + nv * 12;
    let idx = nor + nv * 12;
    let edg = idx + nt * 12;
    for i in 0..nv {
        let p = apply(&lin, vec3(pos + i * 12));
        push_f32(&mut out, [p[0] + shift[0], p[1] + shift[1], p[2] + shift[2]]);
    }
    for i in 0..nv {
        push_f32(&mut out, unit(apply(&lin, vec3(nor + i * 12))));
    }
    for t in 0..nt {
        let (a, b, c) = (u(idx + t * 12), u(idx + t * 12 + 4), u(idx + t * 12 + 8));
        if det < 0.0 {
            // a mirror turns the faces inside out; swapping two corners puts them right again
            for v in [a, c, b] {
                push_u32(&mut out, v);
            }
        } else {
            for v in [a, b, c] {
                push_u32(&mut out, v);
            }
        }
    }
    for i in 0..ne {
        let p = apply(&lin, vec3(edg + i * 12));
        push_f32(&mut out, [p[0] + shift[0], p[1] + shift[1], p[2] + shift[2]]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box with a notch on one face: sharp edges, a smooth fan, 8+ vertices.
    fn block() -> Mesh {
        let v = |x: f64, y: f64, z: f64| [x, y, z];
        let verts = vec![
            v(0.0, 0.0, 0.0), v(4.0, 0.0, 0.0), v(4.0, 3.0, 0.0), v(0.0, 3.0, 0.0),
            v(0.0, 0.0, 2.0), v(4.0, 0.0, 2.0), v(4.0, 3.0, 2.0), v(0.0, 3.0, 2.0),
        ];
        let tris = vec![
            [0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4],
            [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7],
        ];
        Mesh { verts, tris }
    }

    fn shaded(m: &Mesh) -> Vec<u8> {
        encode(m, &Shading::Creased { crease: 35f64.to_radians(), edge_angle: 28f64.to_radians() })
    }

    fn moved(m: &Mesh, lin: [[f64; 3]; 3], shift: V3) -> Mesh {
        let det = dot(lin[0], cross(lin[1], lin[2]));
        Mesh {
            verts: m
                .verts
                .iter()
                .map(|&p| {
                    let q = [dot(lin[0], p), dot(lin[1], p), dot(lin[2], p)];
                    [q[0] + shift[0], q[1] + shift[1], q[2] + shift[2]]
                })
                .collect(),
            tris: m.tris.iter().map(|t| if det < 0.0 { [t[0], t[2], t[1]] } else { *t }).collect(),
        }
    }

    fn same_payload(a: &[u8], b: &[u8]) {
        assert_eq!(a.len(), b.len());
        assert_eq!(a[..16], b[..16], "counts");
        let nv = u32::from_le_bytes(a[0..4].try_into().unwrap()) as usize;
        let nt = u32::from_le_bytes(a[4..8].try_into().unwrap()) as usize;
        let floats_end = HEADER + nv * 24;
        let f = |s: &[u8], at: usize| f32::from_le_bytes(s[at..at + 4].try_into().unwrap());
        for at in (16..floats_end).step_by(4) {
            assert!((f(a, at) - f(b, at)).abs() < 1e-3, "float at {at}: {} vs {}", f(a, at), f(b, at));
        }
        assert_eq!(a[floats_end..floats_end + nt * 12], b[floats_end..floats_end + nt * 12], "indices");
        for at in (floats_end + nt * 12..a.len()).step_by(4) {
            assert!((f(a, at) - f(b, at)).abs() < 1e-3, "edge float at {at}");
        }
    }

    fn turn_x(deg: f64, s: f64) -> [[f64; 3]; 3] {
        let (sn, c) = deg.to_radians().sin_cos();
        [[s, 0.0, 0.0], [0.0, s * c, -s * sn], [0.0, s * sn, s * c]]
    }

    #[test]
    fn a_turned_copy_equals_shading_the_turned_mesh() {
        let m = block();
        let (lin, shift) = (turn_x(30.0, 1.5), [1.0, -2.0, 3.0]);
        let carried = transform(&shaded(&m), lin, shift).unwrap();
        same_payload(&carried, &shaded(&moved(&m, lin, shift)));
    }

    #[test]
    fn a_mirrored_copy_equals_shading_the_mirrored_mesh() {
        let m = block();
        let mut lin = turn_x(20.0, 1.0);
        for row in &mut lin {
            row[0] = -row[0];
        }
        let carried = transform(&shaded(&m), lin, [0.0, 0.0, 1.0]).unwrap();
        same_payload(&carried, &shaded(&moved(&m, lin, [0.0, 0.0, 1.0])));
    }

    #[test]
    fn the_volume_scales_with_the_determinant() {
        let m = block();
        let base = shaded(&m);
        let v = |p: &[u8]| f32::from_le_bytes(p[16..20].try_into().unwrap());
        let carried = transform(&base, turn_x(0.0, 2.0), [0.0; 3]).unwrap();
        assert!((v(&carried) - v(&base) * 8.0).abs() < 1e-3);
    }

    #[test]
    fn payloads_that_cannot_be_carried_are_refused() {
        let m = block();
        assert!(transform(&[], turn_x(0.0, 1.0), [0.0; 3]).is_none());
        assert!(transform(&encode(&m, &Shading::Flat), turn_x(0.0, 1.0), [0.0; 3]).is_none());
        let mut cut = shaded(&m);
        cut.pop();
        assert!(transform(&cut, turn_x(0.0, 1.0), [0.0; 3]).is_none());
        assert!(transform(&shaded(&m), [[0.0; 3]; 3], [0.0; 3]).is_none());
    }

    #[test]
    fn the_box_has_its_twelve_edges_sharp_and_a_vertex_per_corner_and_face() {
        let p = shaded(&block());
        let u = |at: usize| u32::from_le_bytes(p[at..at + 4].try_into().unwrap());
        assert_eq!(u(4), 12);
        assert_eq!(u(0), 24); // every corner is split into its three faces
        assert_eq!(u(12), 24); // 12 edges, two points each
    }

    #[test]
    fn volume_is_the_same_on_every_call() {
        let m = block();
        assert_eq!(volume(&m), 24.0);
        assert_eq!(volume(&m), volume(&m));
    }
}
