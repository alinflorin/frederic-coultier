//! Engines that hand a Python script to a CAD program installed on the machine and read back what it made:
//!
//! | ending         | program                                  | run as                                       |
//! |---------------|------------------------------------------|----------------------------------------------|
//! | `.freecad.py` | FreeCAD (`FreeCADCmd`)                   | `FreeCADCmd wrapper.py`                      |
//! | `.blender.py` | Blender                                  | `blender --background --python wrapper.py`   |
//! | `.rhino.py`   | Rhino 7/8 (Windows, macOS; not tested)   | `Rhino /runscript="-_RunPythonScript wrapper.py"` |
//!
//! The program is found on its own: the environment variable named in [`Program::env`], then the PATH, then the places
//! each operating system installs it. The wrapper runs the user's script, meshes the result and writes a binary STL (or the
//! error with its line) into a scratch directory, which is read back and removed.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::{Engine, Output};
use crate::render::RenderFailure;

/// A program that is not allowed to run longer than this per render is killed.
const TIMEOUT: Duration = Duration::from_secs(120);

pub struct Program {
    id: &'static str,
    name: &'static str,
    ext: &'static str,
    /// Environment variable that names the executable, taking precedence over the search.
    env: &'static str,
    /// Names looked up on the PATH.
    on_path: &'static [&'static str],
    wrapper: &'static str,
    install: &'static str,
}

/// How a program is started.
pub enum Found {
    Exe(PathBuf),
    /// Rhino in the "Rhino on Linux" flatpak (a Wine prefix inside): started with `flatpak run`, paths given as `Z:\` ones.
    RhinoFlatpak(&'static str),
}

const RHINO_FLATPAK: &str = "io.github.jabern.RhinoOnLinux";

pub struct External(&'static Program);

pub const FREECAD: External = External(&Program {
    id: "freecad",
    name: "FreeCAD (Python)",
    ext: ".freecad.py",
    env: "FREECADCMD",
    on_path: &["FreeCADCmd", "freecadcmd", "freecad.cmd"],
    wrapper: include_str!("freecad_wrapper.py"),
    install: "https://www.freecad.org/downloads.php",
});
pub const BLENDER: External = External(&Program {
    id: "blender",
    name: "Blender (Python)",
    ext: ".blender.py",
    env: "BLENDER",
    on_path: &["blender"],
    wrapper: include_str!("blender_wrapper.py"),
    install: "https://www.blender.org/download/",
});
pub const RHINO: External = External(&Program {
    id: "rhino",
    name: "Rhino (Python)",
    ext: ".rhino.py",
    env: "RHINO",
    on_path: &[],
    wrapper: include_str!("rhino_wrapper.py"),
    install: "https://www.rhino3d.com/download/",
});

impl Engine for External {
    fn id(&self) -> &'static str {
        self.0.id
    }
    fn name(&self) -> &'static str {
        self.0.name
    }
    fn extensions(&self) -> &'static [&'static str] {
        std::slice::from_ref(&self.0.ext)
    }

    fn render(&self, source: &str) -> Result<Output, RenderFailure> {
        let p = self.0;
        let exe = locate(p).ok_or_else(|| {
            RenderFailure::new(format!(
                "{} is not installed (or not found): get it from {}, or set {} to the path of its executable",
                p.name.trim_end_matches(" (Python)"),
                p.install,
                p.env
            ))
        })?;
        let dir = scratch(matches!(exe, Found::RhinoFlatpak(_))).map_err(|e| RenderFailure::new(format!("could not make a scratch folder: {e}")))?;
        let result = run(p, &exe, &dir, source);
        let _ = fs::remove_dir_all(&dir);
        result
    }
}

/// The programs found on this machine: (engine id, executable).
#[allow(dead_code)] // for the docs and dialogs
pub fn detected() -> Vec<&'static str> {
    [&FREECAD, &BLENDER, &RHINO].iter().filter(|e| locate(e.0).is_some()).map(|e| e.0.id).collect()
}

