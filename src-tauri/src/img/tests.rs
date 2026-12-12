use super::mask::{self, MaskOptions};
use super::raster::{self, Mask, Raster};
use super::*;

/// A picture with shapes: `fg` where `inside` is true, a plain `bg` elsewhere.
fn draw(w: usize, h: usize, inside: impl Fn(f64, f64) -> bool) -> Raster {
    let mut r = Raster::new(w, h, 255);
    for y in 0..h {
        for x in 0..w {
            let c = if inside(x as f64, y as f64) {
                [200, 150, 40]
            } else {
                [240, 240, 240]
            };
            r.data[(y * w + x) * 4..(y * w + x) * 4 + 3].copy_from_slice(&c);
        }
    }
    r
}

/// A ring seen from the front: a disk with a hole.
fn ring_picture(w: usize, h: usize) -> Raster {
    draw(w, h, |x, y| {
        let d = (x - w as f64 / 2.0).hypot(y - h as f64 / 2.0);
        d < 70.0 && d > 45.0
    })
}

fn disk(r: f64) -> Mask {
    mask::segment(
        &draw(200, 200, |x, y| (x - 100.0).hypot(y - 100.0) < r),
        &MaskOptions::default(),
    )
    .mask
}

fn rect(hx: f64, hy: f64) -> Mask {
    let p = draw(200, 200, |x, y| {
        (x - 100.0).abs() < hx && (y - 100.0).abs() < hy
    });
    mask::segment(&p, &MaskOptions::default()).mask
}

#[test]
fn finds_a_ring_on_a_plain_backdrop_with_its_hole() {
    let s = mask::segment(&ring_picture(200, 200), &MaskOptions::default());
    let b = mask::bounds(&s.mask).unwrap();
    assert!(b.x0 >= 128 - 72 - 30);
    assert!((137..144).contains(&(b.x1 - b.x0)), "{b:?}");
    let loops = mask::trace_loops(&s.mask);
    assert_eq!(loops.iter().filter(|l| !l.hole).count(), 1);
    assert_eq!(loops.iter().filter(|l| l.hole).count(), 1); // the finger opening stays open
}

#[test]
fn fills_small_holes_but_not_big_ones() {
    // a stone as bright as the backdrop
    let img = draw(200, 200, |x, y| {
        let d = (x - 100.0).hypot(y - 100.0);
        d < 80.0 && d > 3.0
    });
    let s = mask::segment(&img, &MaskOptions::default());
    assert_eq!(s.mask.data[100 * 200 + 100], 1);
    // the finger opening of the ring is far bigger than 0.3% of the piece
    let ring = mask::segment(&ring_picture(200, 200), &MaskOptions::default());
    assert_eq!(ring.mask.data[100 * 200 + 100], 0);
}

#[test]
fn uses_transparency_when_the_picture_has_it() {
    let mut r = Raster::new(100, 100, 0);
    for y in 20..80 {
        for x in 20..80 {
            r.data[(y * 100 + x) * 4..(y * 100 + x) * 4 + 4].copy_from_slice(&[10, 10, 10, 255]);
        }
    }
    let s = mask::segment(&r, &MaskOptions::default());
    assert!(s.backdrop.is_none());
    let b = mask::bounds(&s.mask).unwrap();
    assert_eq!((b.x0, b.y0, b.x1, b.y1), (20, 20, 80, 80));
}

#[test]
fn invert_makes_the_backdrop_the_piece() {
    let s = mask::segment(
        &ring_picture(200, 200),
        &MaskOptions {
            invert: true,
            ..Default::default()
        },
    );
    assert_eq!(s.mask.data[100 * 200 + 100], 1);
    assert_eq!(s.mask.data[0], 1);
}

#[test]
fn traces_a_square_and_simplifies_it_to_its_corners() {
    let mut m = Mask::new(40, 40);
    for y in 10..30 {
        for x in 10..30 {
            m.data[y * 40 + x] = 1;
        }
    }
    let loops = mask::trace_loops(&m);
    let l = &loops[0];
    assert_eq!(l.area, 400.0);
    assert!(!l.hole);
    assert_eq!(mask::simplify_loop(&l.points, 0.5).len(), 4);
    assert_eq!(mask::shoelace(&l.points).abs(), 400.0);
}

#[test]
fn compares_silhouettes() {
    let same = mask::compare(&disk(60.0), &disk(30.0), 8).unwrap();
    assert!(same.iou > 0.95, "{}", same.iou);
    assert!(
        mask::compare(&disk(60.0), &rect(40.0, 40.0), 8)
            .unwrap()
            .iou
            < 0.9
    );
    assert!(mask::compare(&disk(10.0), &Mask::new(200, 200), 8).is_err());
}

#[test]
fn reports_where_the_model_is_too_narrow() {
    let c = mask::compare(&rect(40.0, 70.0), &rect(20.0, 70.0), 8).unwrap();
    let b = c.bands[3];
    assert!((b.model / b.reference - 0.5).abs() < 0.05, "{b:?}");
    assert!(c.aspect.0 > c.aspect.1);
}

#[test]
fn grid_labels_and_steps() {
    assert_eq!(raster::nice_step(1000.0, 8.0), 100.0);
    let mut r = Raster::new(400, 300, 255);
    assert!(raster::draw_grid(&mut r, (0.0, 0.0), 0.5) > 0.0);
    assert!(
        r.data.chunks(4).any(|p| p[0] != 255 || p[1] != 255),
        "the grid draws something"
    );
    assert_eq!(raster::resize(&r, 200.0, 150.0).w, 200);
}

#[test]
fn filters_keep_the_size() {
    let img = ring_picture(200, 200);
    assert_eq!(raster::enhance(&img).w, 200);
    assert_eq!(raster::edges(&img).h, 200);
    assert_eq!(raster::to_gray(&img).data.len(), img.data.len());
}

