//! Unit tests for the parts. A test file is named after the file it tests and ends in an engine's ending:
//! `ring.test.manifold.js` tests `ring.manifold.js`. It makes no part of the model; it only runs here.
//!
//! * JavaScript test files (every engine's `.js` ending) register tests with `test(name, fn)` (also `it`, `describe`),
//!   build the part with `build(file?, params?)` and check the measurements with `expect`. They run on QuickJS.
//! * `.test.scad` files are plain OpenSCAD: they `include <ring.scad>` and `assert()` things; the file is one test.
//!
//! `build` renders the subject through the normal engines (cached for the whole run) and returns its volume, area,
//! bounding box, shells, genus and whether it is watertight; `params` overrides the slider values (the top-level
//! `name = number;` lines) of that build only.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use regex::Regex;
use rquickjs::{Ctx, Function};
use serde::Serialize;
use serde_json::{Map, Value, json};

use super::js::{self, Limits, script_position, throw};
use super::{SourceFile, engine_for, is_test_file, test_subject};
use crate::meshtools;
use crate::render;

/// The one test a `.test.scad` file has.
pub const SCAD_TEST: &str = "the asserts hold";
/// Evaluation fuel of a `.test.scad` file (see `scad`).
const SCAD_BUDGET: u64 = 200_000_000;
/// Longest a whole run may take unless the caller says otherwise.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TestResult {
    pub file: String,
    pub name: String,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    pub ms: u64,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TestReport {
    pub tests: Vec<TestResult>,
    pub logs: Vec<String>,
    pub ms: u64,
    /// The run was stopped or hit its time limit before every test ran.
    pub cut_short: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TestListing {
    pub file: String,
    pub names: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
}

/// Which tests to run: a file, and one test of it (both absent: all).
#[derive(Debug, Clone, Default)]
pub struct TestFilter {
    pub file: Option<String>,
    pub name: Option<String>,
}

/// The files that make the model: an engine, not a test, some code.
fn model_files(files: &[SourceFile]) -> Vec<&SourceFile> {
    files
        .iter()
        .filter(|f| {
            engine_for(&f.name).is_some() && !is_test_file(&f.name) && !f.text.trim().is_empty()
        })
        .collect()
}

fn test_files(files: &[SourceFile]) -> Vec<&SourceFile> {
    files.iter().filter(|f| is_test_file(&f.name)).collect()
}

const PYTHON_NOTE: &str = "unit tests are written in JavaScript (.test.manifold.js, .test.occt.js, ...) or OpenSCAD (.test.scad); the Python engines (FreeCAD, Blender, Rhino) have none";

fn is_python(name: &str) -> bool {
    name.to_lowercase().ends_with(".py")
}

/// Files whose parameters are plain `name = number` lines with `#` comments, as in Python (and Sculta-Pipe).
fn hash_style(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.ends_with(".py") || lower.ends_with(".sculta")
}

fn is_scad(name: &str) -> bool {
    engine_for(name).is_some_and(|e| e.id() == "scad")
}

// ---- parameter overrides ----

struct Slot {
    name: String,
    /// Byte range of the literal in the source.
    at: std::ops::Range<usize>,
    boolean: bool,
}

fn slots(file: &str, text: &str) -> Vec<Slot> {
    let py = hash_style(file);
    let number = r"-?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?";
    let re = if py {
        Regex::new(&format!(r"^()([A-Za-z_]\w*)(\s*=\s*)({number}|True|False)(\s*;?)(.*)$"))
    } else {
        Regex::new(&format!(r"^(\s*(?:(?:const|let|var)\s+)?)([A-Za-z_]\w*)(\s*=\s*)({number}|true|false)(\s*;)(.*)$"))
    }
    .expect("a valid pattern");
    let mut out: Vec<Slot> = Vec::new();
    let (mut offset, mut block) = (0, false);
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\n', '\r']);
        let trimmed = body.trim_start();
        let was_block = block;
        if !py {
            if block {
                if let Some(end) = trimmed.find("*/") {
                    block = trimmed[end + 2..].contains("/*") && !trimmed[end + 2..].contains("*/");
                }
            } else if trimmed.starts_with("/*") && !trimmed.contains("*/") {
                block = true;
            }
        }
        let comment = if py {
            trimmed.starts_with('#')
        } else {
            trimmed.starts_with("//") || trimmed.starts_with("/*")
        };
        if !was_block
            && !comment
            && let Some(m) = re.captures(body)
        {
            let name = m[2].to_string();
            if !out.iter().any(|s| s.name == name) {
                let start = offset + m[1].len() + m[2].len() + m[3].len();
                out.push(Slot {
                    name,
                    at: start..start + m[4].len(),
                    boolean: m[4].eq_ignore_ascii_case("true")
                        || m[4].eq_ignore_ascii_case("false"),
                });
            }
        }
        offset += line.len();
    }
    out
}