/// A fresh scratch folder; the flatpak sandbox sees the home folder but not `/tmp`, so it gets one there.
fn scratch(in_home: bool) -> std::io::Result<PathBuf> {
    static N: AtomicU64 = AtomicU64::new(0);
    let base = match std::env::var_os("HOME") {
        Some(h) if in_home => PathBuf::from(h).join(".cache").join("openrscad"),
        _ => std::env::temp_dir(),
    };
    let dir = base.join(format!("openrscad-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn run(p: &Program, exe: &Found, dir: &Path, source: &str) -> Result<Output, RenderFailure> {
    let (script, out, err, echo, wrapper) =
        (dir.join("script.py"), dir.join("out.stl"), dir.join("error.txt"), dir.join("echo.txt"), dir.join("wrapper.py"));
    let io = |e: std::io::Error| RenderFailure::new(format!("could not write the script: {e}"));
    fs::write(&script, source).map_err(io)?;
    let flatpak = matches!(exe, Found::RhinoFlatpak(_));
    // what the program is told: paths in its own notation (the flatpak's Rhino is a Windows program: `Z:\home\...`)
    let seen = |f: &Path| if flatpak { format!("Z:{}", f.display().to_string().replace('/', "\\")) } else { f.display().to_string() };
    let mut text = format!("{}\n{}", include_str!("external_common.py"), p.wrapper);
    if p.id == "rhino" {
        // Rhino is started by a launcher that may not hand the environment on: the paths go into the script itself
        let paths = [("CAD_SRC", &script), ("CAD_OUT", &out), ("CAD_ERR", &err), ("CAD_ECHO", &echo)]
            .map(|(k, f)| format!("os.environ[\"{k}\"] = r\"{}\"\n", seen(f)))
            .concat();
        text = format!("#! python3\nimport os\n{paths}{text}");
    }
    fs::write(&wrapper, text).map_err(io)?;

    let mut cmd = match exe {
        Found::Exe(x) => Command::new(x),
        Found::RhinoFlatpak(id) => {
            let mut c = Command::new("flatpak");
            c.args(["run", "--command=rhino-linux", id]);
            c
        }
    };
    match p.id {
        "freecad" => {
            cmd.arg(&wrapper);
        }
        "blender" => {
            cmd.args(["--background", "--factory-startup", "-noaudio", "--python"]).arg(&wrapper);
        }
        _ if flatpak => {
            cmd.arg("/nosplash").arg(format!("/runscript=-_RunPythonScript {}", quoted(&seen(&wrapper))));
        }
        _ => rhino_args(&mut cmd, &wrapper),
    }
    cmd.env("CAD_SRC", &script).env("CAD_OUT", &out).env("CAD_ERR", &err).env("CAD_ECHO", &echo);
    cmd.current_dir(dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());

    let mut child = cmd.spawn().map_err(|e| RenderFailure::new(format!("could not start {}: {e}", exe.shown())))?;
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if started.elapsed() > TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                if let Found::RhinoFlatpak(id) = exe {
                    // the Wine processes outlive the launcher
                    let _ = Command::new("flatpak").args(["run", "--command=rhino-linux", id, "--stop"]).stdout(Stdio::null()).stderr(Stdio::null()).status();
                }
                return Err(RenderFailure::new(format!("{} took longer than {} s and was stopped", p.name, TIMEOUT.as_secs())));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => return Err(RenderFailure::new(format!("lost track of {}: {e}", p.name))),
        }
    };

    if let Ok(text) = fs::read_to_string(&err) {
        let (line, message) = text.split_once('\n').unwrap_or(("", &text));
        let mut f = RenderFailure::new(message.trim().to_string());
        f.line = line.trim().parse().ok();
        return Err(f);
    }
    let bytes = fs::read(&out).map_err(|_| {
        RenderFailure::new(format!("{} ended ({status}) without producing a result; its own start-up may have failed", p.name))
    })?;
    let mesh = crate::meshedit::load(&bytes);
    if mesh.tris.is_empty() {
        return Err(RenderFailure::new(format!("the {} script made no solid geometry", p.name.trim_end_matches(" (Python)"))));
    }
    let echoes = fs::read_to_string(&echo).map(|t| t.lines().map(str::to_string).collect()).unwrap_or_default();
    Ok(Output { mesh, echoes, diagnostics: Vec::new() })
}

impl Found {
    fn shown(&self) -> String {
        match self {
            Found::Exe(p) => p.display().to_string(),
            Found::RhinoFlatpak(id) => format!("flatpak run {id}"),
        }
    }
}

