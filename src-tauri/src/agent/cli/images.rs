//! The `img` commands: looking closer at the pictures of the conversation (the user's and the agent's own), and
//! measuring from them. The image processing is in `crate::img`; pixel coordinates are always those of the original.

use serde_json::{Map, Value, json};

use super::Out;
use super::commands::{Ctx, capture_args, n, say};
use super::parse::{Flag, Parsed, opt, options, switch};
use crate::img::{self, Picture, ViewOptions, mask::MaskOptions};
#[cfg(test)]
use serde_json as _;

pub(super) const IMG_VIEW_FLAGS: &[Flag] = &[
    opt("crop"),
    switch("grid"),
    switch("enhance"),
    switch("edges"),
    switch("gray"),
    opt("mark"),
    opt("max"),
];

pub(super) const IMG_MASK_FLAGS: &[Flag] = &[opt("threshold"), opt("fill"), switch("invert"), opt("dust")];

pub(super) const IMG_CONTOUR_FLAGS: &[Flag] = &[
    opt("threshold"),
    opt("fill"),
    switch("invert"),
    opt("dust"),
    opt("points"),
    opt("origin"),
    opt("loops"),
];

pub(super) const IMG_COLORS_FLAGS: &[Flag] = &[
    opt("threshold"),
    opt("fill"),
    switch("invert"),
    opt("dust"),
    opt("count"),
    switch("whole"),
];

pub(super) const IMG_MEASURE_FLAGS: &[Flag] = &[switch("circle")];

/// What `img compare` takes: the camera of `shot` and the mask flags (no overlays: the backdrop must be plain).
pub(super) const IMG_COMPARE_FLAGS: &[Flag] = &[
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
    opt("size"),
    switch("overhang"),
    opt("threshold"),
    opt("fill"),
    switch("invert"),
    opt("dust"),
];

/// Heavy work off the async threads.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| format!("the picture could not be processed: {e}"))?
}

fn b64(png: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(png)
}

fn png_out(text: String, png: &[u8]) -> Result<Out, String> {
    Ok(Out {
        text,
        images: vec![(b64(png), "image/png".into())],
    })
}

fn pair(s: &str, what: &str) -> Result<(f64, f64), String> {
    let v: Vec<&str> = s.split([',', ';', ' ']).filter(|t| !t.is_empty()).collect();
    let bad = || format!("{what} must be X,Y (pixels of the original picture), got {s:?}");
    match v.as_slice() {
        [x, y] => Ok((x.parse().map_err(|_| bad())?, y.parse().map_err(|_| bad())?)),
        _ => Err(bad()),
    }
}

fn pick(c: &Ctx<'_>, p: &Parsed) -> Result<Picture, String> {
    c.pics.pick(p.pos.first().map(String::as_str))
}

fn size_text(pic: &Picture) -> String {
    img::size_of(&pic.bytes).map_or("?".into(), |(w, h)| format!("{w}x{h}"))
}

/// `12 px = 0.6 mm` once the picture has a scale, else `12 px`.
fn with_unit(scale: Option<f64>, px: f64) -> String {
    match scale {
        Some(s) => format!("{} px = {} mm", n(px), n(px * s)),
        None => format!("{} px", n(px)),
    }
}

fn mask_options(p: &Parsed) -> Result<MaskOptions, String> {
    Ok(MaskOptions {
        threshold: p.number("threshold")?,
        fill: p.number("fill")?,
        invert: p.has("invert"),
        dust: p.number("dust")?,
    })
}

pub(super) async fn img_ls(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, &[])?;
    if let Some(a) = p.pos.first() {
        return Err(format!("unexpected argument {a:?}"));
    }
    let all = c.pics.list();
    if all.is_empty() {
        return say("no pictures in this conversation");
    }
    let mut lines: Vec<String> = all
        .iter()
        .map(|i| {
            format!(
                "#{}  {}  {}  {}{}",
                i.n,
                if i.made { "fc  " } else { "user" },
                size_text(i),
                i.name,
                i.scale.map_or(String::new(), |s| format!("  scale {} µm/px", n(s * 1000.0)))
            )
        })
        .collect();
    lines.push("(coordinates are pixels of the original: x right, y down, from the top left)".into());
    say(lines.join("\n"))
}