/// The source of `file` with the parameters in `overrides` set to their values.
pub fn with_params(
    file: &str,
    text: &str,
    overrides: &Map<String, Value>,
) -> Result<String, String> {
    let have = slots(file, text);
    let py = hash_style(file);
    let mut edits: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    for (name, value) in overrides {
        let Some(slot) = have.iter().find(|s| &s.name == name) else {
            let names: Vec<&str> = have.iter().map(|s| s.name.as_str()).collect();
            return Err(format!(
                "build(): {file} has no parameter {name:?} (it has: {}); only top-level `name = number;` lines are parameters",
                if names.is_empty() {
                    "none".to_string()
                } else {
                    names.join(", ")
                }
            ));
        };
        let literal = match (slot.boolean, value) {
            (true, Value::Bool(b)) => match (py, b) {
                (true, true) => "True".to_string(),
                (true, false) => "False".to_string(),
                (false, b) => b.to_string(),
            },
            (false, Value::Number(n)) if n.as_f64().is_some_and(f64::is_finite) => n.to_string(),
            (true, _) => {
                return Err(format!(
                    "build(): parameter {name:?} of {file} is true/false"
                ));
            }
            (false, _) => return Err(format!("build(): parameter {name:?} of {file} is a number")),
        };
        edits.push((slot.at.clone(), literal));
    }
    edits.sort_by_key(|(r, _)| std::cmp::Reverse(r.start));
    let mut out = text.to_string();
    for (r, literal) in edits {
        out.replace_range(r, &literal);
    }
    Ok(out)
}

// ---- measurements ----

fn r6(v: f64) -> f64 {
    let r = (v * 1e6).round() / 1e6;
    if r == 0.0 { 0.0 } else { r }
}

fn triple(v: [f64; 3]) -> Value {
    json!([r6(v[0]), r6(v[1]), r6(v[2])])
}

/// Genus of the closed surface (summed over its shells): `shells - (V - E + F) / 2`.
fn genus(mesh: &openrscad_geom::Mesh, shells: usize) -> i64 {
    let m = mesh.welded(1e-4);
    let used: HashSet<u32> = m.tris.iter().flatten().copied().collect();
    let mut edges: HashSet<(u32, u32)> = HashSet::new();
    for t in &m.tris {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            edges.insert((a.min(b), a.max(b)));
        }
    }
    let chi = used.len() as i64 - edges.len() as i64 + m.tris.len() as i64;
    shells as i64 - chi / 2
}

fn measurement(name: &str, mesh: &openrscad_geom::Mesh) -> Map<String, Value> {
    let stats = meshtools::analyze(mesh);
    let (lo, hi) = mesh.bbox().unwrap_or(([0.0; 3], [0.0; 3]));
    let mut m = Map::new();
    m.insert("name".into(), json!(name));
    m.insert("volume".into(), json!(r6(stats.volume)));
    m.insert("area".into(), json!(r6(stats.area)));
    m.insert("min".into(), triple(lo));
    m.insert("max".into(), triple(hi));
    m.insert(
        "size".into(),
        triple([hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]]),
    );
    m.insert("triangles".into(), json!(stats.triangles));
    m.insert("shells".into(), json!(stats.shells));
    m.insert("openEdges".into(), json!(stats.open_edges));
    m.insert(
        "watertight".into(),
        json!(
            stats.triangles > 0
                && stats.open_edges + stats.non_manifold_edges + stats.winding_edges == 0
        ),
    );
    m.insert("genus".into(), json!(genus(mesh, stats.shells)));
    m
}

fn measure(
    name: &str,
    mesh: &openrscad_geom::Mesh,
    parts: &[(String, Arc<openrscad_geom::Mesh>)],
) -> Value {
    let mut m = measurement(name, mesh);
    let (lo, hi) = mesh.bbox().unwrap_or(([0.0; 3], [0.0; 3]));
    m.insert(
        "center".into(),
        triple([
            (lo[0] + hi[0]) / 2.0,
            (lo[1] + hi[1]) / 2.0,
            (lo[2] + hi[2]) / 2.0,
        ]),
    );
    let list: Vec<Value> = if parts.is_empty() {
        vec![Value::Object(measurement(name, mesh))]
    } else {
        parts
            .iter()
            .map(|(n, p)| Value::Object(measurement(n, p)))
            .collect()
    };
    m.insert("parts".into(), Value::Array(list));
    Value::Object(m)
}

