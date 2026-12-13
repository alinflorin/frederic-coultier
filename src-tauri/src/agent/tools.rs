//! The MCP surface: three tools. `read_instructions` returns the manual of `fc`, a command line
//! that lives inside the app, `code` runs JavaScript that drives it (the preferred way, and the only
//! one that changes source files) and `exec_fc` runs a single command line. Everything the app can do is a command, so
//! the agent's tool list stays tiny whatever the app learns to do.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CallToolResult, ContentBlock, InitializeRequestParams, InitializeResult, ServerCapabilities,
    ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler, schemars, tool, tool_handler, tool_router};
use serde::Deserialize;

use super::bridge::Bridge;
use super::cli::Cli;
use super::cli::code::run_code;

/// Shown to the agent when it connects, before anything else. The rule in the middle is the one that matters.
const INSTRUCTIONS: &str = "\
A desktop CAD app for jewellery. The open project is a set of source files, each built by an engine chosen by its \
ending (OpenSCAD is the favourite; also manifold, occt, truck and brepkit JavaScript, Sculta-Pipe, and FreeCAD, Blender or Rhino \
Python when that program is installed). Through the `fc` command line you read and edit the sources, look at the model \
(`shot`, and the `img` tools on the user's pictures), run checks and the parts' unit tests (`test`), manage supports \
(placed by the slicer engine) and the casting sprue, plan the plate (`place`, `arrange`, `cut`, zones, `layers`), \
slice to the printer's file, and export.

IMPORTANT, BEFORE ANYTHING ELSE: call `read_instructions` and read the whole result. It holds the user's own \
instructions and the full reference of `fc`. Do this before your first `code` or `exec_fc` call, even for a simple \
question; both refuse to run until you have.

Prefer the `code` tool: JavaScript that runs fc commands (`await fc('status')`), so loops and many steps take one \
call, and it is the only way to change source files (`fc.edit`, `fc.write`). `exec_fc` runs a single command line.

When you finish a long piece of work, or need the user's answer and they may be looking elsewhere, run `chime` \
(an `fc` command) once to play a short sound for them.";

/// For the agent of the chat panel, whose context already holds the manual (there is no `read_instructions` for it).
const EMBEDDED_INSTRUCTIONS: &str = "\
A desktop CAD app for jewellery. The open project is a set of source files, each built by an engine chosen by its \
ending (OpenSCAD is the favourite; also manifold, occt, truck and brepkit JavaScript, Sculta-Pipe, and FreeCAD, Blender or Rhino \
Python when that program is installed). Through the `fc` command line you read and edit the sources, look at the model \
(`shot`, and the `img` tools on the user's pictures), run checks and the parts' unit tests (`test`), manage supports \
(placed by the slicer engine) and the casting sprue, plan the plate (`place`, `arrange`, `cut`, zones, `layers`), \
slice to the printer's file, and export. The complete manual is in your instructions; follow it.

Prefer the `code` tool: JavaScript that runs fc commands (`await fc('status')`), so loops and many steps take one \
call, and it is the only way to change source files (`fc.edit`, `fc.write`). `exec_fc` runs a single command line. \
The app chimes by itself when a long reply ends; run `chime` only to get the user's attention earlier, for instance \
when you need an answer.";

const EMBEDDED_EXEC: &str = "Run a single fc command, e.g. `status` or `src cat 1:40`, as described in your instructions (the `code` tool is preferred for anything with several steps). Pass the command line as the single parameter `args` (e.g. {\"args\": \"status\"}), without the leading `fc`; join several with && or newlines. Returns text, and a picture for `shot`.";

/// What `code` is, for both doors.
const CODE_DESCRIPTION: &str = "PREFERRED way to use fc. Runs JavaScript (the body of an async function, top-level `await` works) that drives the fc commands, so loops, conditions and many steps take one call. In scope: `await fc(command, {stdin?, images?})` runs one command line (several may be joined with &&) and returns its text; it throws an Error with the message and usage when the command fails. `await fc.safe(command)` never throws and returns {ok, text}. `fc.q(value)` quotes a value as one word of a command. Source files are changed ONLY here, like Claude Code's Read/Edit/Write: `await fc.read(file?, {offset?, limit?})` (numbered lines), `await fc.edit(file, oldText, newText, {all?, wait?})` (exact text, must occur once unless all; the file must have been read and not changed since, also not by the user or a parameter change) and `await fc.write(file, content, {wait?})` (whole file; a new name needs an engine ending and creates it; an existing file with code must have been read first). The texts are plain JS strings: nothing to quote or escape. Each change returns the changed lines and the build report. `print(...)`/`console.log` and the `return` value are the only output: a command's text is shown only if you print or return it. Pictures from shot, render, diff-shot and img commands are attached to the result in order (`images: false` drops them). Commands run one at a time, in order. No network, files or timers in the script; 60 s of computing without a command stops it. `print(await fc('help'))` lists the commands.";

/// What `exec_fc` and `code` say until the instructions have been read.
const READ_FIRST: &str = "You have not read the instructions yet. Call read_instructions now and read the whole result: it holds the user's own instructions and the reference of every fc command. Then run this again; nothing was done.";

/// What agents have done since the app started. It is shared by all connections: a client that
/// speaks the stateless protocol gets a fresh handler per request, so the server cannot tell its
/// sessions apart. The first agent after the app starts is held to the read-first rule; the
/// wording of the tools and of the server instructions has to do the rest.
#[derive(Default)]
pub struct Gate {
    /// Set once `read_instructions` has been called.
    read: AtomicBool,
    seen: Mutex<Seen>,
}