fn quoted(s: &str) -> String {
    if s.contains(' ') { format!("\"{s}\"") } else { s.to_string() }
}

#[cfg(windows)]
fn rhino_args(cmd: &mut Command, wrapper: &Path) {
    use std::os::windows::process::CommandExt;
    cmd.raw_arg(format!("/nosplash /runscript=\"-_RunPythonScript \"\"{}\"\"\"", wrapper.display()));
}

#[cfg(not(windows))]
fn rhino_args(cmd: &mut Command, wrapper: &Path) {
    cmd.arg("-nosplash").arg(format!("-runscript=-_RunPythonScript \"{}\"", wrapper.display()));
}

// ---- finding the programs ----

/// The executable of a program: the environment variable, the PATH, then the usual install places.
pub fn locate(p: &Program) -> Option<Found> {
    if let Some(v) = std::env::var_os(p.env).map(PathBuf::from)
        && v.is_file()
    {
        return Some(Found::Exe(v));
    }
    for dir in std::env::var_os("PATH").iter().flat_map(std::env::split_paths) {
        for name in p.on_path {
            let f = dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
            if f.is_file() {
                return Some(Found::Exe(f));
            }
        }
    }
    if p.id == "rhino" && std::env::consts::OS == "linux" && rhino_flatpak_installed() {
        return Some(Found::RhinoFlatpak(RHINO_FLATPAK));
    }
    install_places(p.id).into_iter().find(|f| f.is_file()).map(Found::Exe)
}

/// Is "Rhino on Linux" (Rhino in a Wine prefix, as a flatpak) installed, for the user or the system?
fn rhino_flatpak_installed() -> bool {
    let user = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share/flatpak/app").join(RHINO_FLATPAK));
    user.into_iter().chain([PathBuf::from("/var/lib/flatpak/app").join(RHINO_FLATPAK)]).any(|d| d.is_dir())
}

/// Sub-folders of `dir` whose name starts with `prefix` (any case), the highest name first: the newest version.
fn children(dir: &Path, prefix: &str) -> Vec<PathBuf> {
    let Ok(read) = fs::read_dir(dir) else { return Vec::new() };
    let mut found: Vec<PathBuf> = read
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().starts_with(&prefix.to_lowercase())))
        .collect();
    found.sort_by_key(|a| std::cmp::Reverse(natural(a)));
    found
}

/// A sort key that puts "Rhino 8" after "Rhino 7" and "Blender 4.10" after "Blender 4.2".
fn natural(p: &Path) -> Vec<(u8, u64, String)> {
    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let mut key = Vec::new();
    let mut digits = String::new();
    for c in name.chars().chain(std::iter::once('\0')) {
        if c.is_ascii_digit() {
            digits.push(c);
        } else {
            if !digits.is_empty() {
                key.push((1, digits.parse().unwrap_or(0), String::new()));
                digits.clear();
            }
            key.push((0, 0, c.to_string()));
        }
    }
    key
}