// ---- the JavaScript side ----

const PRELUDE: &str = r#"
(function () {
  const show = (v) => {
    if (typeof v === 'number') return String(Math.round(v * 1e6) / 1e6);
    if (typeof v === 'string') return JSON.stringify(v);
    try {
      return JSON.stringify(v, (_, x) => (typeof x === 'number' ? Math.round(x * 1e6) / 1e6 : x)) ?? String(v);
    } catch (e) {
      return String(v);
    }
  };
  const deepEqual = (a, b) => {
    if (Object.is(a, b)) return true;
    if (typeof a !== 'object' || typeof b !== 'object' || !a || !b) return false;
    if (Array.isArray(a) !== Array.isArray(b)) return false;
    const ka = Object.keys(a), kb = Object.keys(b);
    return ka.length === kb.length && ka.every((k) => deepEqual(a[k], b[k]));
  };
  class AssertionError extends Error {}
  globalThis.expect = (actual) => {
    const make = (not) => {
      const check = (pass, what) => {
        if (pass === not) throw new AssertionError('expected ' + show(actual) + ' ' + (not ? 'not ' : '') + what);
      };
      const num = () => {
        if (typeof actual !== 'number' || Number.isNaN(actual)) throw new AssertionError('expected a number, got ' + show(actual));
        return actual;
      };
      return {
        toBe: (e) => check(Object.is(actual, e), 'to be ' + show(e)),
        toEqual: (e) => check(deepEqual(actual, e), 'to equal ' + show(e)),
        toBeCloseTo: (e, digits = 2) => check(Math.abs(num() - e) < Math.pow(10, -digits) / 2, 'to be close to ' + show(e) + ' (±' + Math.pow(10, -digits) / 2 + ')'),
        toBeBetween: (lo, hi) => check(num() >= lo && actual <= hi, 'to be between ' + show(lo) + ' and ' + show(hi)),
        toBeGreaterThan: (e) => check(num() > e, 'to be greater than ' + show(e)),
        toBeGreaterThanOrEqual: (e) => check(num() >= e, 'to be at least ' + show(e)),
        toBeLessThan: (e) => check(num() < e, 'to be less than ' + show(e)),
        toBeLessThanOrEqual: (e) => check(num() <= e, 'to be at most ' + show(e)),
        toBeTruthy: () => check(!!actual, 'to be truthy'),
        toBeFalsy: () => check(!actual, 'to be falsy'),
        toBeDefined: () => check(actual !== undefined, 'to be defined'),
        toBeUndefined: () => check(actual === undefined, 'to be undefined'),
        toBeNull: () => check(actual === null, 'to be null'),
        toHaveLength: (n) => check(actual != null && actual.length === n, 'to have length ' + n),
        toContain: (e) => check(typeof actual === 'string' ? actual.includes(String(e)) : Array.isArray(actual) && actual.some((x) => deepEqual(x, e)), 'to contain ' + show(e)),
        toMatch: (re) => check(typeof actual === 'string' && new RegExp(re).test(actual), 'to match ' + String(re)),
        toThrow: (msg) => {
          if (typeof actual !== 'function') throw new AssertionError('expect(fn).toThrow needs a function');
          let err;
          try { actual(); } catch (e) { err = e === undefined ? new Error('thrown') : e; }
          const text = err instanceof Error ? err.message : String(err);
          check(err !== undefined && (msg === undefined || (typeof msg === 'string' ? text.includes(msg) : msg.test(text))), 'to throw');
        },
      };
    };
    return Object.assign(make(false), { not: make(true) });
  };

  const tests = [];
  let prefix = '';
  let inside = false;
  globalThis.test = globalThis.it = (name, fn) => {
    if (typeof fn !== 'function') throw new Error('test(' + show(name) + ', fn): the second argument must be a function');
    tests.push({ name: prefix + String(name), fn });
  };
  globalThis.describe = (name, fn) => {
    const was = prefix;
    prefix += String(name) + ' › ';
    try { fn(); } finally { prefix = was; }
  };
  globalThis.build = (file, params) => {
    if (!inside) throw new Error('build() can only be used inside test()');
    return JSON.parse(__build(file === undefined ? null : String(file), params === undefined || params === null ? '' : JSON.stringify(params)));
  };
  globalThis.__tests = () => JSON.stringify(tests.map((t) => t.name));
  globalThis.__run = (i) => {
    inside = true;
    try {
      const r = tests[i].fn();
      if (r && typeof r.then === 'function') throw new Error('async tests are not supported: build() is synchronous, drop await/async');
      return JSON.stringify({ ok: true });
    } catch (e) {
      const msg = e instanceof Error ? e.message : typeof e === 'string' ? e : show(e);
      return JSON.stringify({ ok: false, error: msg, stack: String((e && e.stack) || '') });
    } finally {
      inside = false;
    }
  };
})();
"#;

