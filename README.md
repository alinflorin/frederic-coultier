# frederic-coultier
## Engines and source files

A project is a set of source files. The ending of a file name picks the engine that compiles it, and all the compiled
files are joined (union) into the one model that is previewed, checked and exported.

| ending          | engine | language and kernel |
|-----------------|--------|---------------------|
| `.scad`         | openrscad | OpenSCAD |
| `.manifold.js`  | Manifold (native, C++) | JavaScript (QuickJS) with the `manifold-3d` API |
| `.occt.js`      | OpenCASCADE 8.0.1 (via `cadrum`, precompiled for every target) | JavaScript: `Shape` and `Wire`; fillet, chamfer, shell, loft, sweep |
| `.truck.js`     | monstertruck (pure Rust, Apache-2.0) | JavaScript: `Solid` and `Profile` |
| `.sculta`       | Sculta (pure Rust, **GPL-3.0-or-later**) | Sculta-Pipe: a pipe language, `name = box(4, 2, 1) \| bevel(vertical, 0.2) \| cut(cyl(0.5, 2))`; strict, watertight booleans |
| `.brepkit.js`   | brepkit (pure Rust, **AGPL-3.0**) | JavaScript: `Solid` and `Profile` |
| `.freecad.py`   | FreeCAD (`FreeCADCmd`), **installed separately** | Python: `App`, `Part`, `doc`; set `result` to a shape or a list |
| `.blender.py`   | Blender, **installed separately** | Python: `bpy` in an empty scene; every visible object is the model |
| `.rhino.py`     | Rhino 8/9, **installed separately** (Windows, macOS; on Linux Rhino for Windows under Wine) | Python: `rs`, `Rhino`, `sc`; every visible object is the model |

The Python engines shell out: the program is found by itself (the `FREECADCMD`, `BLENDER` or `RHINO` environment variable, then the `PATH`, then the usual
install folders of Windows, macOS and Linux), run in the background on the script, and its result is read back as a mesh. Each render starts the
program (Rhino is started once and kept open while the app runs, its window included), so they are slower than the built-in engines; `print` shows as echo output and a Python error names its line.

A script is a function body that `return`s a solid or an array of solids; `console.log` appears as echo output and an error
names its file and line. `.fc` files store each file as `src/NAME` (format version 2; version 1 files still open).
The code is in `src-tauri/src/engine/`, each engine with its own JS prelude (`*_prelude.js`) that defines its API.

### Unit tests for parts

A file named `NAME.test.<ending>` tests `NAME.<ending>` (`ring.test.manifold.js` tests `ring.manifold.js`; the same for `.occt.js`,
`.truck.js`, `.brepkit.js` and `.scad`; the Python engines have none). It makes no part: it is left out of the model, the render, the export
and the change detection, so editing a test never rebuilds the model. A JavaScript test file registers tests with `test(name, fn)`
(also `it`, `describe`), builds the part with `build(file?, params?)` (volume, area, min/max/size, center, shells, genus, watertight, parts;
`params` overrides the top-level `name = number;` sliders of that build only; `build('*')` is the whole model) and checks with `expect` (`toBe`,
`toEqual`, `toBeCloseTo`, `toBeBetween`, `toBeGreaterThan`..., `toBeTruthy`, `toContain`, `toThrow`, `.not`). A `.test.scad` file `include`s the
model and `assert()`s. The runner is `src-tauri/src/engine/part_tests.rs` (QuickJS, with a stop switch and a time limit); run it from the **Tests**
section under the parameters of the source pane (run all, a file, one test, stop) or with `fc`'s `test [FILE] [--name TEXT]`.

**License note:** Sculta is GPL-3.0-or-later and `brepkit` is AGPL-3.0-only and is included by default (cargo feature `brepkit`). A build that includes it is
subject to the AGPL unless you hold brepkit's commercial license; `--no-default-features` leaves it out.

## Agent access (MCP)

While the app runs it serves an MCP endpoint on loopback, so an agent (or the MCP inspector) can
read and edit the open project, take pictures of the preview, run checks and manage supports (placed by the slicer engine, steered by no-support and forced-support zones) and sprue, and preview the printed layers and the islands that would print in mid-air.

- URL: `http://127.0.0.1:45555/mcp`. Host and port are set in **Preferences → Agent connection**, which also shows whether
  the server runs, copies the URL and prints the `claude mcp add` command. The port is never chosen at random: if it is taken,
  Preferences says so and the server stays off until you pick another.
- No token: by default the server only listens on loopback, checks the `Host` header, and refuses any request that carries an
  `Origin` header, so web pages can't reach it. Other programs on the same machine can. Setting a host other than loopback
  (for example `0.0.0.0`) exposes the app to the network without a password; Preferences warns about it.
- Inspector: `npx @modelcontextprotocol/inspector`, transport Streamable HTTP, the URL above.

It exposes just three tools, to keep the agent's context small:

- `read_instructions` returns the user's own notes followed by the reference of `fc`, a command line that exists only inside the app.
  Agents are told, in the server instructions and in both tool descriptions, to read it before anything else, and `code` and `exec_fc`
  refuse to run until it has been read (once per app start: stateless clients can't be told apart per session).
- `code` (preferred) runs JavaScript, the body of an async function, in a sandbox (QuickJS: no files, network or timers, memory limit, 60 s of computing without a command stops it, Stop ends it). `await fc(cmd, {stdin?, images?})` runs a command line and returns its text (it throws with the message and usage when the command fails), `fc.safe`, `fc.q`, `print`/`console.log` and the return value are the only output, and the pictures of `shot`/`render`/`diff-shot`/`img` are attached in order. **Source files are changed only here**: `fc.read`, `fc.edit(file, old, new, {all?, wait?})` and `fc.write(file, content, {wait?})` follow Claude Code's Read/Edit/Write rules (exact text, must occur once unless `all`, the file must have been read and be unchanged since). The sandbox is `src-tauri/src/agent/cli/code.rs` (`run_code`), usable by any caller.
- `exec_fc` runs one `fc` command line (`args` without the leading `fc`), e.g. `src cat 1:40`, `shot --view top`, `check --deep`.
- Pictures are numbered per conversation: what the user attaches in the chat and every picture a command returns (`shot`, `img view`) get a number (`img ls`). The `img` commands (`img view N --grid --crop X,Y,W,H --enhance --edges`, `img mask`, `img contour`, `img colors`, `img scale`, `img measure --circle`, `img compare N --view front`) let the agent study a reference photo in original pixels and compare the model's silhouette with it (IoU, per-band widths, red/blue difference picture). All image processing is native Rust in `src-tauri/src/img` (the `image` crate only decodes and encodes). `shot --turnaround` already returns the six views as one labelled 3 × 2 sheet.

**Your notes are [`src-tauri/docs/fc-cli.md`](src-tauri/docs/fc-cli.md)**: write whatever the agent should know or follow. They come
first in `read_instructions`; `<!-- comments -->` are not sent. In debug builds the file is read from disk on every call, so changes
show up without a rebuild; release builds embed it. The command reference below them is generated from the code
(`src-tauri/src/agent/cli/catalog.rs`), so it cannot go out of date.

Code: `src-tauri/src/agent/` (`cli/` parser and commands, `server.rs`, `tools.rs`, `text.rs` exact-text edits and reads, `cli/code.rs` the code sandbox) and
`src/agent/` (what each operation does in the app: it works on the live project, so the user sees changes as they happen).