fn install_places(id: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    match std::env::consts::OS {
        "windows" => {
            let roots: Vec<PathBuf> = ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"]
                .iter()
                .filter_map(|v| std::env::var_os(v).map(PathBuf::from))
                .chain(std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join("Programs")))
                .collect();
            for root in roots {
                match id {
                    "freecad" => out.extend(children(&root, "FreeCAD").into_iter().map(|d| d.join("bin").join("FreeCADCmd.exe"))),
                    "blender" => out.extend(
                        children(&root.join("Blender Foundation"), "Blender").into_iter().map(|d| d.join("blender.exe")),
                    ),
                    _ => out.extend(children(&root, "Rhino").into_iter().map(|d| d.join("System").join("Rhino.exe"))),
                }
            }
        }
        "macos" => {
            let apps = Path::new("/Applications");
            match id {
                "freecad" => {
                    for app in children(apps, "FreeCAD") {
                        out.push(app.join("Contents/Resources/bin/freecadcmd"));
                        out.push(app.join("Contents/MacOS/FreeCADCmd"));
                    }
                }
                "blender" => out.extend(children(apps, "Blender").into_iter().map(|a| a.join("Contents/MacOS/Blender"))),
                _ => out.extend(children(apps, "Rhino").into_iter().map(|a| a.join("Contents/MacOS/Rhino"))),
            }
        }
        _ => {
            // Linux and the like: the package managers' places, then /opt (unpacked tarballs, AppImage extractions)
            let home = std::env::var_os("HOME").map(PathBuf::from);
            let mut bins: Vec<PathBuf> = ["/usr/bin", "/usr/local/bin", "/snap/bin", "/var/lib/flatpak/exports/bin"].map(PathBuf::from).into();
            bins.extend(home.iter().flat_map(|h| [h.join(".local/bin"), h.join(".local/share/flatpak/exports/bin")]));
            match id {
                "freecad" => {
                    for b in &bins {
                        out.push(b.join("FreeCADCmd"));
                        out.push(b.join("freecadcmd"));
                        out.push(b.join("freecad.cmd"));
                    }
                    out.extend(children(Path::new("/opt"), "freecad").into_iter().map(|d| d.join("bin/FreeCADCmd")));
                }
                "blender" => {
                    out.extend(bins.iter().map(|b| b.join("blender")));
                    out.extend(children(Path::new("/opt"), "blender").into_iter().map(|d| d.join("blender")));
                }
                _ => {} // Rhino does not exist for Linux
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_version_sorts_first() {
        let dir = std::env::temp_dir().join(format!("openrscad-natural-{}", std::process::id()));
        for n in ["Blender 4.2", "Blender 4.10", "Blender 3.6", "Other"] {
            fs::create_dir_all(dir.join(n)).unwrap();
        }
        let names: Vec<String> = children(&dir, "blender").iter().map(|p| p.file_name().unwrap().to_string_lossy().into()).collect();
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(names, ["Blender 4.10", "Blender 4.2", "Blender 3.6"]);
    }

    #[test]
    fn extension_picks_the_external_engine() {
        assert_eq!(super::super::engine_for("gear.freecad.py").unwrap().id(), "freecad");
        assert_eq!(super::super::engine_for("Rock.BLENDER.py").unwrap().id(), "blender");
        assert_eq!(super::super::engine_for("a.rhino.py").unwrap().id(), "rhino");
        assert!(super::super::engine_for("helper.py").is_none());
    }

    /// Runs for real when the program is installed; says so and passes when it is not.
    fn try_render(e: &External, source: &str) -> Option<Result<Output, RenderFailure>> {
        if locate(e.0).is_none() {
            eprintln!("{} not installed: skipped", e.0.id);
            return None;
        }
        Some(e.render(source))
    }

    #[test]
    fn freecad_makes_a_box_and_reports_errors() {
        if let Some(r) = try_render(&FREECAD, "print('hi')\nresult = Part.makeBox(10, 20, 30)\n") {
            let out = r.unwrap_or_else(|e| panic!("{}", e.message));
            assert_eq!(out.echoes, ["hi"]);
            let (lo, hi) = crate::meshedit::bounds(&out.mesh).unwrap();
            assert!((hi[0] - lo[0] - 10.0).abs() < 1e-3 && (hi[2] - lo[2] - 30.0).abs() < 1e-3);
        }
        if let Some(r) = try_render(&FREECAD, "x = 1\nraise ValueError('nope')\n") {
            let e = r.err().unwrap();
            assert_eq!(e.line, Some(2));
            assert!(e.message.contains("nope"));
        }
    }

    /// Opens a Rhino window (slow): run with `--ignored`.
    #[test]
    #[ignore]
    fn rhino_makes_a_sphere() {
        if let Some(r) = try_render(&RHINO, "print('hi')\nrs.AddSphere((0, 0, 0), 5)\n") {
            let out = r.unwrap_or_else(|e| panic!("{}", e.message));
            assert_eq!(out.echoes, ["hi"]);
            let (lo, hi) = crate::meshedit::bounds(&out.mesh).unwrap();
            assert!((hi[0] - lo[0] - 10.0).abs() < 0.5);
        }
    }

    #[test]
    fn blender_makes_a_cube() {
        let src = "bpy.ops.mesh.primitive_cube_add(size=10)\n";
        if let Some(r) = try_render(&BLENDER, src) {
            let out = r.unwrap_or_else(|e| panic!("{}", e.message));
            let (lo, hi) = crate::meshedit::bounds(&out.mesh).unwrap();
            assert!((hi[0] - lo[0] - 10.0).abs() < 1e-3);
        }
    }
}
