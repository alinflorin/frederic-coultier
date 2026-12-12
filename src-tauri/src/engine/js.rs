//! The JavaScript host shared by the script engines (`.manifold.js`, `.occt.js`, ...).
//!
//! A script is a function body evaluated in QuickJS: it `return`s the solid (or an array of solids) it
//! made. Each engine installs its native functions and a JS prelude that builds the API the scripts see.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rquickjs::context::EvalOptions;
use rquickjs::{CatchResultExt, Ctx, Function, Value};

use crate::render::RenderFailure;

/// Longest a script may run.
const MAX_TIME: Duration = Duration::from_secs(120);

/// How long a script may run and what can cut it short.
pub struct Limits {
    pub max_time: Duration,
    /// Set from another thread to stop the script at its next step.
    pub stop: Option<Arc<AtomicBool>>,
}

impl Default for Limits {
    fn default() -> Self {
        Self { max_time: MAX_TIME, stop: None }
    }
}
/// Memory a script may use.
const MAX_MEMORY: usize = 1536 * 1024 * 1024;
/// JS stack, in bytes.
const MAX_STACK: usize = 8 * 1024 * 1024;

/// A native function that fails turns into a JS exception with this message.
pub fn throw<'js>(ctx: &Ctx<'js>, message: impl AsRef<str>) -> rquickjs::Error {
    rquickjs::Exception::throw_message(ctx, message.as_ref())
}

/// Number of lines the wrapper adds before the user's first line (none: it starts on the same line).
fn eval_options(name: &str) -> EvalOptions {
    let mut o = EvalOptions::default();
    o.global = true;
    o.strict = false;
    o.promise = false;
    o.filename = Some(name.to_owned());
    o
}

/// `(line, column)` of the first stack frame in the user's script, if any.
pub(crate) fn script_position(stack: &str) -> Option<(usize, Option<usize>)> {
    for frame in stack.lines() {
        if let Some(at) = frame.find("script:") {
            let rest = &frame[at + "script:".len()..];
            let mut parts = rest.trim_end_matches(')').split(':');
            let line = parts.next()?.trim().parse().ok()?;
            let col = parts.next().and_then(|c| c.trim().parse().ok());
            return Some((line, col));
        }
    }
    None
}

/// Runs `source` as the body of a function. `install` defines the native functions, `prelude` the JS API
/// on top of them, and `finish` turns the script's return value into the engine's result. `console.log`
/// output comes back as echoes.
pub fn run<T>(
    source: &str,
    prelude: &str,
    install: impl for<'js> FnOnce(&Ctx<'js>) -> rquickjs::Result<()>,
    finish: impl for<'js> FnOnce(&Ctx<'js>, Value<'js>) -> Result<T, String>,
) -> Result<(T, Vec<String>), RenderFailure> {
    run_with(&Limits::default(), source, prelude, install, finish)
}