pub(super) async fn img_view(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, IMG_VIEW_FLAGS)?;
    let pic = pick(c, &p)?;
    if p.pos.len() > 1 {
        return Err(format!("unexpected argument {:?}", p.pos[1]));
    }
    let crop = match p.value("crop") {
        Some(v) => {
            let nums: Result<Vec<f64>, _> = v
                .split([',', ';', ' '])
                .filter(|t| !t.is_empty())
                .map(|t| t.parse::<f64>().map_err(|_| ()))
                .collect();
            let bad = || "--crop is X,Y,WIDTH,HEIGHT in pixels of the original".to_string();
            match nums.map_err(|()| bad())?.as_slice() {
                &[x, y, w, h] if w > 0.0 && h > 0.0 => Some([x, y, w, h]),
                _ => return Err(bad()),
            }
        }
        None => None,
    };
    let marks = p
        .values("mark")
        .iter()
        .map(|m| pair(m, "--mark"))
        .collect::<Result<Vec<_>, _>>()?;
    let o = ViewOptions {
        crop,
        grid: p.has("grid"),
        enhance: p.has("enhance"),
        edges: p.has("edges"),
        gray: p.has("gray"),
        marks: marks.clone(),
        max: p.number("max")?.map(|m| m.clamp(200.0, 2400.0)),
    };
    let bytes = pic.bytes.clone();
    let v = blocking(move || img::view(&bytes, &o)).await?;
    let [x, y, bw, bh] = v.bx;
    let mut text = format!(
        "picture #{} ({}): showing x {x}..{}, y {y}..{} at {}x{}",
        pic.n,
        size_text(&pic),
        x + bw,
        y + bh,
        v.w,
        v.h
    );
    if let Some(step) = v.step {
        text.push_str(&format!("; grid every {} px, labels are original pixel coordinates", n(step)));
    }
    if !marks.is_empty() {
        let list: Vec<String> = marks
            .iter()
            .enumerate()
            .map(|(i, m)| format!("#{}={},{}", i + 1, n(m.0), n(m.1)))
            .collect();
        text.push_str(&format!("; red crosses mark {}", list.join(" ")));
    }
    png_out(text, &v.png)
}

pub(super) async fn img_scale(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, &[])?;
    let pic = pick(c, &p)?;
    if p.pos.len() != 4 {
        return Err("give the picture, two points and the real distance: img scale 1 120,80 520,80 17.3".into());
    }
    let (a, b) = (pair(&p.pos[1], "the first point")?, pair(&p.pos[2], "the second point")?);
    let real: f64 = p.pos[3]
        .parse()
        .map_err(|_| format!("the distance in mm must be a number, got {:?}", p.pos[3]))?;
    let px = (a.0 - b.0).hypot(a.1 - b.1);
    if px < 1.0 || real <= 0.0 {
        return Err("the points must be apart and the distance above 0".into());
    }
    c.pics.set_scale(pic.n, real / px);
    say(format!(
        "picture #{}: {} px = {} mm, so 1 px = {} µm (kept for this conversation; `img measure`, `img contour` use it)\nphoto perspective makes this exact only at the depth of the reference",
        pic.n,
        n(px),
        n(real),
        n(real / px * 1000.0)
    ))
}