/// What the tests of one run share: the project, the builds made so far, and the log.
struct Session {
    files: Vec<SourceFile>,
    cache: RefCell<HashMap<String, String>>,
    logs: RefCell<Vec<String>>,
}

impl Session {
    fn target(&self, subject: &str, asked: Option<&str>) -> Result<String, String> {
        let models = model_files(&self.files);
        let names = || {
            models
                .iter()
                .map(|m| m.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let target = match asked {
            Some(n) => n.to_string(),
            None if models.iter().any(|m| m.name == subject) => subject.to_string(),
            None if models.len() == 1 => models[0].name.clone(),
            None => {
                return Err(format!(
                    "build(): {subject} does not exist or has no code; name the file: build('{}')",
                    models.first().map_or("ring.scad", |m| m.name.as_str())
                ));
            }
        };
        if target != "*" && !models.iter().any(|m| m.name == target) {
            return Err(format!(
                "build({target:?}): no model file with code of that name (have: {})",
                names()
            ));
        }
        Ok(target)
    }

    /// The measurements of `target` (or of the whole model for `*`), as JSON.
    fn build(&self, subject: &str, asked: Option<String>, params: &str) -> Result<String, String> {
        let target = self.target(subject, asked.as_deref())?;
        let overrides: Map<String, Value> = if params.is_empty() {
            Map::new()
        } else {
            match serde_json::from_str(params) {
                Ok(Value::Object(m)) => m,
                _ => {
                    return Err(
                        "build(file, params): params is an object like { ring_size: 17 }".into(),
                    );
                }
            }
        };
        let key = format!("{target}\0{}", Value::Object(overrides.clone()));
        if let Some(hit) = self.cache.borrow().get(&key) {
            return Ok(hit.clone());
        }
        let render_files: Vec<SourceFile> = if target == "*" {
            if !overrides.is_empty() {
                return Err("build('*', params): params need one file; name it".into());
            }
            model_files(&self.files).into_iter().cloned().collect()
        } else {
            let f = self
                .files
                .iter()
                .find(|f| f.name == target)
                .expect("checked");
            vec![SourceFile {
                name: f.name.clone(),
                text: with_params(&f.name, &f.text, &overrides)?,
            }]
        };
        let rendered = render::render_plain_files(render_files).map_err(|e| {
            let at = e.file.as_deref().unwrap_or(&target);
            format!(
                "{at} did not build{}: {}",
                e.line.map_or(String::new(), |l| format!(" (line {l})")),
                e.message
            )
        })?;
        {
            let mut logs = self.logs.borrow_mut();
            logs.extend(rendered.echoes.iter().cloned());
            logs.extend(
                rendered
                    .diagnostics
                    .iter()
                    .map(|d| format!("warning: {}", d.message)),
            );
        }
        if rendered.mesh.is_empty() {
            return Err(format!("{target} made no geometry"));
        }
        let text = measure(
            if target == "*" { "model" } else { &target },
            &rendered.mesh,
            &rendered.parts,
        )
        .to_string();
        self.cache.borrow_mut().insert(key, text.clone());
        Ok(text)
    }
}

/// Runs the file's script and hands the page of its registered tests to `each`.
fn with_js<T>(
    file: &SourceFile,
    session: &Rc<Session>,
    limits: &Limits,
    finish: impl for<'js> FnOnce(&Ctx<'js>, Vec<String>) -> Result<T, String>,
) -> Result<(T, Vec<String>), render::RenderFailure> {
    let subject = test_subject(&file.name).unwrap_or_default();
    let s = session.clone();
    js::run_with(
        limits,
        &file.text,
        PRELUDE,
        move |ctx| {
            let f = Function::new(
                ctx.clone(),
                move |c: Ctx<'_>,
                      file: Option<String>,
                      params: String|
                      -> rquickjs::Result<String> {
                    s.build(&subject, file, &params).map_err(|e| throw(&c, e))
                },
            )?
            .with_name("__build")?;
            ctx.globals().set("__build", f)
        },
        move |ctx, _| {
            let names: String = ctx
                .globals()
                .get::<_, Function>("__tests")
                .map_err(|e| e.to_string())?
                .call(())
                .map_err(|e| e.to_string())?;
            let names: Vec<String> = serde_json::from_str(&names).map_err(|e| e.to_string())?;
            finish(ctx, names)
        },
    )
}

/// The tests each test file has, without running them (an unreadable file reports its error).
pub fn list_tests(files: &[SourceFile]) -> Vec<TestListing> {
    let files = files.to_vec();
    on_big_stack(move || {
        let session = Rc::new(Session {
            files: files.clone(),
            cache: RefCell::default(),
            logs: RefCell::default(),
        });
        test_files(&files)
            .into_iter()
            .map(|f| {
                if is_python(&f.name) {
                    return TestListing {
                        file: f.name.clone(),
                        names: Vec::new(),
                        error: Some(PYTHON_NOTE.into()),
                        line: None,
                    };
                }
                if is_scad(&f.name) {
                    return TestListing {
                        file: f.name.clone(),
                        names: vec![SCAD_TEST.into()],
                        error: None,
                        line: None,
                    };
                }
                match with_js(
                    f,
                    &session,
                    &Limits {
                        max_time: Duration::from_secs(10),
                        stop: None,
                    },
                    |_, names| Ok(names),
                ) {
                    Ok((names, _)) => TestListing {
                        file: f.name.clone(),
                        names,
                        error: None,
                        line: None,
                    },
                    Err(e) => TestListing {
                        file: f.name.clone(),
                        names: Vec::new(),
                        error: Some(e.message),
                        line: e.line,
                    },
                }
            })
            .collect()
    })
    .unwrap_or_default()
}

fn on_big_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    std::thread::Builder::new()
        .stack_size(render::STACK_BYTES)
        .spawn(f)
        .ok()?
        .join()
        .ok()
}

