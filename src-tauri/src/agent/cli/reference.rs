//! The reference for `fc`, rendered on the fly from the command catalog, so it can never
//! disagree with the commands themselves. `read_instructions` puts the user's own notes
//! (`docs/fc-cli.md`) above it.

use serde_json::Value;

use super::catalog::COMMANDS;
use super::parse::Flag;

/// One documented option. `name` may list alternatives (`grid|no-grid`); each must be a real flag
/// of the command, which a test checks.
pub struct Opt {
    pub name: &'static str,
    /// The placeholder for its value (`N`, `X,Y,Z`), empty for a switch.
    pub arg: &'static str,
    pub text: &'static str,
}

pub struct Cmd {
    pub group: &'static str,
    pub name: &'static str,
    /// One or more synopsis lines (separated by `\n`).
    pub usage: &'static str,
    pub summary: &'static str,
    pub details: &'static str,
    /// The flags the parser accepts: the same list the command itself parses with.
    pub flags: &'static [Flag],
    pub opts: &'static [Opt],
    pub examples: &'static [&'static str],
}

/// How the command line works and what the model is: what the agent needs besides the commands.
const CONCEPTS: &str = "\
## Code mode: the `code` tool (preferred)

`code` takes JavaScript, the body of an async function (top-level `await` works), and runs your fc commands inside it. Loops, conditions and filters then cost one call instead of one round trip per command.

- `await fc(command, {stdin?, images?})` runs one command line (several may be joined with `&&`) and returns its text. It **throws an Error** with the message and the usage when the command fails. `await fc.safe(command)` never throws and returns `{ok, text}`. `fc.q(value)` quotes a value as one word of a command (`await fc('measure --wall ' + fc.q(name))`).
- **Source files are read and changed only here, like Claude Code's Read/Edit/Write.** `await fc.read(file?, {offset?, limit?})` prints numbered lines (the same as `src cat`). `await fc.edit(file, oldText, newText, {all?, wait?})` replaces exact text copied from what you read: it must occur once (add surrounding lines to make it unique) unless `all`. `await fc.write(file, content, {wait?})` writes a whole file: a new name needs an engine ending (`stone.occt.js`) and creates the file; an existing file with code must have been read first. **A file must have been read (`fc.read` or `src cat`) and be unchanged since** to be edited or overwritten; if the user (or a `set` of a parameter) changed it meanwhile, read it again. The texts are plain JS strings: nothing to quote or escape, never paste code into a command line. Every change returns the changed lines and the build result (`wait: false` skips waiting for the render); fix `render: FAILED` before anything else. `file` is a file name, or `null` for the first file that makes geometry.
- `print(...)` or `console.log(...)` and the `return` value are the **only output**: a command's text is shown only if you print or return it. Pictures from `shot`, `render`, `diff-shot` and `img view|mask|compare` are attached to the result in order (`images: false` drops them).
- Commands run one at a time, in order. The script has no network, files or timers; 60 s of computing without a command stops it, the output is cut at 60000 characters, and Stop ends it.

```js
await fc.read('band.scad');
await fc.edit('band.scad', 'band_w = 4;', 'band_w = 5;');
for (const view of ['front', 'top']) await fc('shot --view ' + view);
print(await fc('check'));
```

## Running commands

- `exec_fc` runs one command line (without the leading `fc`: `status`, `src cat 1:40`); `code` runs the same commands from JavaScript. Source files can **not** be changed from `exec_fc`.
- It only looks like a shell: there are no variables, globs or pipes.
- Join commands with `&&`, `;` or a new line. They run in order and **stop at the first error**; with several, each output is labelled `$ command`.
- Quotes: `'single'` is literal; `\"double\"` understands `\\n`, `\\t`, `\\\"` and `\\\\`.
- Options go anywhere after the command: `--zoom 2`, `--zoom=2`, `-C 3`. A number starting with `-` is a value, not an option.
- Errors start with `fc:` and end with the usage of the command.

## The model

