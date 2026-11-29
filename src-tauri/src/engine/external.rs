//! Engines that hand a Python script to a CAD program installed on the machine and read back what it made:
//!
//! | ending         | program                                  | run as                                       |
//! |---------------|------------------------------------------|----------------------------------------------|
//! | `.freecad.py` | FreeCAD (`FreeCADCmd`)                   | `FreeCADCmd wrapper.py`                      |
//! | `.blender.py` | Blender                                  | `blender --background --python wrapper.py`   |
//! | `.rhino.py`   | Rhino 8/9 (Windows, macOS; Linux: Rhino for Windows under Wine) | one session, see below |
//!
//! FreeCAD and Blender start once per render. Rhino starts once per run of the app: a watcher script in it takes one script per
//! request (a file in a spool folder), so only the first render waits for Rhino to come up (about half a minute under Wine).
//!
//! The program is found on its own: the environment variable named in [`Program::env`], then the PATH, then the places
//! each operating system installs it. The wrapper runs the user's script, meshes the result and writes a binary STL (or the
//! error with its line) into a scratch directory, which is read back and removed.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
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
#[derive(Clone)]
pub enum Found {
    Exe(PathBuf),
    /// Rhino for Windows under Wine (Linux): `wine` run on the prefix Rhino is installed in, paths given as `Z:\` ones.
    RhinoWine { wine: PathBuf, prefix: PathBuf, exe: String },
}

/// The data folder of the "Rhino on Linux" flatpak: its Wine prefixes and its patched Wine. Only used as files, the flatpak itself is not run.
fn rhino_on_linux_data() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".var/app/io.github.jabern.RhinoOnLinux/data"))
}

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
        if p.id == "rhino" {
            return render_rhino(p, &exe, source);
        }
        let dir = scratch().map_err(|e| RenderFailure::new(format!("could not make a scratch folder: {e}")))?;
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

fn scratch() -> std::io::Result<PathBuf> {
    static N: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!("openrscad-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn io_err(e: std::io::Error) -> RenderFailure {
    RenderFailure::new(format!("could not write the script: {e}"))
}

/// A program started on one script: FreeCAD and Blender.
fn run(p: &Program, exe: &Found, dir: &Path, source: &str) -> Result<Output, RenderFailure> {
    let (script, out, err, echo, wrapper) =
        (dir.join("script.py"), dir.join("out.stl"), dir.join("error.txt"), dir.join("echo.txt"), dir.join("wrapper.py"));
    fs::write(&script, source).map_err(io_err)?;
    fs::write(&wrapper, format!("{}\n{}", include_str!("external_common.py"), p.wrapper)).map_err(io_err)?;

    let Found::Exe(x) = exe else { return Err(RenderFailure::new(format!("{} cannot be started this way", p.name))) };
    let mut cmd = Command::new(x);
    match p.id {
        "freecad" => {
            cmd.arg(&wrapper);
        }
        _ => {
            cmd.args(["--background", "--factory-startup", "-noaudio", "--python"]).arg(&wrapper);
        }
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
                return Err(RenderFailure::new(format!("{} took longer than {} s and was stopped", p.name, TIMEOUT.as_secs())));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => return Err(RenderFailure::new(format!("lost track of {}: {e}", p.name))),
        }
    };
    collect(p, &out, &err, &echo, &format!("ended ({status})"))
}

/// What the wrapper left: the error with its line, or the mesh and the echoes.
fn collect(p: &Program, out: &Path, err: &Path, echo: &Path, ended: &str) -> Result<Output, RenderFailure> {
    if let Ok(text) = fs::read_to_string(err) {
        let (line, message) = text.split_once('\n').unwrap_or(("", &text));
        let mut f = RenderFailure::new(message.trim().to_string());
        f.line = line.trim().parse().ok();
        return Err(f);
    }
    let bytes = fs::read(out)
        .map_err(|_| RenderFailure::new(format!("{} {ended} without producing a result; its own start-up may have failed", p.name)))?;
    let mesh = crate::meshedit::load(&bytes);
    if mesh.tris.is_empty() {
        return Err(RenderFailure::new(format!("the {} script made no solid geometry", p.name.trim_end_matches(" (Python)"))));
    }
    let echoes = fs::read_to_string(echo).map(|t| t.lines().map(str::to_string).collect()).unwrap_or_default();
    Ok(Output { mesh, echoes, diagnostics: Vec::new() })
}