// ---- OpenSCAD tests ----

/// `include`/`use` reach the project's own OpenSCAD files first, then the bundled libraries.
struct ProjectResolver<'a> {
    files: &'a [SourceFile],
}

impl openrscad_eval::FileResolver for ProjectResolver<'_> {
    fn load(&self, path: &str, from_dir: &str) -> Option<openrscad_eval::LoadedFile> {
        let wanted = path.trim_start_matches("./");
        if let Some(f) = self
            .files
            .iter()
            .find(|f| f.name == wanted && is_scad(&f.name) && !is_test_file(&f.name))
        {
            return Some(openrscad_eval::LoadedFile {
                key: f.name.clone(),
                source: f.text.clone(),
                dir: ".".into(),
            });
        }
        crate::scadlib::LibResolver.load(path, from_dir)
    }
    fn load_bytes(&self, path: &str, from_dir: &str) -> Option<Vec<u8>> {
        crate::scadlib::LibResolver.load_bytes(path, from_dir)
    }
}

fn run_scad(file: &SourceFile, files: &[SourceFile], logs: &mut Vec<String>) -> TestResult {
    let started = Instant::now();
    let done = |error: Option<String>, line: Option<usize>| TestResult {
        file: file.name.clone(),
        name: SCAD_TEST.into(),
        ok: error.is_none(),
        error,
        line,
        ms: started.elapsed().as_millis() as u64,
    };
    let program = match openrscad_syntax::parse(&file.text) {
        Ok(p) => p,
        Err(e) => {
            let (line, _) = render::line_col(&file.text, e.span.start);
            return done(Some(e.message), Some(line));
        }
    };
    match openrscad_eval::eval_program_with_budget(
        &program,
        &ProjectResolver { files },
        ".",
        SCAD_BUDGET,
    ) {
        Ok(out) => {
            logs.extend(out.echoes.iter().map(|l| format!("{}: {l}", file.name)));
            if out.asserts_run == 0 {
                done(
                    Some(
                        "the file runs no assert(): write assert(condition, \"message\"); lines"
                            .into(),
                    ),
                    None,
                )
            } else {
                done(None, None)
            }
        }
        Err(e) => {
            let line = e
                .span
                .as_ref()
                .map(|r| render::line_col(&file.text, r.start).0);
            done(Some(e.message), line)
        }
    }
}

// ---- running ----

fn failure(file: &str, name: &str, error: String, line: Option<usize>, ms: u64) -> TestResult {
    TestResult {
        file: file.into(),
        name: name.into(),
        ok: false,
        error: Some(error),
        line,
        ms,
    }
}

/// Runs the tests `filter` picks. `stop` ends the run early (the test in progress fails with `stopped`);
/// so does `timeout`. A build already under way finishes first.
pub fn run_tests(
    files: &[SourceFile],
    filter: &TestFilter,
    stop: &Arc<AtomicBool>,
    timeout: Duration,
) -> TestReport {
    let (files, filter, stop) = (files.to_vec(), filter.clone(), stop.clone());
    on_big_stack(move || run_now(&files, &filter, &stop, timeout)).unwrap_or_else(|| TestReport {
        cut_short: Some("the test runner crashed".into()),
        ..TestReport::default()
    })
}

