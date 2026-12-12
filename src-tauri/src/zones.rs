//! Support zones: painted balls on the model that steer the automatic supports. Ported from Owl's mesh/zones.ts.
//!
//! A `block` ball keeps automatic supports out (a visible face, a polished area, a stone seat); a `force` ball asks for
//! supports inside it. They are applied to the supports the slicer engine placed; manual supports are never touched.

use openrscad_geom::Mesh;
use serde::{Deserialize, Serialize};

use crate::supports::{AutoResult, Support};

type V3 = [f64; 3];

/// About how far apart the tips a `force` zone adds are, mm.
pub const FORCE_SPACING: f64 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Block,
    Force,
}

/// A ball on the model (model frame).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Zone {
    pub id: u32,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub r: f64,
    pub kind: Kind,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoneStats {
    pub removed: usize,
    pub added: usize,
}

fn dist(a: V3, b: V3) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

fn inside(p: V3, z: &Zone) -> bool {
    dist(p, [z.x, z.y, z.z]) <= z.r
}

/// Whether a point lies in a zone of this kind.
pub fn in_zone(p: V3, zones: &[Zone], kind: Kind) -> bool {
    zones.iter().any(|z| z.kind == kind && inside(p, z))
}

/// Applies the zones to freshly placed supports: automatic tips inside a `block` ball go; inside a `force` ball tips are
/// added on the underside (faces whose normal points away from `up`, the print's vertical in the model frame) at about
/// `spacing` from each other and from what is there. Manual supports are never touched.
pub fn apply_zones(
    mesh: &Mesh,
    supports: &[Support],
    zones: &[Zone],
    up: V3,
    spacing: f64,
    next_id: u32,
) -> (Vec<Support>, u32, ZoneStats) {
    let mut out: Vec<Support> = supports
        .iter()
        .filter(|s| s.source == "manual" || !in_zone([s.x, s.y, s.z], zones, Kind::Block))
        .cloned()
        .collect();
    let removed = supports.len() - out.len();
    let mut id = next_id;
    let mut added = 0;
    let force: Vec<Zone> = zones
        .iter()
        .filter(|z| z.kind == Kind::Force)
        .copied()
        .collect();
    if !force.is_empty() {
        for t in &mesh.tris {
            let (a, b, c) = (
                mesh.verts[t[0] as usize],
                mesh.verts[t[1] as usize],
                mesh.verts[t[2] as usize],
            );
            let ctr = [
                (a[0] + b[0] + c[0]) / 3.0,
                (a[1] + b[1] + c[1]) / 3.0,
                (a[2] + b[2] + c[2]) / 3.0,
            ];
            if !in_zone(ctr, &force, Kind::Force) || in_zone(ctr, zones, Kind::Block) {
                continue;
            }
            let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let w = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let n = [
                u[1] * w[2] - u[2] * w[1],
                u[2] * w[0] - u[0] * w[2],
                u[0] * w[1] - u[1] * w[0],
            ];
            let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            if l == 0.0 || (n[0] * up[0] + n[1] * up[1] + n[2] * up[2]) / l > -0.2 {
                continue;
            }
            if out.iter().any(|s| dist([s.x, s.y, s.z], ctr) < spacing) {
                continue;
            }
            out.push(Support {
                id,
                x: ctr[0],
                y: ctr[1],
                z: ctr[2],
                source: "auto".into(),
                tip: None,
            });
            id += 1;
            added += 1;
        }
    }
    (out, id, ZoneStats { removed, added })
}