/// [`run`] with its own time limit and a stop switch.
pub fn run_with<T>(
    limits: &Limits,
    source: &str,
    prelude: &str,
    install: impl for<'js> FnOnce(&Ctx<'js>) -> rquickjs::Result<()>,
    finish: impl for<'js> FnOnce(&Ctx<'js>, Value<'js>) -> Result<T, String>,
) -> Result<(T, Vec<String>), RenderFailure> {
    let rt = rquickjs::Runtime::new().map_err(|e| RenderFailure::new(format!("script engine: {e}")))?;
    rt.set_memory_limit(MAX_MEMORY);
    rt.set_max_stack_size(MAX_STACK);
    let started = Instant::now();
    let (max_time, stop) = (limits.max_time, limits.stop.clone());
    rt.set_interrupt_handler(Some(Box::new(move || {
        started.elapsed() > max_time || stop.as_ref().is_some_and(|s| s.load(Ordering::Relaxed))
    })));
    let stopped = limits.stop.clone();
    let cx = rquickjs::Context::full(&rt).map_err(|e| RenderFailure::new(format!("script engine: {e}")))?;
    let echoes: Rc<RefCell<Vec<String>>> = Rc::default();

    let result = cx.with(|ctx| -> Result<T, RenderFailure> {
        let fail = |ctx: &Ctx<'_>, e: rquickjs::CaughtError<'_>| -> RenderFailure {
            let _ = ctx;
            match e {
                rquickjs::CaughtError::Exception(ex) => {
                    let message = ex.message().unwrap_or_else(|| "script error".into());
                    let pos = ex.stack().as_deref().and_then(script_position);
                    let mut f = RenderFailure::new(message);
                    if let Some((line, col)) = pos {
                        f.line = Some(line);
                        f.column = col;
                    }
                    f
                }
                rquickjs::CaughtError::Value(v) => RenderFailure::new(format!("script threw {v:?}")),
                rquickjs::CaughtError::Error(e) => {
                    let m = e.to_string();
                    if m.contains("interrupted") {
                        if stopped.as_ref().is_some_and(|s| s.load(Ordering::Relaxed)) {
                            RenderFailure::new("stopped".into())
                        } else {
                            RenderFailure::new(format!("the script ran longer than {} s", max_time.as_secs().max(1)))
                        }
                    } else {
                        RenderFailure::new(m)
                    }
                }
            }
        };

        {
            let echoes = echoes.clone();
            let log = Function::new(ctx.clone(), move |s: String| echoes.borrow_mut().push(s))
                .catch(&ctx)
                .map_err(|e| fail(&ctx, e))?;
            ctx.globals().set("__log", log).catch(&ctx).map_err(|e| fail(&ctx, e))?;
        }
        install(&ctx).catch(&ctx).map_err(|e| fail(&ctx, e))?;
        ctx.eval_with_options::<(), _>(COMMON_PRELUDE, eval_options("prelude"))
            .catch(&ctx)
            .map_err(|e| fail(&ctx, e))?;
        ctx.eval_with_options::<(), _>(prelude, eval_options("prelude"))
            .catch(&ctx)
            .map_err(|e| fail(&ctx, e))?;
        // the wrapper starts on the script's first line, so line numbers are the user's
        let wrapped = format!("(function(){{{source}\n}})()");
        let value: Value<'_> = ctx
            .eval_with_options(wrapped, eval_options("script"))
            .catch(&ctx)
            .map_err(|e| fail(&ctx, e))?;
        finish(&ctx, value).map_err(|m| {
            let mut f = RenderFailure::new(m);
            if let Some(exc) = ctx.catch().as_exception()
                && let Some((l, c)) = exc.stack().as_deref().and_then(script_position) {
                    f.line = Some(l);
                    f.column = c;
                }
            f
        })
    });
    let out = result?;
    let echoes = echoes.borrow().clone();
    Ok((out, echoes))
}

/// `console` and the vector helpers every engine's prelude can count on.
const COMMON_PRELUDE: &str = r#"
globalThis.console = {
  log: (...a) => __log(a.map((x) => (typeof x === 'string' ? x : JSON.stringify(x))).join(' ')),
};
console.info = console.warn = console.error = console.log;
globalThis.__vec3 = (v, name, dflt) => {
  if (v === undefined || v === null) {
    if (dflt) return dflt;
    throw new Error(name + ': a vector [x, y, z] is required');
  }
  if (typeof v === 'number') return [v, v, v];
  if (!Array.isArray(v) || v.length < 2 || v.some((n) => typeof n !== 'number' || !isFinite(n))) {
    throw new Error(name + ': expected [x, y, z] of finite numbers');
  }
  return [v[0], v[1], v.length > 2 ? v[2] : 0];
};
globalThis.__vec2 = (v, name) => {
  if (typeof v === 'number') return [v, v];
  if (!Array.isArray(v) || v.length < 2 || v.some((n) => typeof n !== 'number' || !isFinite(n))) {
    throw new Error(name + ': expected [x, y] of finite numbers');
  }
  return [v[0], v[1]];
};
globalThis.__num = (v, name, dflt) => {
  if (v === undefined || v === null) {
    if (dflt !== undefined) return dflt;
    throw new Error(name + ': a number is required');
  }
  if (typeof v !== 'number' || !isFinite(v)) throw new Error(name + ': expected a finite number');
  return v;
};
"#;