pub(super) async fn img_measure(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, IMG_MEASURE_FLAGS)?;
    let pic = pick(c, &p)?;
    let pts = p.pos[1..]
        .iter()
        .map(|s| pair(s, "a point"))
        .collect::<Result<Vec<_>, _>>()?;
    if pts.len() < 2 {
        return Err("give at least two points: img measure 1 120,80 520,80".into());
    }
    if p.has("circle") {
        if pts.len() < 3 {
            return Err("--circle needs 3 or more points on the circle".into());
        }
        let (cx, cy, r, err) = img::fit_circle(&pts)?;
        return say(format!(
            "circle: centre {},{}, diameter {}, fit error {} px",
            n(cx),
            n(cy),
            with_unit(pic.scale, r * 2.0),
            n(err)
        ));
    }
    let mut lines = Vec::new();
    let mut total = 0.0;
    for w in pts.windows(2) {
        let d = (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
        total += d;
        lines.push(format!(
            "{},{} -> {},{}: {}",
            n(w[0].0),
            n(w[0].1),
            n(w[1].0),
            n(w[1].1),
            with_unit(pic.scale, d)
        ));
    }
    if pts.len() > 2 {
        lines.push(format!("total {}", with_unit(pic.scale, total)));
    }
    if pic.scale.is_none() {
        lines.push("(no scale yet: `img scale` turns pixels into mm)".into());
    }
    say(lines.join("\n"))
}

pub(super) async fn img_mask(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, IMG_MASK_FLAGS)?;
    let pic = pick(c, &p)?;
    let o = mask_options(&p)?;
    let bytes = pic.bytes.clone();
    let r = blocking(move || img::mask_of(&bytes, &o)).await?;
    let backdrop = match r.backdrop {
        None => "transparent backdrop".to_string(),
        Some([a, b, c]) => format!("backdrop rgb({a},{b},{c})"),
    };
    let unit = |px: f64| with_unit(pic.scale, px);
    let area = match pic.scale {
        Some(s) => format!("{} mm²", n(r.area as f64 * s * s)),
        None => format!("{} px²", r.area),
    };
    let found = match r.bbox {
        Some([x0, y0, x1, y1]) => format!(
            "bounding box x {x0}..{x1}, y {y0}..{y1}: {} wide, {} tall",
            unit((x1 - x0) as f64),
            unit((y1 - y0) as f64)
        ),
        None => "nothing found".into(),
    };
    let text = [
        format!("picture #{}: silhouette found ({backdrop}, threshold {})", pic.n, n(r.threshold)),
        found,
        format!("area {area}"),
        "the preview shows the piece tinted blue with a red outline; if it is wrong try `--threshold N` (lower finds fainter parts), `--invert`, `--fill PERCENT`".into(),
    ]
    .join("\n");
    png_out(text, &r.png)
}

/// Fewer points for the same loop, until it is at most `budget` points.
fn reduce(points: &[(f64, f64)], budget: usize) -> Vec<(f64, f64)> {
    let (mut tol, mut out) = (0.5, points.to_vec());
    while out.len() > budget && tol < 500.0 {
        out = img::mask::simplify_loop(points, tol);
        tol *= 1.3;
    }
    out
}

pub(super) async fn img_contour(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, IMG_CONTOUR_FLAGS)?;
    let pic = pick(c, &p)?;
    let origin = p.value("origin").unwrap_or("center");
    if !["center", "min"].contains(&origin) {
        return Err("--origin is center or min".into());
    }
    let budget = p.number("points")?.map_or(120, |v| v.round().max(8.0) as usize);
    let keep = p.number("loops")?.map_or(6, |v| v.round().max(1.0) as usize);
    let o = mask_options(&p)?;
    let bytes = pic.bytes.clone();
    let loops = blocking(move || img::contour(&bytes, &o)).await?;
    let Some(outer) = loops.iter().find(|l| !l.hole).or(loops.first()) else {
        return say("no outline found: try `img mask` first, then `--threshold`");
    };
    let s = pic.scale.unwrap_or(1.0);
    let xs = outer.points.iter().map(|q| q.0);
    let ys = outer.points.iter().map(|q| q.1);
    let (x0, x1) = (xs.clone().fold(f64::MAX, f64::min), xs.fold(f64::MIN, f64::max));
    let (y0, y1) = (ys.clone().fold(f64::MAX, f64::min), ys.fold(f64::MIN, f64::max));
    let (ox, oy) = if origin == "center" {
        ((x0 + x1) / 2.0, (y0 + y1) / 2.0)
    } else {
        (x0, y1)
    };
    let unit = if pic.scale.is_some() {
        "mm"
    } else {
        "px (no scale set: use `img scale` for mm)"
    };
    let mut lines = vec![format!(
        "picture #{}: outline in {unit}, origin at the {} of the outer box, x right, y UP. Size {} x {}.",
        pic.n,
        if origin == "center" { "centre" } else { "bottom left" },
        n((x1 - x0) * s),
        n((y1 - y0) * s)
    )];
    for l in loops.iter().take(keep) {
        let pts: Vec<String> = reduce(&l.points, budget)
            .iter()
            .map(|(x, y)| format!("[{},{}]", n((x - ox) * s), n((oy - y) * s)))
            .collect();
        lines.push(format!(
            "{} ({} points, area {}):\n[{}]",
            if l.hole { "hole" } else { "outer" },
            pts.len(),
            n(l.area * s * s),
            pts.join(",")
        ));
    }
    if loops.len() > keep {
        lines.push(format!("({} smaller loops left out; --loops N for more)", loops.len() - keep));
    }
    say(lines.join("\n"))
}