#[derive(Default)]
struct Seen {
    client: Option<String>,
    last: Option<Instant>,
    calls: u64,
}

/// A copy of what the gate has seen, for the status shown in the window.
pub struct Activity {
    pub client: Option<String>,
    /// Seconds since the last tool call or connection.
    pub idle_secs: Option<u64>,
    pub calls: u64,
}

impl Gate {
    fn seen(&self) -> std::sync::MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn connected(&self, client: &str) {
        let mut s = self.seen();
        s.client = Some(client.to_string());
        s.last = Some(Instant::now());
    }

    fn called(&self) {
        let mut s = self.seen();
        s.last = Some(Instant::now());
        s.calls += 1;
    }

    pub fn activity(&self) -> Activity {
        let s = self.seen();
        Activity {
            client: s.client.clone(),
            idle_secs: s.last.map(|t| t.elapsed().as_secs()),
            calls: s.calls,
        }
    }
}

type ToolResult = Result<CallToolResult, ErrorData>;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct ExecArgs {
    /// The command line, without the leading `fc`. Several commands can be joined with && or put on separate lines.
    args: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct CodeArgs {
    /// JavaScript, the body of an async function, e.g. `print(await fc('status'))`. Use fc(...) to run commands.
    code: String,
}

/// Sets its flag when dropped, so a script stops when its tool call is abandoned.
#[derive(Default)]
struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// What a tool call returns for a finished run: text, pictures, and whether it failed.
fn result(run: super::cli::Run) -> CallToolResult {
    let mut content = Vec::new();
    if !run.out.text.is_empty() || run.out.images.is_empty() {
        let text = if run.out.text.is_empty() {
            "(no output)".to_string()
        } else {
            run.out.text
        };
        content.push(ContentBlock::text(text));
    }
    for (data, mime) in run.out.images {
        content.push(ContentBlock::image(data, mime));
    }
    match run.error {
        None => CallToolResult::success(content),
        Some(_) => CallToolResult::error(content),
    }
}

#[derive(Clone)]
pub struct AppTools {
    cli: Cli,
    gate: Arc<Gate>,
    /// Serves the chat panel's own agent, which was given the manual up front.
    embedded: bool,
    tool_router: ToolRouter<Self>,
}

impl AppTools {
    pub fn new(bridge: Arc<dyn Bridge>, gate: Arc<Gate>) -> Self {
        Self {
            cli: Cli::new(bridge),
            gate,
            embedded: false,
            tool_router: Self::tool_router(),
        }
    }

    /// The tools for the chat panel's agent: no `read_instructions`, and no need to have read it.
    pub fn embedded(bridge: Arc<dyn Bridge>, gate: Arc<Gate>) -> Self {
        let mut tools = Self::new(bridge, gate);
        tools.embedded = true;
        tools.tool_router.remove_route("read_instructions");
        if let Some(route) = tools.tool_router.map.get_mut("exec_fc") {
            route.attr.description = Some(EMBEDDED_EXEC.into());
        }
        tools
    }
}

#[tool_router]
impl AppTools {
    #[tool(
        description = "REQUIRED FIRST STEP, before anything else. Returns the user's own instructions and the complete reference of `fc`, the command line through which you read and edit the project, look at the model and use every feature of this app. Read all of it. `code` and `exec_fc` refuse to run until you have."
    )]
    async fn read_instructions(&self) -> ToolResult {
        let text = self.cli.instructions().await;
        self.gate.called();
        self.gate.read.store(true, Ordering::Relaxed);
        Ok(CallToolResult::success(vec![ContentBlock::text(text)]))
    }

    #[tool(description = CODE_DESCRIPTION)]
    async fn code(&self, Parameters(a): Parameters<CodeArgs>) -> ToolResult {
        self.gate.called();
        if !self.embedded && !self.gate.read.load(Ordering::Relaxed) {
            return Ok(CallToolResult::error(vec![ContentBlock::text(READ_FIRST)]));
        }
        // dropping this future (the client gave up) stops the script
        let stop = StopOnDrop::default();
        let run = run_code(&self.cli, &a.code, stop.0.clone()).await;
        Ok(result(run))
    }

    #[tool(
        description = "Run a single fc command, e.g. `status` or `src cat 1:40`; the `code` tool is preferred for anything with several steps and is the only way to change source files. Only after you have read read_instructions. Pass the command line as the single parameter `args` (e.g. {\"args\": \"status\"}), without the leading `fc`; join several with && or newlines. Returns text, and a picture for `shot`."
    )]
    async fn exec_fc(&self, Parameters(a): Parameters<ExecArgs>) -> ToolResult {
        self.gate.called();
        if !self.embedded && !self.gate.read.load(Ordering::Relaxed) {
            return Ok(CallToolResult::error(vec![ContentBlock::text(READ_FIRST)]));
        }
        Ok(result(self.cli.run(&a.args).await))
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for AppTools {
    async fn initialize(
        &self,
        request: InitializeRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<InitializeResult, ErrorData> {
        let info = &request.client_info;
        self.gate
            .connected(info.title.as_deref().unwrap_or(&info.name));
        context.peer.set_peer_info(request.clone());
        self.negotiate_initialize(&request)
    }

    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_instructions(
            if self.embedded {
                EMBEDDED_INSTRUCTIONS
            } else {
                INSTRUCTIONS
            },
        )
    }
}