/// The engine's result with the zones applied; its counts follow.
pub fn apply_to(r: AutoResult, mesh: &Mesh, zones: &[Zone], up: V3) -> AutoResult {
    if zones.is_empty() {
        return r;
    }
    let (supports, next_id, zs) =
        apply_zones(mesh, &r.supports, zones, up, FORCE_SPACING, r.next_id);
    let kept = supports.iter().filter(|s| s.source == "manual").count();
    let added = supports.len() - kept;
    AutoResult {
        supports,
        next_id,
        stats: crate::supports::AutoStats {
            added,
            kept,
            zones: zs,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // a flat plate at z=0 facing down (clockwise seen from above)
    fn plate(down: bool) -> Mesh {
        let verts = vec![
            [0.0, 0.0, 0.0],
            [0.0, 4.0, 0.0],
            [4.0, 0.0, 0.0],
            [4.0, 4.0, 0.0],
        ];
        let tris = if down {
            vec![[0, 1, 2], [1, 3, 2]]
        } else {
            vec![[0, 2, 1], [1, 2, 3]]
        };
        Mesh { verts, tris }
    }
    fn sup(id: u32, x: f64, source: &str) -> Support {
        Support {
            id,
            x,
            y: 1.0,
            z: 0.0,
            source: source.into(),
            tip: None,
        }
    }
    fn zone(kind: Kind, x: f64, r: f64) -> Zone {
        Zone {
            id: 9,
            x,
            y: 1.0,
            z: 0.0,
            r,
            kind,
        }
    }
    const UP: V3 = [0.0, 0.0, 1.0];

    #[test]
    fn tests_membership_by_kind() {
        assert!(in_zone(
            [0.0, 1.0, 0.0],
            &[zone(Kind::Block, 0.0, 1.0)],
            Kind::Block
        ));
        assert!(!in_zone(
            [3.0, 1.0, 0.0],
            &[zone(Kind::Block, 0.0, 1.0)],
            Kind::Block
        ));
        assert!(!in_zone(
            [0.0, 1.0, 0.0],
            &[zone(Kind::Force, 0.0, 1.0)],
            Kind::Block
        ));
    }

    #[test]
    fn drops_automatic_tips_in_a_no_support_zone_but_keeps_manual_ones() {
        let s = [
            sup(1, 0.0, "auto"),
            sup(2, 0.0, "manual"),
            sup(3, 3.0, "auto"),
        ];
        let (out, _, st) = apply_zones(
            &plate(true),
            &s,
            &[zone(Kind::Block, 0.0, 1.0)],
            UP,
            2.0,
            10,
        );
        assert_eq!(out.iter().map(|s| s.id).collect::<Vec<_>>(), vec![2, 3]);
        assert_eq!(st.removed, 1);
    }

    #[test]
    fn adds_tips_on_the_underside_inside_a_forced_zone_spaced_out() {
        let (out, next, st) = apply_zones(
            &plate(true),
            &[],
            &[zone(Kind::Force, 2.0, 3.0)],
            UP,
            1.0,
            10,
        );
        assert!(st.added > 0);
        assert!(out.iter().all(|s| s.id >= 10 && s.source == "auto"));
        assert_eq!(next, 10 + st.added as u32);
    }

    #[test]
    fn adds_nothing_where_the_surface_faces_up() {
        let (_, _, st) = apply_zones(
            &plate(false),
            &[],
            &[zone(Kind::Force, 2.0, 3.0)],
            UP,
            1.0,
            1,
        );
        assert_eq!(st.added, 0);
    }

    #[test]
    fn the_engine_result_keeps_its_counts_straight() {
        use crate::supports::AutoStats;
        let r = AutoResult {
            supports: vec![
                sup(1, 0.0, "auto"),
                sup(2, 0.0, "manual"),
                sup(3, 3.0, "auto"),
            ],
            next_id: 4,
            stats: AutoStats {
                added: 2,
                kept: 1,
                zones: ZoneStats::default(),
            },
        };
        let r = apply_to(r, &plate(true), &[zone(Kind::Block, 0.0, 1.0)], UP);
        assert_eq!(
            (r.stats.added, r.stats.kept, r.stats.zones.removed),
            (1, 1, 1)
        );
        assert_eq!(r.supports.len(), 2);
    }
}