pub(super) async fn img_colors(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, IMG_COLORS_FLAGS)?;
    let pic = pick(c, &p)?;
    let o = mask_options(&p)?;
    let count = p.number("count")?.map_or(6, |v| v.round().clamp(1.0, 24.0) as usize);
    let whole = p.has("whole");
    let bytes = pic.bytes.clone();
    let list = blocking(move || img::colors(&bytes, &o, count, whole)).await?;
    let rows: Vec<String> = list.iter().map(|(hex, share)| format!("{hex}  {}%", n(share * 100.0))).collect();
    say(format!(
        "picture #{}, {}:\n{}",
        pic.n,
        if whole { "whole picture" } else { "the piece" },
        rows.join("\n")
    ))
}

pub(super) async fn img_compare(c: &Ctx<'_>, args: &[String]) -> Result<Out, String> {
    let p = options(args, IMG_COMPARE_FLAGS)?;
    let pic = pick(c, &p)?;
    if p.pos.len() > 1 {
        return Err(format!("unexpected argument {:?}", p.pos[1]));
    }
    let mask = mask_options(&p)?;
    let mut a = Map::new();
    capture_args(&p, &mut a)?;
    // a plain green backdrop makes the model's silhouette exact
    a.insert("background".into(), json!("#00ff00"));
    for k in ["grid", "axes", "dimensions"] {
        a.insert(k.into(), json!(false));
    }
    let v = c.slow("view.capture", Value::Object(a)).await?;
    let render = {
        use base64::Engine as _;
        let s = v["png"].as_str().ok_or("the app returned no picture")?;
        base64::engine::general_purpose::STANDARD
            .decode(s)
            .map_err(|_| "the app returned a picture that cannot be read".to_string())?
    };
    let bytes = pic.bytes.clone();
    let r = blocking(move || img::compare(&bytes, &render, &mask)).await?;
    let pct = |v: f64| format!("{}%", (v * 100.0).round());
    let view = match (p.value("view"), p.value("az"), p.value("el")) {
        (Some(v), _, _) => v.to_string(),
        (None, None, None) => "as on screen".into(),
        (None, az, el) => format!("az {} el {}", az.unwrap_or("35"), el.unwrap_or("25")),
    };
    let c = &r.c;
    let bands: Vec<String> = c
        .bands
        .iter()
        .map(|x| {
            let d = if x.reference > 0.0 { (x.model - x.reference) / x.reference } else { 0.0 };
            let verdict = if d.abs() < 0.08 {
                "ok".to_string()
            } else if d > 0.0 {
                format!("model {} too wide", pct(d))
            } else {
                format!("model {} too narrow", pct(-d))
            };
            format!(
                "  {}-{} from the top: reference {}, model {} (of the reference height)  {verdict}",
                pct(x.from),
                pct(x.to),
                n(x.reference),
                n(x.model)
            )
        })
        .collect();
    let differ = if (c.aspect.1 / c.aspect.0 - 1.0).abs() > 0.1 { "  (proportions differ)" } else { "" };
    let mut lines = vec![
        format!(
            "picture #{} vs the model from view {view}: overlap (IoU) {}; missing from the model {}, extra in the model {}",
            pic.n,
            pct(c.iou),
            pct(c.missing),
            pct(c.extra)
        ),
        format!("width/height: reference {}, model {}{differ}", n(c.aspect.0), n(c.aspect.1)),
        "width per band (silhouettes scaled to the same height):".into(),
    ];
    lines.extend(bands);
    lines.push("image: red = in the reference but missing from the model, blue = in the model but not in the reference, grey = both. Both are centred and scaled to the same size, so it judges shape and proportions, not absolute size. Use the same view as the photo (`--view`, `--az`, `--el`, `--ortho`); a wrong angle shows as a bad score. Reference photos are perspective: expect 85-95% for a good match.".into());
    png_out(lines.join("\n"), &r.png)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::super::Cli;
    use super::super::commands::SHOT_FLAGS;
    use super::*;
    use crate::agent::bridge::mock::Mock;
    use crate::img::raster::Raster;

    #[test]
    fn the_camera_options_of_compare_are_those_of_shot() {
        for f in &IMG_COMPARE_FLAGS[..13] {
            assert!(SHOT_FLAGS.iter().any(|s| s.name == f.name && s.value == f.value), "{}", f.name);
        }
    }

    fn picture(w: usize, h: usize, inside: impl Fn(f64, f64) -> bool, bg: [u8; 3]) -> Vec<u8> {
        let mut r = Raster::new(w, h, 255);
        for y in 0..h {
            for x in 0..w {
                let c = if inside(x as f64, y as f64) { [200, 150, 40] } else { bg };
                r.data[(y * w + x) * 4..(y * w + x) * 4 + 3].copy_from_slice(&c);
            }
        }
        img::encode(&r)
    }

    /// A ring (disk with a hole) of outer diameter 140 and inner diameter 90 px, on a light backdrop.
    fn ring() -> Vec<u8> {
        picture(
            200,
            200,
            |x, y| {
                let d = (x - 100.0).hypot(y - 100.0);
                d < 70.0 && d > 45.0
            },
            [240, 240, 240],
        )
    }

    fn setup() -> (Cli, Arc<img::Pictures>, Arc<Mock>) {
        let seen = Arc::new(ring());
        let render = {
            // the model's render on green: a ring of about the same size
            let p = picture(
                256,
                256,
                |x, y| {
                    let d = (x - 128.0).hypot(y - 128.0);
                    d < 100.0 && d > 64.0
                },
                [0, 255, 0],
            );
            let _ = &seen;
            p
        };
        let mock = Mock::new(move |op, _| match op {
            "view.capture" => {
                use base64::Engine as _;
                Ok(json!({ "png": base64::engine::general_purpose::STANDARD.encode(&render), "width": 256, "height": 256 }))
            }
            other => Err(format!("unexpected op {other}")),
        });
        let pics = Arc::new(img::Pictures::default());
        pics.add(false, "ring.png", ring());
        (Cli::new(mock.clone()).with_pictures(pics.clone()), pics, mock)
    }

    async fn ok(cli: &Cli, line: &str) -> super::Out {
        let r = cli.run(line).await;
        assert!(r.error.is_none(), "{line:?}: {}", r.out.text);
        r.out
    }

    #[tokio::test]
    async fn lists_pictures_and_scales_them() {
        let (cli, _, _) = setup();
        let t = ok(&cli, "img ls").await.text;
        assert!(t.contains("#1  user  200x200  ring.png"), "{t}");
        let t = ok(&cli, "img scale 1 50,100 150,100 20").await.text;
        assert!(t.contains("100 px = 20 mm") && t.contains("200 µm"), "{t}");
        assert!(ok(&cli, "img ls").await.text.contains("scale 200 µm/px"));
        for bad in ["img scale 1 50,100 50,100 20", "img scale 1 50,100 150,100", "img scale 9 1,1 5,5 3", "img scale 1 a,b 5,5 3"] {
            assert!(cli.run(bad).await.error.is_some(), "{bad}");
        }
    }

    #[tokio::test]
    async fn views_zoom_into_the_original_and_the_result_is_numbered() {
        let (cli, _, _) = setup();
        let o = ok(&cli, "img view 1 --crop 100,50,60,40 --grid --mark 120,70").await;
        assert!(o.text.contains("picture #1 (200x200): showing x 100..160, y 50..90"), "{}", o.text);
        assert!(o.text.contains("grid every") && o.text.contains("red crosses mark #1=120,70"), "{}", o.text);
        assert!(o.text.ends_with("(picture #2)"), "{}", o.text);
        assert_eq!(o.images.len(), 1);
        assert!(ok(&cli, "img ls").await.text.contains("#2  fc"));
        for bad in ["img view", "img view 1 --crop 1,2,3", "img view 1 --crop 1,2,0,5", "img view 1 --mark x", "img view 5"] {
            assert!(cli.run(bad).await.error.is_some(), "{bad}");
        }
    }

    #[tokio::test]
    async fn measures_with_and_without_a_scale() {
        let (cli, _, _) = setup();
        let t = ok(&cli, "img measure 1 0,0 30,40").await.text;
        assert!(t.contains("50 px") && t.contains("no scale yet"), "{t}");
        ok(&cli, "img scale 1 0,0 100,0 10").await;
        let t = ok(&cli, "img measure 1 0,0 30,40 30,80").await.text;
        assert!(t.contains("50 px = 5 mm") && t.contains("total 90 px = 9 mm"), "{t}");
        // points on a circle of radius 45 around 100,100: the inner diameter of the ring
        let t = ok(&cli, "img measure 1 145,100 100,145 55,100 --circle").await.text;
        assert!(t.contains("centre 100,100") && t.contains("diameter 90 px = 9 mm"), "{t}");
        assert!(cli.run("img measure 1 1,1 --circle").await.error.is_some());
        assert!(cli.run("img measure 1 1,1").await.error.is_some());
    }

    #[tokio::test]
    async fn finds_the_silhouette_the_outline_and_the_colours() {
        let (cli, _, _) = setup();
        let o = ok(&cli, "img mask 1").await;
        assert!(o.text.contains("backdrop rgb(240,240,240)") && o.text.contains("139 px wide"), "{}", o.text);
        assert_eq!(o.images.len(), 1);
        ok(&cli, "img scale 1 0,0 100,0 10").await;
        let t = ok(&cli, "img contour 1 --points 40").await.text;
        assert!(t.contains("outline in mm") && t.contains("outer (") && t.contains("hole ("), "{t}");
        assert!(t.contains("Size 14 x 14") || t.contains("Size 13.9 x 13.9"), "{t}");
        let t = ok(&cli, "img contour 1 --origin min --loops 1").await.text;
        assert!(t.contains("bottom left") && t.contains("smaller loops left out"), "{t}");
        let t = ok(&cli, "img colors 1 --count 2").await.text;
        assert!(t.contains("#c89628"), "{t}");
        let t = ok(&cli, "img colors 1 --whole").await.text;
        assert!(t.contains("whole picture") && t.contains("#f0f0f0"), "{t}");
        assert!(cli.run("img contour 1 --origin north").await.error.is_some());
    }

    #[tokio::test]
    async fn compares_a_render_on_green_with_the_picture() {
        let (cli, _, mock) = setup();
        let o = ok(&cli, "img compare 1 --view front --size 256x256").await;
        assert!(o.text.contains("overlap (IoU)") && o.text.contains("from the top"), "{}", o.text);
        let iou: f64 = o.text.split("(IoU) ").nth(1).unwrap().split('%').next().unwrap().parse().unwrap();
        assert!(iou > 85.0, "{}", o.text);
        assert_eq!(o.images.len(), 1);
        let sent = mock.calls.lock().unwrap().iter().find(|c| c.0 == "view.capture").unwrap().1.clone();
        assert_eq!(sent["background"], "#00ff00");
        assert_eq!(sent["view"], "front");
        assert_eq!(sent["grid"], false);
        assert_eq!(sent["width"], 256);
        assert!(cli.run("img compare 1 --view sideways").await.error.is_some());
        assert!(cli.run("img compare 1 --bg red").await.error.is_some());
    }
}