#[test]
fn view_crops_the_original_and_reports_the_box() {
    let bytes = encode(&ring_picture(400, 300));
    let v = view(
        &bytes,
        &ViewOptions {
            crop: Some([100.0, 50.0, 200.0, 100.0]),
            grid: true,
            marks: vec![(150.0, 80.0)],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(v.bx, [100, 50, 200, 100]);
    assert!(v.step.unwrap() > 0.0);
    assert!((v.w as f64 / v.h as f64 - 2.0).abs() < 0.1);
    assert!(v.w >= 640, "a small crop is enlarged");
    // the result is a picture again
    assert_eq!(size_of(&v.png), Some((v.w, v.h)));
    // a crop outside the picture is clamped
    let v = view(
        &bytes,
        &ViewOptions {
            crop: Some([350.0, 250.0, 500.0, 500.0]),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(v.bx, [350, 250, 50, 50]);
}

#[test]
fn contour_gives_outlines_in_original_pixels() {
    // bigger than the working size: scaled back
    let bytes = encode(&draw(1600, 1600, |x, y| {
        (x - 800.0).hypot(y - 800.0) < 600.0
    }));
    let loops = contour(&bytes, &MaskOptions::default()).unwrap();
    let outer = loops.iter().find(|l| !l.hole).unwrap();
    let xs: Vec<f64> = outer.points.iter().map(|p| p.0).collect();
    let span =
        xs.iter().cloned().fold(f64::MIN, f64::max) - xs.iter().cloned().fold(f64::MAX, f64::min);
    assert!(span > 1000.0 && span < 1300.0, "{span}");
    assert!(outer.points.len() < 400);
}

#[test]
fn mask_reports_box_and_area_in_original_pixels() {
    let bytes = encode(&ring_picture(200, 200));
    let m = mask_of(&bytes, &MaskOptions::default()).unwrap();
    let bb = m.bbox.unwrap();
    assert!((bb[2] - bb[0]).abs_diff(140) <= 3);
    assert!(m.backdrop.is_some());
    assert!(m.area > 8000 && m.area < 12000, "{}", m.area);
}

#[test]
fn colors_of_the_piece_not_the_backdrop() {
    let bytes = encode(&ring_picture(200, 200));
    let c = colors(&bytes, &MaskOptions::default(), 3, false).unwrap();
    assert_eq!(c[0].0, "#c89628");
    assert!(c[0].1 > 0.9);
    let all = colors(&bytes, &MaskOptions::default(), 3, true).unwrap();
    assert_eq!(all[0].0, "#f0f0f0");
}

#[test]
fn compare_against_a_render_on_green() {
    let reference = encode(&ring_picture(300, 300));
    let render = |r: f64| {
        let mut p = draw(256, 256, |x, y| {
            (x - 128.0).hypot(y - 128.0) < r && (x - 128.0).hypot(y - 128.0) > r * 0.64
        });
        for px in p.data.chunks_mut(4) {
            if px[0] == 240 {
                px[..3].copy_from_slice(&[0, 255, 0]);
            }
        }
        encode(&p)
    };
    let good = compare(&reference, &render(100.0), &MaskOptions::default()).unwrap();
    assert!(good.c.iou > 0.85, "{}", good.c.iou);
    assert_eq!(size_of(&good.png), Some((512, 512)));
}

#[test]
fn circle_fit_finds_the_diameter_from_points_on_an_edge() {
    let pts: Vec<(f64, f64)> = (0..4)
        .map(|i| {
            (
                50.0 + 20.0 * f64::from(i).cos(),
                80.0 + 20.0 * f64::from(i).sin(),
            )
        })
        .collect();
    let (cx, cy, r, err) = fit_circle(&pts).unwrap();
    assert!(
        (r - 20.0).abs() < 1e-3
            && (cx - 50.0).abs() < 1e-3
            && (cy - 80.0).abs() < 1e-3
            && err < 1e-3
    );
    assert!(fit_circle(&[(0.0, 0.0), (1.0, 1.0), (2.0, 2.0)]).is_err());
}

#[test]
fn the_list_of_pictures_numbers_dedupes_and_resolves() {
    let p = Pictures::default();
    assert!(p.pick(Some("1")).is_err());
    let a = p.add(false, "a.png", vec![1, 2, 3]);
    let s = p.add(true, "shot", vec![9]);
    let b = p.add(false, "b.png", vec![4]);
    assert_eq!((a, s, b), (1, 2, 3));
    assert_eq!(
        p.add(false, "again.png", vec![1, 2, 3]),
        1,
        "the same picture keeps its number"
    );
    assert_eq!(p.pick(Some("#2")).unwrap().name, "shot");
    assert_eq!(
        p.pick(Some("last")).unwrap().n,
        3,
        "last is the user's latest"
    );
    assert!(p.pick(Some("7")).unwrap_err().contains("no picture #7"));
    assert!(p.pick(Some("x")).is_err());
    assert!(p.pick(None).is_err());
    p.set_scale(1, 0.05);
    assert_eq!(p.pick(Some("1")).unwrap().scale, Some(0.05));
    p.clear();
    assert!(p.list().is_empty());
    assert_eq!(p.add(false, "c.png", vec![5]), 1);
}

#[test]
fn old_pictures_made_by_commands_are_forgotten_first() {
    let p = Pictures::default();
    p.add(false, "photo.png", vec![0]);
    for i in 0..KEEP + 5 {
        p.add(true, "shot", vec![1, (i % 250) as u8, (i / 250) as u8]);
    }
    let l = p.list();
    assert_eq!(l.len(), KEEP);
    assert!(l.iter().any(|x| !x.made), "the user's picture stays");
}