- The model is made of the project's **source files** (`src ls`), in millimetres, **Z up**. The app renders it live and the user watches every change. The ending of a file name picks its engine, and the compiled files are **joined (union) into one model**:
  - `.scad`: OpenSCAD, the language of `kb`'s references and BOSL2. **BOSL2 is bundled** (v2.0.776): `include <BOSL2/std.scad>` (and `include <BOSL2/nurbs.scad>`, `screws.scad`, ... any top-level file of the library) works in every `.scad` file with no setup. Prefer it for chamfers/rounding (`cuboid(..., rounding=, chamfer=)`), `attach`/`position`/`align` placement, `rect_tube`, `skin`/`path_sweep`, `xcopies`/`grid_copies`/`arc_copies`, threads and screws, NURBS. Its documentation and sources are in `kb` (folder `openscad-examples/BelfrySCAD_BOSL2`): look a function up there before using it, as its arguments differ from plain OpenSCAD.
  - `.manifold.js`: JavaScript over the Manifold mesh kernel (fast, always a valid solid), with the `manifold-3d` API.
  - `.occt.js`: JavaScript over OpenCASCADE, a B-rep kernel: **fillets, chamfers, shells, lofts, sweeps**, true curved surfaces.
  - `.truck.js`: JavaScript over monstertruck, a smaller B-rep kernel written in Rust (`Solid`, `Profile`: `Solid.box/cylinder/cone/sphere/torus`, `Solid.extrude(profile, v)`, `Solid.revolve(profile, origin, axis, degrees)`, `fuse/cut/common`, `translate/rotate/scale`, `fillet(r, edges)`, `edges()`, `Solid.text(string, depth, options)`). Younger than OpenCASCADE: a boolean may be refused (the error says so); then use `.occt.js`.
  - `.sculta`: Sculta-Pipe, a declarative pipe language over a pure-Rust polyhedral kernel (strict, watertight, transactional): `name = box(20, 10, 3) | bevel(vertical, 1) | cut(cyl(2, 10), at=(5, 0, 0))`, semantic selectors (`top_rim`, `vertical`, `sides`), `shell`, `loft`, `revolve`, `sweep`, `radial`/`array`, `mat`. Parts whose name starts with `_` are helpers and not part of the model. Millimetres, Z up, `#` comments. Look it up in `kb` (folder `sculta`) before writing: it is a young language and the syntax is not what you know from other CAD tools. Unit tests are JavaScript files (`NAME.test.sculta`).
  - `.brepkit.js`: JavaScript over brepkit, another Rust B-rep kernel. Only the basics: `Solid.box/cylinder/cone/sphere/torus`, `Solid.extrude(profile, v)`, `Solid.revolve(profile, origin, axis, degrees)`, `Profile.polygon(points)/rect(size)/circle(r)` (flat, in the XY plane), `fuse/cut/common` (aliases `union/subtract/intersect`), `translate/rotate/scale`, `setTolerance(mm)`. **No fillets, no text, no `edges()`**, and no arcs or lines in profiles: for those use `.occt.js` (or `.truck.js` for text and simple fillets). Choose it for plain prismatic and turned parts with true curved surfaces when OpenCASCADE is not needed; it can be left out of a build, so if the engine is missing fall back to `.occt.js`.
  - `.freecad.py`, `.blender.py`, `.rhino.py`: **Python run by the real program** when it is installed on the user's machine (an error says so when it is not). Slow (a program start per render), so use them only when the built-in engines cannot do it. FreeCAD: `App`, `Part`, `doc` in scope, set `result = Part.makeBox(...)` (shape or list); Blender: `bpy` in an empty scene, every visible object is the model; Rhino: `rs`, `Rhino`, `sc` in scope, every visible object is the model. Units are mm; `print` shows as echo output.
  A file that has no engine (`notes.md`) is only a note. Pick the engine that fits the part: fillets and smooth blends -> `.occt.js`; many booleans, arrays and organic mesh work -> `.manifold.js` or `.scad`. Use `--file NAME` with the `src` commands to work on one file.
  Text: **fonts** are the bundled Liberation Sans/Serif/Mono (`font: 'Liberation Serif:style=Bold'`) plus the fonts installed on the user's machine, the same as `text()` in OpenSCAD. **Imported meshes** are used from `.scad` files (`import(\"name.stl\");`) and `.manifold.js` files (`importStl('name.stl')`); the B-rep engines cannot sew a mesh into a solid. **Colours:** each file's part has its own colour in the preview (setting `render.partColors`; off = all in the metal colour). **Parameters:** top-level `name = 1.5; // [min:step:max]` lines in `.scad`, and `const name = 1.5; // [min:step:max]` in the JS files, become sliders the user can drag.
  The scripts are function bodies: they `return` a solid or an array of solids; `console.log` shows up as echo output, and an error is reported with its file and line.
  - **Manifold** (`.manifold.js`): `Manifold.cube([x,y,z], center)`, `sphere(r, segments)`, `cylinder(h, rLow, rHigh, segments, center)`, `tetrahedron()`, `extrude(crossSection, h, divisions, twistDeg, scaleTop, center)`, `revolve(crossSection, segments, degrees)` (turns about the **Y** axis of the 2D shape: x is the radius), `union/difference/intersection([...])`, `hull([...])`, `compose`; methods `add`, `subtract`, `intersect`, `translate([x,y,z])`, `rotate([x,y,z])` (degrees), `scale`, `mirror(normal)`, `transform(mat4)`, `hull()`, `refine(n)`, `simplify()`, `trimByPlane(normal, offset)`, `minkowskiSum`, `project()`, `slice(z)`, `volume()`, `surfaceArea()`, `boundingBox()`, `minGap(other, searchLength)`. `CrossSection.square([w,h], center)`, `circle(r, segments)`, `ofPolygons([[ [x,y], ... ]])`, `offset(delta, 'Round'|'Square'|'Miter')`, booleans, `translate/rotate/scale/mirror`, `hull()`, `area()`. `CrossSection.text(string, {size, font, halign, valign, spacing})` and `Manifold.text(string, height, options)` make text. `importStl(name)` loads an imported mesh (it must be closed).
  - **OpenCASCADE** (`.occt.js`), angles in degrees, in the style of **Replicad** (code written for Replicad mostly runs as it is; every Replicad name below is in scope, no import needed):
    - Sketch and extrude: `drawRectangle(w, h)` / `drawCircle(r)` / `drawRoundedRectangle(w, h, r)` / `drawPolysides(r, n)`, or `draw([x, y]).hLine(d).vLine(d).line(dx, dy).lineTo([x, y]).polarLine(d, angle).threePointsArcTo(end, mid).close()`. Then `.sketchOnPlane('XY' | 'YZ' | 'ZX' | 'XZ', origin)` (origin: a point, or a number = offset along the plane's normal) and `.extrude(h)` or `.revolve([0, 1])` (about the plane's own y axis; `revolve(axis, { origin, angle })`). A drawing also has `translate` and `rotate`.
    - Solids: `makeBaseBox(x, y, z)` (corner at the origin), `makeCylinder(r, h, location, direction)`, `makeSphere(r)`, `makeCone(r1, r2, h, location, direction)`, `makeTorus(R, r)`; also `Shape.box([w,d,h], center)`, `Shape.sphere`, `Shape.cylinder(r, h, axis)`, `Shape.torus`, `Shape.text(string, depth, {size, font, halign, valign, spacing})`, `Shape.extrude(wire, [x,y,z])`, `Shape.revolve(wire, origin, axis, degrees)`, `Shape.sweep(profile, spine, {orient})`, `Shape.loft([wires], ruled)`, `Shape.union([...])`.
    - Methods: `fuse`, `cut`, `intersect`, `translate(x, y, z)` or `translate([x, y, z])`, `translateX/Y/Z`, `rotate(angle, position, direction)` (Replicad's order), `rotateX/Y/Z`, `scale(f, center)`, `mirror('YZ' | normal, origin)`, `fillet(r, finder)`, `chamfer(d, finder)`, `shell({ thickness, filter })` (inward; the faces the filter picks are left open) or `shell(-t, faces)`, `offset(d, faces)`, `clean()`, `volume()`, `boundingBox()`, `contains(p)`.
    - Finders pick edges and faces: `fillet(1, (e) => e.inDirection('Z'))`; edge finders `inDirection`, `ofLength`, `ofCurveType('LINE'|'CIRCLE')`, `inPlane(plane, origin)`, `containsPoint`, `atDistance`; face finders `inPlane`, `parallelTo`, `ofSurfaceType`, `containsPoint`, `atDistance`; both `.not((e) => ...)` and `.either([...])`. Or list them yourself from `shape.edges()` / `shape.faces()` and pass the items.
    - Wires (3D, for `Shape.extrude`/`revolve`/`sweep`/`loft`): `Wire.line(a,b)`, `arc(a,mid,b)`, `circle(r, axis)`, `polygon([...points])`, `rect([w,h])`, `bspline(points, closed)`, `helix(r, pitch, h)`, `Wire.join(...)`, `translate/rotate/scale/mirror`. `setTessellation({linear, angular, relative})` sets the mesh quality of the result.
- Views: *front* looks from −Y towards +Y; *right* from +X; *top* from +Z.
- A project also has settings (material, printing, supports, sprue, hollowing) and a list of supports.
- **Model coordinates** are the coordinates in the source, before the piece is tilted for printing. Support and sprue positions are always in model coordinates.
- The **print scene** is the piece as it will be printed: mirrored, turned about Z and scaled (`printing.mirror`, `printing.spin`, `printing.scale`), tilted about X by `printing.tilt` degrees, lifted off the plate and offset (`place`), with supports, raft and sprue; a `cut` leaves out one side of a plane. The **model scene** is the piece as modelled.

A normal loop: `fc.read`, `fc.edit`, read the render result the edit prints, `shot` to look, repeat.";

fn flag_label(c: &Cmd, part: &str, arg: &str) -> String {
    let short = c
        .flags
        .iter()
        .find(|f| f.name == part)
        .and_then(|f| f.short)
        .map(|s| format!("-{s}, "))
        .unwrap_or_default();
    format!(
        "`{short}--{part}{}`",
        if arg.is_empty() {
            String::new()
        } else {
            format!(" {arg}")
        }
    )
}

fn opt_line(c: &Cmd, o: &Opt) -> String {
    let labels: Vec<String> = o.name.split('|').map(|p| flag_label(c, p, o.arg)).collect();
    format!("- {} — {}", labels.join(" / "), o.text)
}

/// One command in full: synopsis, what it does, options, examples.
fn entry(c: &Cmd) -> String {
    // a command without arguments needs no synopsis: it would only repeat the heading
    let synopsis = if c.usage == c.name {
        String::new()
    } else {
        format!("```\n{}\n```\n", c.usage)
    };
    let mut s = format!(
        "### `{}`\n{synopsis}{}",
        c.name,
        if c.details.is_empty() {
            c.summary
        } else {
            c.details
        }
    );
    if !c.opts.is_empty() {
        s.push_str("\n\nOptions:\n");
        s.push_str(
            &c.opts
                .iter()
                .map(|o| opt_line(c, o))
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    if !c.examples.is_empty() {
        s.push_str(&format!(
            "\n\nExamples:\n```\n{}\n```",
            c.examples.join("\n")
        ));
    }
    s
}

/// `help`: every command in one line, by group.
pub fn overview() -> String {
    let width = COMMANDS.iter().map(|c| c.name.len()).max().unwrap_or(0);
    let mut out = String::from(
        "fc commands (`help NAME` shows one in detail; read_instructions has the full reference)",
    );
    let mut group = "";
    for c in COMMANDS {
        if c.group != group {
            group = c.group;
            out.push_str(&format!("\n\n{group}"));
        }
        out.push_str(&format!("\n  {:<width$}  {}", c.name, c.summary));
    }
    out
}

/// `help NAME`: one command in detail, or all commands of a family (`help src`, `help supports`).
pub fn entries(query: &str) -> Result<String, String> {
    let q = query.trim().trim_start_matches("fc ").to_ascii_lowercase();
    let exact: Vec<&Cmd> = COMMANDS.iter().filter(|c| c.name == q).collect();
    let hits: Vec<&Cmd> = if exact.is_empty() {
        COMMANDS
            .iter()
            .filter(|c| {
                c.name.split(' ').next() == Some(q.as_str()) || c.group.to_ascii_lowercase() == q
            })
            .collect()
    } else {
        exact
    };
    if hits.is_empty() {
        return Err(format!("no command {query:?}; try: help"));
    }
    Ok(hits
        .iter()
        .map(|c| entry(c))
        .collect::<Vec<_>>()
        .join("\n\n"))
}

/// The settings table, from the rows the app sends: `{ path, values, now, text }`.
fn settings_section(rows: &Value) -> String {
    let mut s = String::from(
        "## Settings\n\nRead with `get [PATH]`, change with `set KEY=VALUE...`. Wrong keys, types and out-of-range values are rejected, and then nothing changes.\n\n| setting | values | now | meaning |\n|---|---|---|---|",
    );
    for r in rows.as_array().into_iter().flatten() {
        let cell = |k: &str| r[k].as_str().unwrap_or("").replace('|', "\\|");
        s.push_str(&format!(
            "\n| `{}` | {} | {} | {} |",
            cell("path"),
            cell("values"),
            cell("now"),
            cell("text")
        ));
    }
    s
}

/// Everything: how to run commands, the model, every command by group, and the settings
/// (`None` when the app could not supply them).
pub fn full(settings: Option<&Value>) -> String {
    let mut s = format!("# fc reference\n\n{CONCEPTS}");
    let mut group = "";
    for c in COMMANDS {
        if c.group != group {
            group = c.group;
            s.push_str(&format!("\n\n## {group}"));
        }
        s.push_str(&format!("\n\n{}", entry(c)));
    }
    s.push_str("\n\n");
    s.push_str(&match settings {
        Some(rows) => settings_section(rows),
        None => "## Settings\n\n(the settings list is unavailable right now; `get` prints the current settings)".to_string(),
    });
    s
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn every_flag_is_documented_and_every_doc_names_a_flag() {
        for c in COMMANDS {
            for f in c.flags {
                assert!(
                    c.opts
                        .iter()
                        .any(|o| o.name.split('|').any(|p| p == f.name)),
                    "`{}` takes --{} but does not document it",
                    c.name,
                    f.name
                );
            }
            for o in c.opts {
                for part in o.name.split('|') {
                    let f = c.flags.iter().find(|f| f.name == part).unwrap_or_else(|| {
                        panic!("`{}` documents --{part}, which it does not take", c.name)
                    });
                    assert_eq!(
                        f.value,
                        !o.arg.is_empty(),
                        "`{}` --{part}: a value needs a placeholder and a switch must not have one",
                        c.name
                    );
                }
            }
        }
    }

    #[test]
    fn every_command_is_described_once() {
        let mut seen = std::collections::HashSet::new();
        for c in COMMANDS {
            assert!(seen.insert(c.name), "{} is listed twice", c.name);
            assert!(
                !c.summary.is_empty() && !c.usage.is_empty() && !c.group.is_empty(),
                "{} lacks text",
                c.name
            );
            assert!(
                c.usage.starts_with(c.name.split(' ').next().unwrap()),
                "usage of {} should start with the command",
                c.name
            );
        }
    }

    #[test]
    fn full_reference_has_everything() {
        let rows = json!([{ "path": "printing.tilt", "values": "any", "now": "30", "text": "tilt about X" }]);
        let text = full(Some(&rows));
        for c in COMMANDS {
            assert!(
                text.contains(&format!("### `{}`", c.name)),
                "{} missing",
                c.name
            );
        }
        assert!(text.contains("## Running commands") && text.contains("## The model"));
        assert!(
            text.contains("| `printing.tilt` | any | 30 | tilt about X |"),
            "{text}"
        );
        assert!(full(None).contains("unavailable"));
    }

    #[test]
    fn every_catalog_group_and_family_is_in_the_reference() {
        let text = full(None);
        let mut groups = std::collections::HashSet::new();
        for c in COMMANDS {
            groups.insert(c.group);
            assert!(
                text.contains(&format!("### `{}`", c.name)),
                "{} missing",
                c.name
            );
        }
        for g in &groups {
            assert!(text.contains(&format!("## {g}")), "group {g} missing");
        }
        // The families of the print and picture workflow must exist and be reachable.
        for family in [
            "img ",
            "test",
            "library ",
            "place",
            "arrange",
            "cut",
            "layers",
            "zone ",
            "slice",
            "supports auto",
            "export",
        ] {
            assert!(
                COMMANDS
                    .iter()
                    .any(|c| c.name.starts_with(family.trim_end())),
                "no command {family}"
            );
        }
        for word in ["fc.read", "fc.edit", "fc.write"] {
            assert!(text.contains(word), "{word} missing from the reference");
        }
        let export = entries("export").unwrap();
        assert!(
            export.contains("--no-supports") && export.contains("--no-sprue"),
            "{export}"
        );
    }

    #[test]
    fn the_manual_names_the_key_tools() {
        let manual = super::super::notes();
        for word in [
            "img",
            "test",
            "slice",
            "library",
            "zone",
            "layers",
            "code",
            "supports auto",
            "place",
            "arrange",
            "cut",
            "never invent",
            "Numbers decide",
        ] {
            assert!(
                manual.contains(word),
                "the manual does not mention `{word}`"
            );
        }
        assert!(
            manual.len() <= 11_500,
            "the manual grew to {} bytes",
            manual.len()
        );
    }

    #[test]
    fn options_render_with_short_forms_and_alternatives() {
        let grep = entries("src grep").unwrap();
        assert!(
            grep.contains("`-E, --regex`") && grep.contains("`-C, --context N`"),
            "{grep}"
        );
        let shot = entries("shot").unwrap();
        assert!(
            shot.contains("`--grid` / `--no-grid`") && shot.contains("`--zoom N`"),
            "{shot}"
        );
    }

    #[test]
    fn help_overview_groups_commands() {
        let o = overview();
        for c in COMMANDS {
            assert!(o.contains(c.name));
        }
        assert!(
            o.contains("\n\nSource\n") && o.contains("\n\nSupports and sprue\n"),
            "{o}"
        );
        // the overview is a map, not the manual
        assert!(o.len() < 6000, "{} bytes", o.len());
    }

    #[test]
    fn help_entries_find_commands_and_families() {
        assert_eq!(entries("status").unwrap().matches("### `").count(), 1);
        assert!(entries("src").unwrap().matches("### `").count() >= 6);
        assert!(entries("supports").unwrap().matches("### `").count() >= 4);
        assert_eq!(entries("fc status").unwrap(), entries("status").unwrap());
        assert!(entries("nope").unwrap_err().contains("no command"));
    }

    /// `cargo test print_reference -- --ignored --nocapture` shows what the agent reads.
    #[test]
    #[ignore]
    fn print_reference() {
        let rows = json!([
            { "path": "printing.tilt", "values": "any", "now": "30", "text": "tilt of the piece about X when printing (degrees)" },
            { "path": "material.metal", "values": "silver925, gold18y", "now": "silver925", "text": "the metal" }
        ]);
        println!(
            "{}\n\n=========== help ===========\n{}\n\n=========== help src cat ===========\n{}",
            full(Some(&rows)),
            overview(),
            entries("src cat").unwrap()
        );
    }
}
