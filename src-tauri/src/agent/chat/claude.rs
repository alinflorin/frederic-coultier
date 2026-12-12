//! Claude Code, started as `claude -p` with its own tools switched off.

use serde_json::{Value, json};

use super::{
    Engine, Event, Invocation, Kind, Limit, ModelInfo, Part, Paths, ToolCall, Turn, Usage, input_text, subdir,
    with_text_files,
};

pub struct Claude;

/// Most agent steps (tool rounds) in one turn: a runaway guard, never meant to be reached (Stop cancels).
const MAX_STEPS: u32 = 500;
const MAX_STEPS_ARG: &str = "500";

const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// The user's message as one line of Claude's stream-json input.
fn message(turn: &Turn) -> Result<String, String> {
    let mut content = Vec::new();
    for f in turn.files {
        match f.kind()? {
            Kind::Image => content.push(json!({
                "type": "image",
                "source": { "type": "base64", "media_type": f.mime, "data": f.data },
            })),
            Kind::Pdf => content.push(json!({
                "type": "document",
                "source": { "type": "base64", "media_type": "application/pdf", "data": f.data },
            })),
            Kind::Text(_) => {}
        }
    }
    let text = with_text_files(turn.prompt, turn.files)?;
    content.push(json!({ "type": "text", "text": text }));
    Ok(json!({ "type": "user", "message": { "role": "user", "content": content } }).to_string() + "\n")
}

/// Added to the manual when Claude Code's own Code Mode is on: its tool list is then a single REPL.
const CODE_MODE_NOTE: &str = "\n\n---\n\n# Your tools in this session\n\nYou run in Claude Code's Code Mode: your tools are called from the `REPL` tool as JavaScript functions, and the `fc` server's tools show up there too (`mcp__fc__code`, `mcp__fc__exec_fc`). Call fc from the REPL. `WebSearch`, `WebFetch` and `Read` are REPL tools too (`tools.WebSearch(...)`, `tools.WebFetch(...)`): use them, and `kb`, before you design anything (see the reference). Pictures the user uploads must always go through the `img` commands (`img ls`, `img view`, crops, enhance), never judged at a glance. Prefer `mcp__fc__code`, whose script receives the `fc(...)` function described in the reference above, and use `mcp__fc__exec_fc` for a single command (its one parameter is called `args`, not `command`: `{args: \"status\"}`). Source files can only be changed with `fc.edit` and `fc.write` inside `mcp__fc__code`.\n";