fn run_now(
    files: &[SourceFile],
    filter: &TestFilter,
    stop: &Arc<AtomicBool>,
    timeout: Duration,
) -> TestReport {
    let t0 = Instant::now();
    let session = Rc::new(Session {
        files: files.to_vec(),
        cache: RefCell::default(),
        logs: RefCell::default(),
    });
    let mut results: Vec<TestResult> = Vec::new();
    let mut logs: Vec<String> = Vec::new();
    let mut cut: Option<String> = None;
    let over = |cut: &mut Option<String>| {
        if stop.load(Ordering::Relaxed) {
            *cut = Some("stopped".into());
        } else if t0.elapsed() > timeout {
            *cut = Some(format!("the tests ran longer than {} s", timeout.as_secs()));
        }
        cut.is_some()
    };
    for tf in test_files(files)
        .into_iter()
        .filter(|f| filter.file.as_ref().is_none_or(|n| *n == f.name))
    {
        if over(&mut cut) {
            break;
        }
        if is_scad(&tf.name) {
            if filter.name.as_ref().is_none_or(|n| n == SCAD_TEST) {
                results.push(run_scad(tf, files, &mut logs));
            }
            continue;
        }
        if is_python(&tf.name) {
            results.push(failure(&tf.name, "(file)", PYTHON_NOTE.into(), None, 0));
            continue;
        }
        let limits = Limits {
            max_time: timeout
                .saturating_sub(t0.elapsed())
                .max(Duration::from_secs(1)),
            stop: Some(stop.clone()),
        };
        let wanted = filter.name.clone();
        let file_name = tf.name.clone();
        let outcome = with_js(tf, &session, &limits, move |ctx, names| {
            let run: Function = ctx.globals().get("__run").map_err(|e| e.to_string())?;
            let mut done: Vec<TestResult> = Vec::new();
            let mut interrupted = false;
            let picked: Vec<usize> = (0..names.len())
                .filter(|&i| wanted.as_ref().is_none_or(|w| *w == names[i]))
                .collect();
            if picked.is_empty() && wanted.is_none() {
                done.push(failure(
                    &file_name,
                    "(file)",
                    "the file registers no tests: use test(name, () => { ... })".into(),
                    None,
                    0,
                ));
            }
            for i in picked {
                let started = Instant::now();
                let ms = |s: Instant| s.elapsed().as_millis() as u64;
                match run.call::<_, String>((i as i32,)) {
                    Ok(text) => {
                        let v: Value = serde_json::from_str(&text).unwrap_or_default();
                        if v["ok"].as_bool() == Some(true) {
                            done.push(TestResult {
                                file: file_name.clone(),
                                name: names[i].clone(),
                                ok: true,
                                error: None,
                                line: None,
                                ms: ms(started),
                            });
                        } else {
                            let line = v["stack"]
                                .as_str()
                                .and_then(script_position)
                                .map(|(l, _)| l);
                            let error = v["error"].as_str().unwrap_or("failed").to_string();
                            done.push(failure(&file_name, &names[i], error, line, ms(started)));
                        }
                    }
                    Err(e) => {
                        done.push(failure(
                            &file_name,
                            &names[i],
                            format!("interrupted: {e}"),
                            None,
                            ms(started),
                        ));
                        interrupted = true;
                        break;
                    }
                }
            }
            Ok((done, interrupted))
        });
        logs.extend(
            session
                .logs
                .borrow_mut()
                .drain(..)
                .map(|l| format!("{}: {l}", tf.name)),
        );
        match outcome {
            Ok(((done, interrupted), echoes)) => {
                logs.extend(echoes.into_iter().map(|l| format!("{}: {l}", tf.name)));
                results.extend(done);
                if interrupted {
                    over(&mut cut);
                    if cut.is_none() {
                        cut = Some("the tests were interrupted".into());
                    }
                    if let Some(last) = results.last_mut() {
                        last.error = cut.clone();
                    }
                    break;
                }
            }
            Err(e) => {
                if e.message == "stopped" || stop.load(Ordering::Relaxed) {
                    cut = Some("stopped".into());
                    break;
                }
                results.push(failure(&tf.name, "(file)", e.message, e.line, 0));
            }
        }
    }
    TestReport {
        tests: results,
        logs,
        ms: t0.elapsed().as_millis() as u64,
        cut_short: cut,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, text: &str) -> SourceFile {
        SourceFile {
            name: name.into(),
            text: text.into(),
        }
    }

    fn run(files: &[SourceFile], filter: TestFilter) -> TestReport {
        run_tests(
            files,
            &filter,
            &Arc::new(AtomicBool::new(false)),
            DEFAULT_TIMEOUT,
        )
    }

    const RING: &str = "const radius = 5;   // [1:0.5:10]\nconst height = 2;\nconst solid = true;\nreturn Manifold.cylinder(height, radius, radius, 64);\n";

    #[test]
    fn overrides_change_only_the_named_lines() {
        let o = |v: Value| v.as_object().unwrap().clone();
        let out = with_params(
            "a.manifold.js",
            RING,
            &o(json!({ "radius": 7.5, "solid": false })),
        )
        .unwrap();
        assert!(
            out.contains("const radius = 7.5;   // [1:0.5:10]")
                && out.contains("const solid = false;"),
            "{out}"
        );
        assert!(out.contains("const height = 2;"));
        let scad = with_params(
            "a.scad",
            "w = 3; // [1:9]\n/* h = 1; */\n",
            &o(json!({ "w": 4 })),
        )
        .unwrap();
        assert_eq!(scad, "w = 4; // [1:9]\n/* h = 1; */\n");
        let py = with_params(
            "a.freecad.py",
            "n = 3\nok = True\n",
            &o(json!({ "n": 4, "ok": false })),
        )
        .unwrap();
        assert_eq!(py, "n = 4\nok = False\n");
        let e = with_params("a.scad", "w = 3;\n", &o(json!({ "h": 1 }))).unwrap_err();
        assert!(
            e.contains("no parameter \"h\"") && e.contains("it has: w"),
            "{e}"
        );
        assert!(
            with_params("a.scad", "w = 3;\n", &o(json!({ "w": true })))
                .unwrap_err()
                .contains("is a number")
        );
    }

    #[test]
    fn a_passing_and_a_failing_test() {
        let files = [
            file("ring.manifold.js", RING),
            file(
                "ring.test.manifold.js",
                "describe('size', () => {\n  test('volume', () => {\n    const m = build();\n    expect(m.volume).toBeCloseTo(Math.PI * 25 * 2, 0);\n    expect(m.watertight).toBe(true);\n    expect(m.shells).toBe(1);\n    expect(m.genus).toBe(0);\n    expect(m.size[2]).toBeCloseTo(2, 3);\n  });\n  it('is taller than it is', () => {\n    expect(build().size[2]).toBeGreaterThan(3);\n  });\n});\n",
            ),
        ];
        let r = run(&files, TestFilter::default());
        assert_eq!(r.tests.len(), 2, "{r:#?}");
        assert!(r.tests[0].ok, "{:?}", r.tests[0]);
        assert_eq!(r.tests[0].name, "size › volume");
        let bad = &r.tests[1];
        assert!(!bad.ok);
        let msg = bad.error.as_deref().unwrap();
        assert!(msg.contains("greater than 3") && msg.contains('2'), "{msg}");
        assert_eq!(bad.line, Some(11), "{bad:?}");
        let one = run(
            &files,
            TestFilter {
                file: None,
                name: Some("size › volume".into()),
            },
        );
        assert_eq!(one.tests.len(), 1);
        assert!(one.tests[0].ok);
    }

    #[test]
    fn a_sculta_part_is_built_and_its_scalars_are_parameters() {
        let files = [
            file("plate.sculta", "w = 10  # [5:1:40]\np = box(w, 10, 2)\n"),
            file(
                "plate.test.sculta",
                "test('volume', () => {\n  expect(build().volume).toBeCloseTo(200, 0);\n  expect(build('plate.sculta', { w: 20 }).volume).toBeCloseTo(400, 0);\n  expect(build().watertight).toBe(true);\n});\n",
            ),
        ];
        let r = run(&files, TestFilter::default());
        assert_eq!(r.tests.len(), 1, "{r:#?}");
        assert!(r.tests[0].ok, "{:?}", r.tests[0]);
    }

    #[test]
    fn parameters_sweep_and_builds_are_cached() {
        let files = [
            file("ring.manifold.js", RING),
            file(
                "ring.test.manifold.js",
                "test('the volume follows the radius', () => {\n  const v = [2, 4, 8].map((radius) => build('ring.manifold.js', { radius }).volume);\n  expect(v[1]).toBeCloseTo(v[0] * 4, -1);\n  expect(v[2]).toBeGreaterThan(v[1]);\n  expect(build({}).name).toBe('x');\n});\ntest('an unknown parameter', () => {\n  expect(() => build('ring.manifold.js', { nope: 1 })).toThrow('no parameter');\n});\ntest('whole model', () => {\n  expect(build('*').parts).toHaveLength(1);\n  console.log('built');\n});\n",
            ),
        ];
        let r = run(&files, TestFilter::default());
        assert!(!r.tests[0].ok, "{r:#?}");
        // build({}) names a file that is an object: the error says what is wrong
        assert!(
            r.tests[0]
                .error
                .as_deref()
                .unwrap()
                .contains("no model file"),
            "{:?}",
            r.tests[0]
        );
        assert!(r.tests[1].ok, "{:?}", r.tests[1]);
        assert!(r.tests[2].ok, "{:?}", r.tests[2]);
        assert!(r.logs.iter().any(|l| l.ends_with("built")), "{:?}", r.logs);
        let s = Session {
            files: files.to_vec(),
            cache: RefCell::default(),
            logs: RefCell::default(),
        };
        let a = s.build("ring.manifold.js", None, "").unwrap();
        assert_eq!(a, s.build("ring.manifold.js", None, "").unwrap());
        assert_eq!(s.cache.borrow().len(), 1);
    }

    #[test]
    fn broken_test_files_report_where() {
        let files = [
            file("ring.manifold.js", RING),
            file(
                "ring.test.manifold.js",
                "test('a', () => {});\nthrow new Error('boom');\n",
            ),
            file("empty.test.manifold.js", "// nothing"),
            file("lost.test.manifold.js", "test('x', () => build());"),
        ];
        let r = run(&files, TestFilter::default());
        let by = |f: &str| r.tests.iter().find(|t| t.file == f).unwrap();
        assert_eq!(
            (
                by("ring.test.manifold.js").name.as_str(),
                by("ring.test.manifold.js").line
            ),
            ("(file)", Some(2))
        );
        assert!(
            by("empty.test.manifold.js")
                .error
                .as_deref()
                .unwrap()
                .contains("registers no tests")
        );
        // no lost.manifold.js, but one model file: it is the default subject
        assert!(by("lost.test.manifold.js").ok);
        let l = list_tests(&files);
        assert_eq!(l[0].error.as_deref(), Some("boom"));
        assert_eq!(l[2].names, ["x"]);
    }

    #[test]
    fn scad_asserts_are_the_test() {
        let files = [
            file(
                "band.scad",
                "width = 4;\nassert(width > 0);\ncube(width);\n",
            ),
            file(
                "band.test.scad",
                "include <band.scad>\nassert(width == 4, \"width\");\n",
            ),
            file(
                "bad.test.scad",
                "include <band.scad>\nassert(width == 5, \"the width is 4\");\n",
            ),
            file("none.test.scad", "x = 1;\n"),
        ];
        let r = run(&files, TestFilter::default());
        assert!(r.tests[0].ok, "{:?}", r.tests[0]);
        assert!(
            !r.tests[1].ok
                && r.tests[1]
                    .error
                    .as_deref()
                    .unwrap()
                    .contains("the width is 4"),
            "{:?}",
            r.tests[1]
        );
        assert!(r.tests[2].error.as_deref().unwrap().contains("no assert()"));
        assert_eq!(
            run(
                &files,
                TestFilter {
                    file: Some("band.test.scad".into()),
                    name: None
                }
            )
            .tests
            .len(),
            1
        );
        assert_eq!(list_tests(&files)[0].names, [SCAD_TEST]);
    }

    #[test]
    fn stopping_ends_the_run() {
        let files = [
            file("ring.manifold.js", RING),
            file(
                "ring.test.manifold.js",
                "test('spin', () => { for (;;) {} });\ntest('after', () => {});\n",
            ),
        ];
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let flipper = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            s.store(true, Ordering::Relaxed);
        });
        let r = run_tests(&files, &TestFilter::default(), &stop, DEFAULT_TIMEOUT);
        flipper.join().unwrap();
        assert_eq!(r.cut_short.as_deref(), Some("stopped"));
        assert_eq!(r.tests.len(), 1);
        assert!(!r.tests[0].ok);
        let r = run_tests(
            &files,
            &TestFilter::default(),
            &Arc::new(AtomicBool::new(false)),
            Duration::from_millis(1),
        );
        assert!(
            r.cut_short.as_deref().unwrap_or("").contains("ran longer")
                || r.tests.iter().any(|t| !t.ok),
            "{r:#?}"
        );
    }

    #[test]
    fn test_files_make_no_part() {
        let a = [
            file("ring.manifold.js", RING),
            file("ring.test.manifold.js", "test('a', () => {});"),
        ];
        let r = render::render_plain_files(a.to_vec()).unwrap();
        assert!(r.parts.is_empty(), "the test file is not a part");
        let only = [file("ring.test.manifold.js", "return Manifold.cube(1);")];
        assert!(
            render::render_plain_files(only.to_vec())
                .unwrap()
                .mesh
                .is_empty()
        );
    }
}
