//! Welding for B-rep tessellations: faces are meshed one by one, so a shared edge has its points repeated
//! once per face. The rest of the app needs an indexed mesh whose neighbours really share vertices.

use std::collections::HashMap;

use openrscad_geom::Mesh;

/// Vertices closer than this (mm) are one.
const QUANTUM: f64 = 1e-6;

/// Merges equal vertices of a triangle soup (positions + index triples) and drops triangles that collapse.
pub fn welded(points: &[[f64; 3]], tris: &[[usize; 3]]) -> Mesh {
    let key = |p: &[f64; 3]| [(p[0] / QUANTUM).round() as i64, (p[1] / QUANTUM).round() as i64, (p[2] / QUANTUM).round() as i64];
    let mut index: HashMap<[i64; 3], u32> = HashMap::with_capacity(points.len());
    let mut verts: Vec<[f64; 3]> = Vec::new();
    let map: Vec<u32> = points
        .iter()
        .map(|p| {
            *index.entry(key(p)).or_insert_with(|| {
                verts.push(*p);
                (verts.len() - 1) as u32
            })
        })
        .collect();
    let tris = tris
        .iter()
        .map(|t| [map[t[0]], map[t[1]], map[t[2]]])
        .filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2])
        .collect();
    Mesh { verts, tris }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_corners_are_merged_and_slivers_dropped() {
        let pts = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 1e-9], [1.0, 1.0, 0.0], [1.0, 0.0, 0.0]];
        let m = welded(&pts, &[[0, 1, 2], [3, 4, 2], [1, 3, 5]]);
        assert_eq!(m.verts.len(), 4);
        assert_eq!(m.tris.len(), 2);
    }
}