impl Engine for Claude {
    fn id(&self) -> &'static str {
        "claude"
    }

    fn label(&self) -> &'static str {
        "Claude"
    }

    fn program(&self) -> &'static str {
        "claude"
    }

    fn probe_args(&self) -> Vec<String> {
        vec!["auth".into(), "status".into()]
    }

    fn judge(&self, _ok: bool, output: &str, _: &Paths) -> Result<String, String> {
        let v: Value = serde_json::from_str(output)
            .map_err(|_| "Not signed in; run `claude auth login`.".to_string())?;
        if v["loggedIn"].as_bool() != Some(true) {
            return Err("Not signed in; run `claude auth login`.".into());
        }
        let who = v["email"].as_str().unwrap_or("signed in");
        Ok(match v["authMethod"].as_str() {
            Some(m) => format!("{who} ({m})"),
            None => who.to_string(),
        })
    }

    fn models(&self) -> Vec<ModelInfo> {
        let m = |id: &str, label: &str, efforts: &[&str]| ModelInfo {
            id: id.into(),
            label: label.into(),
            efforts: efforts.iter().map(|e| e.to_string()).collect(),
        };
        vec![
            m("fable", "Fable", &EFFORTS),
            m("opus", "Opus", &EFFORTS),
            m("sonnet", "Sonnet", &EFFORTS),
            m("haiku", "Haiku", &[]),
        ]
    }

    fn default_efforts(&self) -> Vec<String> {
        EFFORTS.map(String::from).into()
    }

    fn prepare(&self, turn: &Turn, paths: &Paths) -> Result<Invocation, String> {
        let dir = subdir(paths, "claude")?;
        // a file rather than a command-line argument: no quoting to get wrong, on any OS
        let config = dir.join("mcp.json");
        let body = json!({ "mcpServers": { "fc": { "type": "http", "url": turn.mcp_url } } });
        std::fs::write(&config, body.to_string())
            .map_err(|e| format!("could not write {}: {e}", config.display()))?;
        // the manual, as part of the system prompt, rewritten every time so it is never stale
        let manual = dir.join("instructions.md");
        let mut text = turn.instructions.to_string();
        if turn.code_mode {
            text.push_str(CODE_MODE_NOTE);
        }
        std::fs::write(&manual, text)
            .map_err(|e| format!("could not write {}: {e}", manual.display()))?;

        let mut args: Vec<String> = [
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            // without this the thinking arrives empty (only its size), so there is nothing to show
            "--thinking-display",
            "summarized",
            "--setting-sources",
            "",
            // a runaway guard only (Stop cancels); a long design takes many tool calls. The chat offers to go on when it is hit.
            "--max-turns",
            MAX_STEPS_ARG,
            "--allowedTools=mcp__fc__code,mcp__fc__exec_fc",
            "--mcp-config",
        ]
        .map(String::from)
        .into();
        args.push(config.to_string_lossy().into_owned());
        if turn.all_tools {
            // all of Claude's own tools (web, files, shell) next to ours; its auto mode reviews what they do
            args.extend(["--permission-mode", "auto"].map(String::from));
        } else {
            // ours, web search and reading files; anything else is refused without asking
            args.extend(["--permission-mode", "dontAsk"].map(String::from));
            // Code Mode's tool is called REPL; a tool not named in --tools is dropped without a message
            let tools = if turn.code_mode { "REPL,WebSearch,WebFetch,Read,Glob,Grep" } else { "WebSearch,WebFetch,Read,Glob,Grep" };
            args.extend(["--tools", tools].map(String::from));
            args.extend(["--allowedTools", tools].map(String::from));
        }
        if turn.code_mode {
            // `-p` reads this variable only from the env block of --settings, not from the environment
            args.extend(["--settings", r#"{"env":{"CLAUDE_CODE_EXPERIMENTAL_CODE_MODE":"1"}}"#].map(String::from));
        }
        args.push("--append-system-prompt-file".into());
        args.push(manual.to_string_lossy().into_owned());
        for (flag, value) in [("--model", turn.model), ("--effort", turn.effort)] {
            if let Some(v) = value {
                args.push(flag.into());
                args.push(v.into());
            }
        }
        if let Some(id) = turn.session {
            args.push("--resume".into());
            args.push(id.into());
        }
        let stdin = if turn.files.is_empty() {
            turn.prompt.to_string()
        } else {
            // pictures and PDFs need the structured input; the CLI reads one message per line
            args.extend(["--input-format", "stream-json"].map(String::from));
            message(turn)?
        };
        Ok(Invocation {
            args,
            env: Vec::new(),
            dir,
            stdin,
        })
    }

    fn parse(&self, line: &str) -> Vec<Event> {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return Vec::new();
        };
        match v["type"].as_str() {
            Some("system") if v["subtype"] == "init" => v["session_id"]
                .as_str()
                .map(|id| vec![Event::Session(id.into())])
                .unwrap_or_default(),
            Some("stream_event") => {
                let e = &v["event"];
                match e["type"].as_str() {
                    Some("content_block_start") if e["content_block"]["type"] == "text" => {
                        vec![Event::Break]
                    }
                    Some("content_block_start") if e["content_block"]["type"] == "thinking" => {
                        vec![Event::Thought("\n\n".into())]
                    }
                    Some("content_block_delta") if e["delta"]["type"] == "thinking_delta" => e
                        ["delta"]["thinking"]
                        .as_str()
                        .map(|t| vec![Event::Thought(t.into())])
                        .unwrap_or_default(),
                    Some("content_block_delta") if e["delta"]["type"] == "text_delta" => e["delta"]
                        ["text"]
                        .as_str()
                        .map(|t| vec![Event::Delta(t.into())])
                        .unwrap_or_default(),
                    _ => Vec::new(),
                }
            }
            Some("rate_limit_event") => {
                let windows = &v["rate_limit_info"]["unifiedWindows"];
                let limits: Vec<Limit> = [("five_hour", "5h"), ("seven_day", "weekly")]
                    .into_iter()
                    .filter_map(|(key, label)| {
                        Some(Limit {
                            label: label.into(),
                            percent: windows[key]["utilization"].as_f64()? * 100.0,
                            resets_at: windows[key]["resetsAt"].as_i64(),
                        })
                    })
                    .collect();
                vec![Event::Usage(Usage {
                    limits,
                    ..Default::default()
                })]
            }
            Some("assistant") => {
                let u = &v["message"]["usage"];
                let n = |k: &str| u[k].as_u64().unwrap_or(0);
                let mut out: Vec<Event> = Vec::new();
                if u.is_object() {
                    out.push(Event::Usage(Usage {
                        context_used: Some(
                            n("input_tokens")
                                + n("cache_read_input_tokens")
                                + n("cache_creation_input_tokens")
                                + n("output_tokens"),
                        ),
                        ..Default::default()
                    }));
                }
                out.extend(
                    v["message"]["content"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|b| b["type"] == "tool_use")
                        .map(|b| {
                            let n = b["name"].as_str().unwrap_or("tool");
                            Event::ToolStart(ToolCall {
                                id: b["id"].as_str().unwrap_or_default().into(),
                                name: n.strip_prefix("mcp__fc__").unwrap_or(n).into(),
                                input: input_text(&b["input"]),
                                ..Default::default()
                            })
                        }),
                );
                out
            }
            Some("user") => v["message"]["content"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|b| b["type"] == "tool_result")
                .map(|b| Event::ToolEnd {
                    id: b["tool_use_id"].as_str().unwrap_or_default().into(),
                    output: parts(&b["content"]),
                    error: b["is_error"].as_bool() == Some(true),
                })
                .collect(),
            // the turn was cut off at --max-turns; the CLI marks it with this subtype (with or without `is_error`)
            Some("result") if v["subtype"] == "error_max_turns" => {
                let steps = v["num_turns"].as_u64().map_or(MAX_STEPS, |n| n.min(u64::from(u32::MAX)) as u32);
                vec![Event::StepLimit(steps), Event::Done]
            }
            Some("result") => {
                if v["is_error"].as_bool() == Some(true) {
                    let why = v["result"].as_str().unwrap_or("the agent failed");
                    vec![Event::Failed(why.into())]
                } else {
                    let window = v["modelUsage"]
                        .as_object()
                        .and_then(|m| m.values().find_map(|u| u["contextWindow"].as_u64()));
                    vec![
                        Event::Usage(Usage {
                            context_window: window,
                            ..Default::default()
                        }),
                        Event::Done,
                    ]
                }
            }
            _ => Vec::new(),
        }
    }
}

