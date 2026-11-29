//! Text outlines for the script engines.
//!
//! openrscad already shapes text (bundled Liberation Sans/Serif/Mono, plus the system's fonts), but only inside an
//! OpenSCAD program. So the outlines come from evaluating a one-line `text(...)` program and reading the polygon it
//! makes: the same glyphs as `text()` in a `.scad` file.

use openrscad_eval::{eval_program_with_budget, register_system_fonts};
use openrscad_ir::Node;

use crate::scadlib::LibResolver;

/// What `text()` takes (the OpenSCAD names).
#[derive(Debug, Clone)]
pub struct TextOptions {
    pub size: f64,
    /// A family (`Liberation Sans`) or `Family:style=Bold`; empty is the default family.
    pub font: String,
    pub halign: String,
    pub valign: String,
    pub spacing: f64,
    /// Segments per curve of a glyph.
    pub segments: u32,
}

impl Default for TextOptions {
    fn default() -> Self {
        Self { size: 10.0, font: String::new(), halign: "left".into(), valign: "baseline".into(), spacing: 1.0, segments: 16 }
    }
}

fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn collect(node: &Node, out: &mut Vec<Vec<[f64; 2]>>) {
    match node {
        Node::Group(children) => children.iter().for_each(|c| collect(c, out)),
        // the evaluator wraps statements with where they came from
        Node::Provenance { child, .. } => collect(child, out),
        Node::Polygon { points, paths } => {
            let pts = |idx: &[u32]| -> Vec<[f64; 2]> { idx.iter().filter_map(|&i| points.get(i as usize)).map(|p| [p[0], p[1]]).collect() };
            match paths {
                Some(paths) => out.extend(paths.iter().map(|p| pts(p))),
                None => out.push(points.iter().map(|p| [p[0], p[1]]).collect()),
            }
        }
        _ => {}
    }
}

/// Every closed outline of `text` (glyph outlines and their holes, together), in mm, baseline on y = 0.
pub fn contours(text: &str, o: &TextOptions) -> Result<Vec<Vec<[f64; 2]>>, String> {
    if text.is_empty() {
        return Ok(Vec::new());
    }
    if !(o.size.is_finite() && o.size > 0.0) {
        return Err("text: the size must be positive".into());
    }
    register_system_fonts();
    let source = format!(
        "text({}, size={}, font={}, halign={}, valign={}, spacing={}, $fn={});",
        quoted(text),
        o.size,
        quoted(&o.font),
        quoted(&o.halign),
        quoted(&o.valign),
        o.spacing,
        o.segments.max(4)
    );
    let program = openrscad_syntax::parse(&source).map_err(|e| format!("text: {}", e.message))?;
    let out = eval_program_with_budget(&program, &LibResolver, ".", 5_000_000).map_err(|e| format!("text: {}", e.message))?;
    let mut polys = Vec::new();
    collect(&out.node, &mut polys);
    polys.retain(|p| p.len() >= 3);
    Ok(polys)
}

fn area(p: &[[f64; 2]]) -> f64 {
    p.iter().enumerate().map(|(i, a)| {
        let b = p[(i + 1) % p.len()];
        a[0] * b[1] - b[0] * a[1]
    }).sum::<f64>() / 2.0
}

fn inside(p: [f64; 2], poly: &[[f64; 2]]) -> bool {
    let mut c = false;
    for (i, a) in poly.iter().enumerate() {
        let b = poly[(i + 1) % poly.len()];
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
            c = !c;
        }
    }
    c
}

/// Outlines sorted into solids: each `(outer, holes)` is one piece of ink (a letter, or a part of one).
/// A contour inside an even number of others is an outer; one inside an odd number is a hole of the smallest contour around it.
#[allow(clippy::type_complexity, clippy::needless_range_loop)]
pub fn pieces(contours: Vec<Vec<[f64; 2]>>) -> Vec<(Vec<[f64; 2]>, Vec<Vec<[f64; 2]>>)> {
    let areas: Vec<f64> = contours.iter().map(|c| area(c).abs()).collect();
    // the containers of each contour, by index
    let around: Vec<Vec<usize>> = (0..contours.len())
        .map(|i| (0..contours.len()).filter(|&j| j != i && areas[j] > areas[i] && inside(contours[i][0], &contours[j])).collect())
        .collect();
    let mut out: Vec<(usize, Vec<usize>)> = Vec::new();
    for i in 0..contours.len() {
        if around[i].len().is_multiple_of(2) {
            out.push((i, Vec::new()));
        }
    }
    for i in 0..contours.len() {
        if around[i].len() % 2 == 1 {
            let parent = around[i].iter().copied().min_by(|&a, &b| areas[a].total_cmp(&areas[b]));
            if let Some(p) = parent
                && let Some(piece) = out.iter_mut().find(|(o, _)| *o == p)
            {
                piece.1.push(i);
            }
        }
    }
    out.into_iter().map(|(o, h)| (contours[o].clone(), h.into_iter().map(|i| contours[i].clone()).collect())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_have_outlines_and_o_has_a_hole() {
        let c = contours("O", &TextOptions { size: 10.0, ..Default::default() }).unwrap();
        assert_eq!(c.len(), 2, "an O is a ring: {}", c.len());
        let p = pieces(c);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].1.len(), 1);
        let ys: Vec<f64> = p[0].0.iter().map(|q| q[1]).collect();
        let h = ys.iter().cloned().fold(f64::MIN, f64::max) - ys.iter().cloned().fold(f64::MAX, f64::min);
        assert!(h > 6.0 && h < 12.0, "height {h}");
    }

    #[test]
    fn several_letters_make_several_pieces() {
        let p = pieces(contours("Hi", &TextOptions::default()).unwrap());
        assert!(p.len() >= 3, "H, i stem and dot: {}", p.len());
    }

    #[test]
    fn quotes_in_the_text_are_safe() {
        assert!(contours("a\"b\\c", &TextOptions::default()).is_ok());
    }
}