// ---- Rhino: one session for the whole run of the app ----

/// A running Rhino with the watcher script in it: it takes a script per request, so Rhino starts once.
struct Session {
    child: Child,
    dir: PathBuf,
    next: u64,
    exe: Found,
}

static RHINO_SESSION: Mutex<Option<Session>> = Mutex::new(None);
/// Rhino (with Python) can take this long to come up the first time.
const START_TIMEOUT: Duration = Duration::from_secs(240);

fn seen(exe: &Found, f: &Path) -> String {
    // Rhino under Wine is a Windows program: it names the files `Z:\tmp\...`
    if matches!(exe, Found::RhinoWine { .. }) { format!("Z:{}", f.display().to_string().replace('/', "\\")) } else { f.display().to_string() }
}

fn kill_wine(exe: &Found) {
    if let Found::RhinoWine { wine, prefix, .. } = exe {
        let _ = Command::new(wine.with_file_name("wineserver"))
            .arg("-k")
            .env("WINEPREFIX", prefix)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

fn end(mut s: Session) {
    let _ = fs::write(s.dir.join("quit"), "");
    let _ = s.child.kill();
    let _ = s.child.wait();
    kill_wine(&s.exe);
    let _ = fs::remove_dir_all(&s.dir);
}

/// Closes the Rhino of the session, if one runs (when the app exits).
pub fn shutdown() {
    if let Some(s) = RHINO_SESSION.lock().unwrap_or_else(|e| e.into_inner()).take() {
        end(s);
    }
}

fn start(p: &Program, exe: &Found) -> Result<Session, RenderFailure> {
    let dir = scratch().map_err(|e| RenderFailure::new(format!("could not make a scratch folder: {e}")))?;
    let (wrapper, watcher) = (dir.join("wrapper.py"), dir.join("watcher.py"));
    fs::write(&wrapper, format!("#! python3\n{}\n{}", include_str!("external_common.py"), p.wrapper)).map_err(io_err)?;
    fs::write(&watcher, format!("#! python3\nSPOOL = r\"{}\"\n{}", seen(exe, &dir), include_str!("rhino_watcher.py"))).map_err(io_err)?;

    let mut cmd = match exe {
        Found::Exe(x) => {
            let mut c = Command::new(x);
            rhino_args(&mut c, &watcher);
            c
        }
        Found::RhinoWine { wine, prefix, exe: name } => {
            // Rhino looks for `/runscript="..."` in its raw command line, and Wine would quote the whole argument: so the line is
            // written into a batch file, which `cmd` hands over untouched
            let bat = dir.join("run.bat");
            let line = format!(
                "\"C:\\Program Files\\{name}\\System\\Rhino.exe\" /nosplash /runscript=\"-_RunPythonScript {}\"\r\n",
                seen(exe, &watcher)
            );
            fs::write(&bat, line).map_err(io_err)?;
            let mut c = Command::new(wine);
            c.args(["cmd", "/c"]).arg(seen(exe, &bat));
            c.env("WINEPREFIX", prefix).env("WINEDEBUG", "-all").env_remove("PYTHONPATH").env_remove("PYTHONHOME");
            // the overrides the Rhino on Linux launcher sets: Wine's own OpenMP, the native shader compiler
            c.env("WINEDLLOVERRIDES", "vcomp140=builtin;d3dcompiler_47=native,builtin");
            c
        }
    };
    cmd.current_dir(&dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let child = cmd.spawn().map_err(|e| RenderFailure::new(format!("could not start {}: {e}", exe.shown())))?;
    let mut session = Session { child, dir: dir.clone(), next: 0, exe: exe.clone() };
    let started = Instant::now();
    while !dir.join("ready").exists() {
        let gone = matches!(session.child.try_wait(), Ok(Some(_)));
        if gone || started.elapsed() > START_TIMEOUT {
            let why = if gone { "closed during its start-up" } else { "did not come up in time" };
            end(session);
            return Err(RenderFailure::new(format!("{} {why}", p.name)));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(session)
}

fn render_rhino(p: &Program, exe: &Found, source: &str) -> Result<Output, RenderFailure> {
    let mut guard = RHINO_SESSION.lock().unwrap_or_else(|e| e.into_inner());
    // a Rhino the user closed (or one that crashed) is started again
    if guard.as_mut().is_some_and(|s| matches!(s.child.try_wait(), Ok(Some(_))))
        && let Some(s) = guard.take()
    {
        end(s);
    }
    if guard.is_none() {
        *guard = Some(start(p, exe)?);
    }
    let Some(s) = guard.as_mut() else { return Err(RenderFailure::new("Rhino is not running".into())) };
    s.next += 1;
    let at = |ext: &str| s.dir.join(format!("{}.{ext}", s.next));
    let (src, go, out, err, echo, done) = (at("src"), at("go"), at("stl"), at("err"), at("echo"), at("stl.done"));
    fs::write(&src, source).map_err(io_err)?;
    fs::write(&go, "").map_err(io_err)?;
    let started = Instant::now();
    let result = loop {
        if done.exists() {
            break Some(collect(p, &out, &err, &echo, "answered"));
        }
        if started.elapsed() > TIMEOUT || matches!(s.child.try_wait(), Ok(Some(_))) {
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    for f in [&src, &go, &out, &err, &echo, &done] {
        let _ = fs::remove_file(f);
    }
    match result {
        Some(r) => r,
        None => {
            // it does not answer any more: the next render starts a new one
            if let Some(s) = guard.take() {
                end(s);
            }
            Err(RenderFailure::new(format!("{} did not answer in {} s and was closed", p.name, TIMEOUT.as_secs())))
        }
    }
}

impl Found {
    fn shown(&self) -> String {
        match self {
            Found::Exe(p) => p.display().to_string(),
            Found::RhinoWine { wine, .. } => format!("{} (Rhino)", wine.display()),
        }
    }
}

#[cfg(windows)]
fn rhino_args(cmd: &mut Command, script: &Path) {
    use std::os::windows::process::CommandExt;
    cmd.raw_arg(format!("/nosplash /runscript=\"-_RunPythonScript \"\"{}\"\"\"", script.display()));
}

#[cfg(not(windows))]
fn rhino_args(cmd: &mut Command, script: &Path) {
    cmd.arg("-nosplash").arg(format!("-runscript=-_RunPythonScript \"{}\"", script.display()));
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
    if p.id == "rhino" && std::env::consts::OS == "linux" {
        return rhino_under_wine();
    }
    install_places(p.id).into_iter().find(|f| f.is_file()).map(Found::Exe)
}

/// Rhino for Windows in a Wine prefix: the prefix is `RHINO_PREFIX` / `WINEPREFIX`, or one the "Rhino on Linux" flatpak made
/// (newest Rhino first); Wine is `WINE`, the flatpak's patched one, or the `wine` of the PATH.
fn rhino_under_wine() -> Option<Found> {
    let data = rhino_on_linux_data();
    let wine = std::env::var_os("WINE")
        .map(PathBuf::from)
        .into_iter()
        .chain(data.iter().map(|d| d.join("wine-rhino/bin/wine")))
        .chain(std::env::var_os("PATH").iter().flat_map(std::env::split_paths).map(|d| d.join("wine")))
        .find(|w| w.is_file())?;
    let explicit = ["RHINO_PREFIX", "WINEPREFIX"].iter().filter_map(std::env::var_os).map(PathBuf::from);
    let made = [9, 8, 7].into_iter().filter_map(|v| data.as_ref().map(|d| d.join(format!("prefix-rhino{v}"))));
    for prefix in explicit.chain(made) {
        let programs = prefix.join("drive_c/Program Files");
        for dir in children(&programs, "Rhino") {
            if dir.join("System/Rhino.exe").is_file() {
                let exe = dir.file_name()?.to_string_lossy().into_owned();
                return Some(Found::RhinoWine { wine, prefix, exe });
            }
        }
    }
    None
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
}