/// A tool result's content: plain text, or blocks of text and pictures.
fn parts(content: &Value) -> Vec<Part> {
    if let Some(t) = content.as_str() {
        return vec![Part::Text { text: t.into() }];
    }
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|b| match b["type"].as_str()? {
            "text" => Some(Part::Text {
                text: b["text"].as_str()?.into(),
            }),
            "image" => Some(Part::Image {
                mime: b["source"]["media_type"].as_str()?.into(),
                data: b["source"]["data"].as_str()?.into(),
            }),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(name: &str) -> Paths {
        let d = std::env::temp_dir().join(format!("fc-claude-test-{}-{name}", std::process::id()));
        Paths {
            private: d,
            codex_home: std::env::temp_dir(),
        }
    }

    #[test]
    fn reads_what_claude_prints() {
        let c = Claude;
        let init = r#"{"type":"system","subtype":"init","session_id":"abc","tools":[]}"#;
        assert_eq!(c.parse(init), vec![Event::Session("abc".into())]);
        let start = r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}"#;
        assert_eq!(c.parse(start), vec![Event::Break]);
        let delta = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello"}}}"#;
        assert_eq!(c.parse(delta), vec![Event::Delta("Hello".into())]);
        let th = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"hmm"}}}"#;
        assert_eq!(c.parse(th), vec![Event::Thought("hmm".into())]);
        let tool = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"x"},{"type":"tool_use","id":"t1","name":"mcp__fc__exec_fc","input":{"args":"look front"}}]}}"#;
        assert_eq!(
            c.parse(tool),
            vec![Event::ToolStart(ToolCall {
                id: "t1".into(),
                name: "exec_fc".into(),
                input: "look front".into(),
                ..Default::default()
            })]
        );
        let result = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":[{"type":"text","text":"ok"},{"type":"image","source":{"type":"base64","media_type":"image/png","data":"AAAA"}}]}]}}"#;
        assert_eq!(
            c.parse(result),
            vec![Event::ToolEnd {
                id: "t1".into(),
                output: vec![
                    Part::Text { text: "ok".into() },
                    Part::Image {
                        mime: "image/png".into(),
                        data: "AAAA".into()
                    }
                ],
                error: false
            }]
        );
        assert_eq!(
            c.parse(r#"{"type":"result","is_error":false,"result":"ok","modelUsage":{"m":{"contextWindow":1000}}}"#),
            vec![
                Event::Usage(Usage {
                    context_window: Some(1000),
                    ..Default::default()
                }),
                Event::Done
            ]
        );
        let rl = r#"{"type":"rate_limit_event","rate_limit_info":{"unifiedWindows":{"five_hour":{"utilization":0.57,"resetsAt":5},"seven_day":{"utilization":0.13,"resetsAt":9}}}}"#;
        let Event::Usage(u) = &c.parse(rl)[0] else { panic!() };
        assert_eq!(u.limits.len(), 2);
        assert_eq!((u.limits[0].label.as_str(), u.limits[0].resets_at), ("5h", Some(5)));
        assert!((u.limits[1].percent - 13.0).abs() < 1e-9);
        let a = r#"{"type":"assistant","message":{"usage":{"input_tokens":2,"cache_read_input_tokens":10,"cache_creation_input_tokens":100,"output_tokens":5},"content":[]}}"#;
        assert_eq!(
            c.parse(a),
            vec![Event::Usage(Usage {
                context_used: Some(117),
                ..Default::default()
            })]
        );
        for stopped in [
            r#"{"type":"result","subtype":"error_max_turns","is_error":true,"num_turns":501}"#,
            r#"{"type":"result","subtype":"error_max_turns","is_error":false,"num_turns":501,"result":""}"#,
        ] {
            assert_eq!(c.parse(stopped), vec![Event::StepLimit(501), Event::Done], "{stopped}");
        }
        assert_eq!(c.parse(r#"{"type":"result","subtype":"error_max_turns"}"#), vec![Event::StepLimit(MAX_STEPS), Event::Done]);
        assert_eq!(
            c.parse(r#"{"type":"result","is_error":true,"result":"Not logged in"}"#),
            vec![Event::Failed("Not logged in".into())]
        );
        for noise in [
            "",
            "not json",
            r#"{"type":"user"}"#,
        ] {
            assert!(c.parse(noise).is_empty(), "{noise}");
        }
    }

    #[test]
    fn knows_who_is_signed_in() {
        let p = paths("knows_who_is_signed_in");
        let ok = r#"{"loggedIn":true,"authMethod":"claude.ai","email":"a@b.c"}"#;
        assert_eq!(Claude.judge(true, ok, &p).unwrap(), "a@b.c (claude.ai)");
        assert!(Claude.judge(false, r#"{"loggedIn":false}"#, &p).is_err());
        assert!(Claude.judge(false, "boom", &p).is_err());
    }

    #[test]
    fn pictures_and_text_files_go_in_one_structured_message() {
        use super::super::Attachment;
        let f = |name: &str, mime: &str, data: &str| Attachment {
            name: name.into(),
            mime: mime.into(),
            data: data.into(),
        };
        let files = [f("a.png", "image/png", "aGk="), f("n.txt", "text/plain", "aGk=")];
        let t = Turn {
            model: None,
            effort: None,
            instructions: "",
            prompt: "look",
            files: &files,
            session: None,
            mcp_url: "http://127.0.0.1:1/mcp",
            all_tools: true,
            code_mode: false,
        };
        let inv = Claude.prepare(&t, &paths("pictures_and_text_files_go_in_one_structured_message")).unwrap();
        assert!(inv.args.join(" ").contains("--input-format stream-json"));
        let v: Value = serde_json::from_str(inv.stdin.trim()).unwrap();
        let c = v["message"]["content"].as_array().unwrap();
        assert_eq!(c[0]["type"], "image");
        assert_eq!(c[0]["source"]["data"], "aGk=");
        assert!(c[1]["text"].as_str().unwrap().contains("n.txt"));
    }

    #[test]
    fn without_all_tools_it_is_web_files_and_ours() {
        let p = paths("without_all_tools_it_is_web_files_and_ours");
        let t = Turn {
            model: None,
            effort: None,
            instructions: "THE MANUAL",
            prompt: "hi",
            files: &[],
            session: None,
            mcp_url: "http://127.0.0.1:1/mcp",
            all_tools: false,
            code_mode: false,
        };
        let a = Claude.prepare(&t, &p).unwrap().args.join(" ");
        assert!(
            a.contains("--permission-mode dontAsk") && a.contains("--tools WebSearch,WebFetch,Read,Glob,Grep") && a.contains("--allowedTools WebSearch"),
            "{a}"
        );
    }

    #[test]
    fn code_mode_adds_the_repl_tool_and_the_setting_only_when_on() {
        let p = paths("code_mode_adds_the_repl_tool_and_the_setting_only_when_on");
        let mut t = Turn {
            model: None,
            effort: None,
            instructions: "",
            prompt: "hi",
            files: &[],
            session: None,
            mcp_url: "http://127.0.0.1:1/mcp",
            all_tools: false,
            code_mode: false,
        };
        let off = Claude.prepare(&t, &p).unwrap().args.join(" ");
        assert!(!off.contains("REPL") && !off.contains("CODE_MODE"), "{off}");
        t.code_mode = true;
        let on = Claude.prepare(&t, &p).unwrap().args.join(" ");
        assert!(
            on.contains("--tools REPL,WebSearch") && on.contains("--allowedTools REPL,WebSearch") && on.contains("CLAUDE_CODE_EXPERIMENTAL_CODE_MODE"),
            "{on}"
        );
    }

    #[test]
    fn our_server_is_added_to_claudes_own_tools() {
        let p = paths("our_server_is_added_to_claudes_own_tools");
        let t = Turn {
            model: Some("opus"),
            effort: Some("high"),
            instructions: "THE MANUAL",
            prompt: "hi \"there\"",
            files: &[],
            session: Some("s1"),
            mcp_url: "http://127.0.0.1:1/mcp",
            all_tools: true,
            code_mode: false,
        };
        let inv = Claude.prepare(&t, &p).unwrap();
        let a = inv.args.join(" ");
        assert!(
            a.contains("--permission-mode auto") && !a.contains("--tools") && !a.contains("bypass"),
            "{a}"
        );
        assert!(
            a.contains("--resume s1") && a.contains("--model opus --effort high"),
            "{a}"
        );
        assert_eq!(inv.stdin, "hi \"there\"");
        assert!(
            a.contains("--append-system-prompt-file") && !a.contains("read_instructions"),
            "{a}"
        );
        assert_eq!(
            std::fs::read_to_string(inv.dir.join("instructions.md")).unwrap(),
            "THE MANUAL"
        );
        let cfg = std::fs::read_to_string(inv.dir.join("mcp.json")).unwrap();
        let cfg: Value = serde_json::from_str(&cfg).unwrap();
        assert_eq!(cfg["mcpServers"]["fc"]["url"], "http://127.0.0.1:1/mcp");
        assert_eq!(cfg["mcpServers"].as_object().unwrap().len(), 1);
        let fresh = Claude.prepare(&Turn { session: None, ..t }, &p).unwrap();
        assert!(!fresh.args.contains(&"--resume".to_string()));
        let _ = std::fs::remove_dir_all(&p.private);
    }
}
