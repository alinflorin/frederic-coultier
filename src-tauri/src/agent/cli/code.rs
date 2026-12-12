//! Code mode: the agent's one tool runs JavaScript (the body of an async function, top-level
//! `await` works) that drives the `fc` commands, so loops, branches and filtering happen here
//! instead of one model round trip per command.
//!
//! The script runs in QuickJS with no file, network or timer access and a memory limit. The only
//! way out is `fc(...)`, which runs a command through the [`Cli`]. [`run_code`] is a plain async
//! function, so the MCP tool and any other caller (a chat loop, tests) share it.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rquickjs::{CatchResultExt, Ctx, Function, Value};
use serde_json::{Value as Json, json};

use super::{Cli, Out, Run};
use crate::engine::js::{script_position, throw};

/// Computing between two commands may not last longer than this (a loop that never ends).
pub const IDLE: Duration = Duration::from_secs(60);
/// Longest text returned to the agent.
pub const MAX_OUTPUT: usize = 60_000;
/// Memory the script may use.
const MAX_MEMORY: usize = 256 * 1024 * 1024;
const MAX_STACK: usize = 4 * 1024 * 1024;

/// The JS side: `fc`, `print`, `console` and the file tools with Claude Code's Edit rules.
const PRELUDE: &str = r#"
(() => {
  const show = (v) => {
    if (typeof v === 'string') return v;
    if (v === undefined) return 'undefined';
    try { return JSON.stringify(v, null, 2) ?? String(v); } catch { return String(v); }
  };
  const q = (v) => '"' + String(v).replace(/\\/g, '\\\\').replace(/"/g, '\\"').replace(/\n/g, '\\n').replace(/\t/g, '\\t') + '"';
  const print = (...a) => __print(a.map(show).join(' '));
  const call = (cmd, o) => {
    o = o || {};
    return JSON.parse(__fc(String(cmd), o.stdin === undefined || o.stdin === null ? null : String(o.stdin), o.images !== false));
  };
  const fc = async (cmd, o) => {
    const r = call(cmd, o);
    if (!r.ok) throw new Error(r.text);
    return r.text;
  };
  fc.safe = async (cmd, o) => call(cmd, o);
  fc.q = q;
  const fileArg = (f) => (f === undefined || f === null || f === '' ? ' ' : ' --file ' + q(f) + ' ');
  fc.read = async (file, o) => {
    o = o || {};
    let range = '';
    if (o.offset || o.limit) {
      const a = o.offset || 1;
      range = a + ':' + (o.limit ? a + o.limit - 1 : '');
    }
    return fc(('src cat' + fileArg(file) + range).trim());
  };
  const file = (r) => {
    const v = JSON.parse(r);
    if (!v.ok) throw new Error(v.text);
    return v.text;
  };
  const name = (f) => (f === undefined || f === null || f === '' ? null : String(f));
  fc.edit = async (f, oldText, newText, o) => {
    o = o || {};
    return file(__edit(name(f), String(oldText), String(newText), !!o.all, o.wait !== false));
  };
  fc.write = async (f, content, o) => {
    o = o || {};
    return file(__write(name(f), String(content), o.wait !== false));
  };
  globalThis.fc = fc;
  globalThis.print = print;
  globalThis.console = { log: print, info: print, warn: print, error: print };
  globalThis.__main = async (f) => {
    try {
      const v = await f();
      return JSON.stringify({ ok: true, value: v === undefined ? null : show(v) });
    } catch (e) {
      const isErr = e instanceof Error;
      const message = isErr ? (e.name === 'Error' ? e.message : e.name + ': ' + e.message) : show(e);
      return JSON.stringify({ ok: false, message, stack: isErr ? String(e.stack || '') : '' });
    }
  };
})();
"#;

/// State the native functions share (all on the script's thread).
struct Host {
    lines: Vec<String>,
    size: usize,
    images: Vec<(String, String)>,
}

impl Host {
    fn print(&mut self, text: String) {
        // keep a bit more than is returned, so a runaway print loop cannot eat the memory
        if self.size < MAX_OUTPUT * 2 {
            self.size += text.len() + 1;
            self.lines.push(text);
        }
    }
}

fn clip(text: String) -> String {
    if text.chars().count() <= MAX_OUTPUT {
        return text;
    }
    let cut: String = text.chars().take(MAX_OUTPUT).collect();
    format!("{cut}\n… [output cut at {MAX_OUTPUT} characters; print less]")
}

fn stopped(text: &str) -> Run {
    Run {
        out: Out {
            text: text.to_string(),
            images: Vec::new(),
        },
        error: Some(text.to_string()),
    }
}

/// Runs `script` against `cli`. `cancel` stops it (also while a command runs). The text is what
/// the script printed plus its return value; pictures of the commands come back in order.
pub async fn run_code(cli: &Cli, script: &str, cancel: Arc<AtomicBool>) -> Run {
    if cancel.load(Ordering::Relaxed) {
        return stopped("stopped");
    }
    let (cli, script) = (cli.clone(), script.to_string());
    let handle = tokio::runtime::Handle::current();
    match tokio::task::spawn_blocking(move || sandbox(cli, &script, cancel, handle)).await {
        Ok(run) => run,
        Err(e) => stopped(&format!("the code sandbox failed: {e}")),
    }
}

async fn cancelled(flag: &AtomicBool) {
    while !flag.load(Ordering::Relaxed) {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn sandbox(cli: Cli, script: &str, cancel: Arc<AtomicBool>, handle: tokio::runtime::Handle) -> Run {
    let fail = |m: String| stopped(&m);
    let Ok(rt) = rquickjs::Runtime::new() else {
        return fail("could not start the script engine".into());
    };
    rt.set_memory_limit(MAX_MEMORY);
    rt.set_max_stack_size(MAX_STACK);
    let started = Instant::now();
    // milliseconds since `started` at which the script last did something with the outside world
    let active = Arc::new(AtomicU64::new(0));
    let idled = Arc::new(AtomicBool::new(false));
    {
        let (cancel, active, idled) = (cancel.clone(), active.clone(), idled.clone());
        rt.set_interrupt_handler(Some(Box::new(move || {
            if cancel.load(Ordering::Relaxed) {
                return true;
            }
            let idle = (started.elapsed().as_millis() as u64)
                .saturating_sub(active.load(Ordering::Relaxed));
            if idle > IDLE.as_millis() as u64 {
                idled.store(true, Ordering::Relaxed);
                return true;
            }
            false
        })));
    }
    let Ok(cx) = rquickjs::Context::full(&rt) else {
        return fail("could not start the script engine".into());
    };
    let host = Rc::new(RefCell::new(Host {
        lines: Vec::new(),
        size: 0,
        images: Vec::new(),
    }));

    let outcome: Result<Json, String> = cx.with(|ctx| {
        let setup = |ctx: &Ctx<'_>| -> rquickjs::Result<()> {
            let h = host.clone();
            ctx.globals().set(
                "__print",
                Function::new(ctx.clone(), move |s: String| h.borrow_mut().print(s))?,
            )?;
            let (h, cli2, cancel2, active2, handle2) =
                (host.clone(), cli.clone(), cancel.clone(), active.clone(), handle.clone());
            ctx.globals().set(
                "__fc",
                Function::new(
                    ctx.clone(),
                    move |c: Ctx<'_>, command: String, stdin: Option<String>, images: bool| -> rquickjs::Result<String> {
                        if cancel2.load(Ordering::Relaxed) {
                            return Err(throw(&c, "stopped"));
                        }
                        let run = handle2.block_on(async {
                            tokio::select! {
                                r = cli2.run_stdin(&command, stdin) => Some(r),
                                () = cancelled(&cancel2) => None,
                            }
                        });
                        active2.store(started.elapsed().as_millis() as u64, Ordering::Relaxed);
                        let Some(run) = run else {
                            return Err(throw(&c, "stopped"));
                        };
                        if images {
                            h.borrow_mut().images.extend(run.out.images);
                        }
                        Ok(json!({ "ok": run.error.is_none(), "text": run.out.text }).to_string())
                    },
                )?,
            )?;
            let (cli4, cancel4, active4, handle4) = (cli.clone(), cancel.clone(), active.clone(), handle.clone());
            ctx.globals().set(
                "__edit",
                Function::new(
                    ctx.clone(),
                    move |c: Ctx<'_>, file: Option<String>, old: String, new: String, all: bool, wait: bool| -> rquickjs::Result<String> {
                        let run = handle4.block_on(async {
                            tokio::select! {
                                r = cli4.edit_file(file.as_deref(), &old, &new, all, wait) => Some(r),
                                () = cancelled(&cancel4) => None,
                            }
                        });
                        active4.store(started.elapsed().as_millis() as u64, Ordering::Relaxed);
                        let run = run.ok_or_else(|| throw(&c, "stopped"))?;
                        Ok(json!({ "ok": run.error.is_none(), "text": run.out.text }).to_string())
                    },
                )?,
            )?;
            let (cli5, cancel5, active5, handle5) = (cli.clone(), cancel.clone(), active.clone(), handle.clone());
            ctx.globals().set(
                "__write",
                Function::new(
                    ctx.clone(),
                    move |c: Ctx<'_>, file: Option<String>, content: String, wait: bool| -> rquickjs::Result<String> {
                        let run = handle5.block_on(async {
                            tokio::select! {
                                r = cli5.write_file(file.as_deref(), &content, wait) => Some(r),
                                () = cancelled(&cancel5) => None,
                            }
                        });
                        active5.store(started.elapsed().as_millis() as u64, Ordering::Relaxed);
                        let run = run.ok_or_else(|| throw(&c, "stopped"))?;
                        Ok(json!({ "ok": run.error.is_none(), "text": run.out.text }).to_string())
                    },
                )?,
            )?;
            ctx.eval::<(), _>(PRELUDE)?;
            Ok(())
        };
        let to_string = |ctx: &Ctx<'_>, e: rquickjs::CaughtError<'_>| -> String {
            let _ = ctx;
            match e {
                rquickjs::CaughtError::Exception(ex) => ex.message().unwrap_or_else(|| "script error".into()),
                rquickjs::CaughtError::Value(v) => format!("script threw {v:?}"),
                rquickjs::CaughtError::Error(e) => e.to_string(),
            }
        };
        setup(&ctx).catch(&ctx).map_err(|e| to_string(&ctx, e))?;
        // the wrapper starts on the script's first line, so line numbers are the agent's own
        let wrapped = format!("(async function(){{{script}\n}})");
        let mut o = rquickjs::context::EvalOptions::default();
        o.global = true;
        o.strict = false;
        o.promise = false;
        o.filename = Some("script".to_owned());
        let function: Function<'_> = ctx
            .eval_with_options(wrapped, o)
            .catch(&ctx)
            .map_err(|e| to_string(&ctx, e))?;
        let main: Function<'_> = ctx.globals().get("__main").catch(&ctx).map_err(|e| to_string(&ctx, e))?;
        let promise: rquickjs::Promise<'_> = main.call((function,)).catch(&ctx).map_err(|e| to_string(&ctx, e))?;
        let text: Value<'_> = promise.finish().catch(&ctx).map_err(|e| to_string(&ctx, e))?;
        let text: String = text.get().map_err(|e| e.to_string())?;
        serde_json::from_str(&text).map_err(|e| e.to_string())
    });

    let mut host = host.borrow_mut();
    let images = std::mem::take(&mut host.images);
    let mut lines = std::mem::take(&mut host.lines);
    let mut error = None;
    if cancel.load(Ordering::Relaxed) {
        error = Some("stopped".to_string());
    } else if idled.load(Ordering::Relaxed) {
        error = Some(format!(
            "the code was stopped: {} s of computing without a command (endless loop?)",
            IDLE.as_secs()
        ));
    } else {
        match outcome {
            Ok(v) if v["ok"] == true => {
                if let Some(s) = v["value"].as_str() {
                    lines.push(s.to_string());
                }
            }
            Ok(v) => {
                let mut m = v["message"].as_str().unwrap_or("error").to_string();
                if let Some((line, _)) = v["stack"].as_str().and_then(script_position) {
                    m = format!("{m} (line {line})");
                }
                error = Some(m);
            }
            Err(m) => error = Some(m),
        }
    }
    if let Some(m) = &error {
        lines.push(format!("Error: {m}"));
    }
    let text = if lines.is_empty() {
        "(no output)".to_string()
    } else {
        clip(lines.join("\n"))
    };
    Run {
        out: Out { text, images },
        error,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use super::*;
    use crate::agent::bridge::mock::Mock;

    /// A fake app with a main source and any number of named files.
    struct Fake {
        cli: Cli,
        files: Arc<Mutex<HashMap<String, String>>>,
        calls: Arc<Mutex<Vec<String>>>,
    }

    fn fake(main: &str) -> Fake {
        let files = Arc::new(Mutex::new(HashMap::from([(
            "main.scad".to_string(),
            main.to_string(),
        )])));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let (f, c) = (files.clone(), calls.clone());
        let name =
            move |a: &serde_json::Value| a["file"].as_str().unwrap_or("main.scad").to_string();
        let mock = Mock::new(move |op, a| {
            c.lock().unwrap().push(op.to_string());
            let mut files = f.lock().unwrap();
            match op {
                "source.get" => match files.get(&name(&a)) {
                    Some(s) => Ok(json!({ "file": name(&a), "source": s, "rev": 1 })),
                    None => Err(format!("no file {}", name(&a))),
                },
                "source.set" => {
                    files.insert(name(&a), a["source"].as_str().unwrap().to_string());
                    Ok(json!({ "rev": 2 }))
                }
                "files.add" => {
                    files.insert(
                        a["name"].as_str().unwrap().to_string(),
                        a["text"].as_str().unwrap_or("").to_string(),
                    );
                    Ok(json!({ "name": a["name"], "engine": "OpenSCAD" }))
                }
                "render.wait" => Ok(
                    json!({ "status": "ok", "triangles": 12, "size": [1.0, 1.0, 1.0], "ms": 1, "diagnostics": [], "echoes": [] }),
                ),
                "view.capture" => Ok(json!({ "png": "AAAA", "width": 8, "height": 8, "note": "" })),
                other => Err(format!("unexpected op {other}")),
            }
        });
        Fake {
            cli: Cli::new(mock).with_pictures(Arc::default()),
            files,
            calls,
        }
    }

    impl Fake {
        async fn run(&self, script: &str) -> Run {
            run_code(&self.cli, script, Arc::default()).await
        }
        fn src(&self) -> String {
            self.files.lock().unwrap()["main.scad"].clone()
        }
    }

    #[tokio::test]
    async fn print_and_return_are_the_only_output() {
        let f = fake("cube(1);\n");
        let r = f.run("const a = await fc('src cat'); print('first', 2); console.log({x: 1}); return a.length;").await;
        assert!(r.error.is_none(), "{}", r.out.text);
        assert_eq!(r.out.text, "first 2\n{\n  \"x\": 1\n}\n10");
        // a command's text that is not printed is not shown
        let r = f.run("await fc('src cat');").await;
        assert_eq!(r.out.text, "(no output)");
    }

    #[tokio::test]
    async fn a_loop_of_commands_runs_in_order() {
        let f = fake("a\n");
        let r = f
            .run("for (let i = 1; i <= 3; i++) { await fc.safe('shot --view top'); print(i); }")
            .await;
        assert_eq!(r.out.text, "1\n2\n3");
        assert_eq!(r.out.images.len(), 3, "pictures are attached in order");
        let r = f.run("await fc('shot', {images: false}); return 'x'").await;
        assert!(r.out.images.is_empty());
    }

    #[tokio::test]
    async fn failures_throw_with_the_usage_and_safe_does_not() {
        let f = fake("a\n");
        let r = f.run("try { await fc('src cat 1:2:3'); } catch (e) { print(e.message); } const s = await fc.safe('nonesuch'); return s;").await;
        assert!(r.error.is_none());
        assert!(r.out.text.contains("usage: src cat"), "{}", r.out.text);
        assert!(
            r.out.text.contains("\"ok\": false") && r.out.text.contains("unknown command"),
            "{}",
            r.out.text
        );
        // not caught: the run fails and says where
        let r = f.run("print('before');\nawait fc('nonesuch');").await;
        assert!(
            r.error.as_deref().unwrap().contains("unknown command"),
            "{:?}",
            r.error
        );
        assert!(r.out.text.starts_with("before\nError: "), "{}", r.out.text);
        let r = f.run("print(1);\n\nnull.x").await;
        assert!(
            r.error.as_deref().unwrap().contains("(line 3)"),
            "{:?}",
            r.error
        );
        assert!(f.run("this is not js").await.error.is_some());
    }

    #[tokio::test]
    async fn quoting_survives_the_command_line() {
        let f = fake("a\n");
        let r = f.run(r#"return fc.q('he said "hi"\n\tback\\slash')"#).await;
        assert_eq!(r.out.text, r#""he said \"hi\"\n\tback\\slash""#);
    }

    #[tokio::test]
    async fn read_edit_write_follow_the_edit_rules() {
        let f = fake("a = 1;\nb = 2;\nb = 2;\n");
        // not read yet
        let r = f.run("await fc.edit(null, 'a = 1;', 'a = 9;')").await;
        assert!(r.error.unwrap().contains("has not been read yet"));
        assert_eq!(f.src(), "a = 1;\nb = 2;\nb = 2;\n");
        // read, then an exact edit
        let r = f
            .run("print(await fc.read()); print(await fc.edit(null, 'a = 1;', 'a = 9;'));")
            .await;
        assert!(r.error.is_none(), "{}", r.out.text);
        assert!(
            r.out.text.contains("1\ta = 1;") && r.out.text.contains("ok: +1"),
            "{}",
            r.out.text
        );
        assert_eq!(f.src(), "a = 9;\nb = 2;\nb = 2;\n");
        // twice in the file: must be unique unless all; text that is missing fails
        let r = f
            .run("try { await fc.edit(null, 'b = 2;', 'b = 3;'); } catch (e) { print(e.message); } try { await fc.edit(null, 'zzz', 'y'); } catch (e) { print('missing'); } await fc.edit(null, 'b = 2;', 'b = 3;', {all: true});")
            .await;
        assert!(r.error.is_none(), "{}", r.out.text);
        assert!(
            r.out.text.contains("2 places") && r.out.text.contains("missing"),
            "{}",
            r.out.text
        );
        assert_eq!(f.src(), "a = 9;\nb = 3;\nb = 3;\n");
        // the user types after the agent read: it has to read again
        f.run("await fc.read()").await;
        f.files
            .lock()
            .unwrap()
            .insert("main.scad".into(), "other\n".into());
        let r = f.run("await fc.edit(null, 'other', 'x');").await;
        assert!(r.error.unwrap().contains("changed since you read it"));
        // a leading dash in the text is not an option
        let r = f
            .run("await fc.read(); await fc.write(null, '-1\\n'); await fc.edit(null, '-1', '-2')")
            .await;
        assert!(r.error.is_none(), "{}", r.out.text);
        assert_eq!(f.src(), "-2\n");
    }

    #[tokio::test]
    async fn write_creates_new_files_and_needs_a_read_for_old_ones() {
        let f = fake("a\n");
        let r = f
            .run("print(await fc.write('ring.manifold.js', 'return 1;\\n'))")
            .await;
        assert!(r.error.is_none(), "{}", r.out.text);
        assert_eq!(f.files.lock().unwrap()["ring.manifold.js"], "return 1;\n");
        let r = f.run("await fc.write(null, 'x\\n')").await;
        assert!(r.error.unwrap().contains("not been read"));
        assert_eq!(f.src(), "a\n");
        let r = f
            .run("await fc.read(null, {offset: 1, limit: 1}); await fc.write(null, 'x\\n');")
            .await;
        assert!(r.error.is_none(), "{}", r.out.text);
        assert_eq!(f.src(), "x\n");
    }

    #[tokio::test]
    async fn output_is_capped() {
        let f = fake("a\n");
        let r = f
            .run("for (let i = 0; i < 100; i++) print('x'.repeat(1000));")
            .await;
        assert!(
            r.out.text.contains("output cut at"),
            "{}",
            &r.out.text[r.out.text.len() - 100..]
        );
        assert!(r.out.text.chars().count() < MAX_OUTPUT + 200);
    }

    #[tokio::test]
    async fn a_loop_that_never_ends_is_stopped() {
        let f = fake("a\n");
        let started = Instant::now();
        let cancel = Arc::new(AtomicBool::new(false));
        let c = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            c.store(true, Ordering::Relaxed);
        });
        let r = run_code(&f.cli, "while (true) {}", cancel).await;
        assert_eq!(r.error.as_deref(), Some("stopped"));
        assert!(started.elapsed() < Duration::from_secs(10));
        // already cancelled: nothing runs
        let r = run_code(
            &f.cli,
            "await fc('src cat')",
            Arc::new(AtomicBool::new(true)),
        )
        .await;
        assert_eq!(r.error.as_deref(), Some("stopped"));
        assert!(f.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn the_idle_timeout_is_a_minute() {
        assert_eq!(IDLE, Duration::from_secs(60));
    }

    #[tokio::test]
    async fn the_sandbox_has_no_way_out() {
        let f = fake("a\n");
        let r = f
            .run("return [typeof fetch, typeof setTimeout, typeof require, typeof process, typeof XMLHttpRequest, typeof std, typeof os].join(',')")
            .await;
        assert_eq!(
            r.out.text,
            "undefined,undefined,undefined,undefined,undefined,undefined,undefined"
        );
        let r = f
            .run("const a = []; while (true) a.push(new Array(1e6).fill(1))")
            .await;
        assert!(r.error.is_some(), "memory is limited");
    }
}
