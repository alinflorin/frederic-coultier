//! The agent side of the app: an MCP server whose tools drive the open project.

pub mod bridge;
pub mod chat;
pub mod cli;
pub mod connect;
pub mod server;
pub mod text;
pub mod tools;

use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use tauri::{Manager, State};
use tauri_plugin_store::StoreExt;
use tokio::sync::Mutex;

use bridge::Bridge;

pub const DEFAULT_HOST: &str = "127.0.0.1";
pub const DEFAULT_PORT: u16 = 45555;

/// Where the server is, for the preferences window.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpStatus {
    pub running: bool,
    pub host: String,
    pub port: u16,
    pub url: Option<String>,
    pub error: Option<String>,
    /// Only programs on this computer can connect.
    pub loopback: bool,
    /// The agent that connected last (its own name for itself), if any has.
    pub client: Option<String>,
    /// Seconds since an agent last connected or used a tool; `None` if none has.
    pub idle_secs: Option<u64>,
    /// Tool calls since the app started.
    pub calls: u64,
}

fn is_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost") || host.parse::<IpAddr>().is_ok_and(|a| a.is_loopback())
}

fn check(host: &str, port: u16) -> Result<(), String> {
    if host.is_empty()
        || host.len() > 253
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'))
    {
        return Err(format!(
            "{host:?} is not a host name or address; use something like {DEFAULT_HOST}"
        ));
    }
    if port == 0 {
        return Err("the port must be between 1 and 65535".into());
    }
    Ok(())
}

fn bind_error(e: &std::io::Error, host: &str, port: u16) -> String {
    match e.kind() {
        std::io::ErrorKind::AddrInUse => format!(
            "port {port} is already in use (by another program, or another copy of this app); pick a different port"
        ),
        std::io::ErrorKind::AddrNotAvailable => {
            format!("{host} is not an address of this computer")
        }
        std::io::ErrorKind::PermissionDenied => {
            format!("not allowed to listen on port {port}; try a port above 1024")
        }
        _ => format!("could not listen on {host}:{port}: {e}"),
    }
}

struct Inner {
    status: McpStatus,
    running: Option<server::Served>,
}

/// The MCP server, which can be stopped and started again with another host and port.
pub struct Mcp {
    bridge: Arc<dyn Bridge>,
    /// What agents did since the app started: whether the instructions were read, and when they last called.
    gate: Arc<tools::Gate>,
    inner: Mutex<Inner>,
}

impl Mcp {
    pub fn new(bridge: Arc<dyn Bridge>) -> Self {
        let status = McpStatus {
            running: false,
            host: DEFAULT_HOST.into(),
            port: DEFAULT_PORT,
            url: None,
            error: None,
            loopback: true,
            client: None,
            idle_secs: None,
            calls: 0,
        };
        Self {
            bridge,
            gate: Arc::new(tools::Gate::default()),
            inner: Mutex::new(Inner {
                status,
                running: None,
            }),
        }
    }

    /// The manual for an agent that is given it up front: the user's notes and the `fc` reference.
    pub async fn instructions(&self) -> String {
        cli::Cli::new(self.bridge.clone()).instructions().await
    }

    pub async fn status(&self) -> McpStatus {
        let status = self.inner.lock().await.status.clone();
        self.with_activity(status)
    }

    fn with_activity(&self, mut status: McpStatus) -> McpStatus {
        let a = self.gate.activity();
        status.client = a.client;
        status.idle_secs = a.idle_secs;
        status.calls = a.calls;
        status
    }

    /// Stops the server if it runs, then listens on `host:port`. Never fails: a problem is
    /// reported in the returned status, so the window can show it.
    pub async fn apply(&self, host: &str, port: u16) -> McpStatus {
        let host = host.trim().to_string();
        let mut g = self.inner.lock().await;
        if let Some(mut old) = g.running.take() {
            old.stop.cancel();
            if tokio::time::timeout(Duration::from_secs(3), &mut old.task)
                .await
                .is_err()
            {
                old.task.abort();
                // An abort only takes effect once the task is polled; wait so the listener is
                // really closed before the port is reused or reported free.
                let _ = (&mut old.task).await;
            }
        }
        let loopback = is_loopback(&host);
        let mut status = McpStatus {
            running: false,
            host: host.clone(),
            port,
            url: None,
            error: None,
            loopback,
            client: None,
            idle_secs: None,
            calls: 0,
        };
        match check(&host, port) {
            Err(e) => status.error = Some(e),
            Ok(()) => match server::serve(
                self.bridge.clone(),
                &host,
                port,
                loopback,
                self.gate.clone(),
            )
            .await
            {
                Ok(served) => {
                    let shown = if served.addr.is_ipv6() {
                        format!("[{}]", served.addr.ip())
                    } else {
                        served.addr.ip().to_string()
                    };
                    status.url = Some(format!("http://{shown}:{}/mcp", served.addr.port()));
                    status.running = true;
                    g.running = Some(served);
                }
                Err(e) => status.error = Some(bind_error(&e, &host, port)),
            },
        }
        g.status = status.clone();
        self.with_activity(status)
    }
}

#[tauri::command]
pub async fn mcp_status(mcp: State<'_, Arc<Mcp>>) -> Result<McpStatus, String> {
    Ok(mcp.status().await)
}

/// Applies a new host and port. The preferences window saves them, this restarts the server.
#[tauri::command]
pub async fn mcp_configure(
    host: String,
    port: u16,
    mcp: State<'_, Arc<Mcp>>,
) -> Result<McpStatus, String> {
    Ok(mcp.apply(&host, port).await)
}

/// A search result for the knowledge base window.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KbHit {
    pub path: String,
    pub heading: String,
    pub start: usize,
    pub end: usize,
    pub snippet: String,
}

/// The best passages for a query, at most two per file.
#[tauri::command]
pub async fn kb_search(query: String) -> Vec<KbHit> {
    let index = cli::kb::baked()();
    let mut per_file = std::collections::HashMap::<usize, usize>::new();
    index
        .search(&query, &|_| true)
        .iter()
        .filter_map(|h| {
            let p = &index.passages[h.passage];
            let n = per_file.entry(p.doc).or_default();
            *n += 1;
            (*n <= 2).then(|| KbHit {
                path: index.docs[p.doc].rel.clone(),
                heading: p.heading.clone(),
                start: p.start,
                end: p.end,
                snippet: index.docs[p.doc].lines[p.start - 1..p.end.min(p.start + 5)].join("\n"),
            })
        })
        .take(30)
        .collect()
}

/// A whole file of the knowledge base.
#[tauri::command]
pub async fn kb_read(path: String) -> Result<String, String> {
    let index = cli::kb::baked()();
    Ok(cli::kb::find(&index.docs, &path)?.lines.join("\n"))
}

/// Starts the MCP server on the host and port saved in the preferences (or the defaults).
pub fn start(app: &tauri::AppHandle) {
    let pending = Arc::new(bridge::Pending::default());
    app.manage(pending.clone());
    let mcp = Arc::new(Mcp::new(Arc::new(bridge::TauriBridge::new(
        app.clone(),
        pending,
    ))));
    app.manage(mcp.clone());

    let store = app.store("settings.json").ok();
    let saved = |key: &str| store.as_ref().and_then(|s| s.get(key));
    let host = saved("mcpHost")
        .and_then(|v| v.as_str().map(str::to_owned))
        .filter(|h| !h.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_HOST.into());
    let port = saved("mcpPort")
        .and_then(|v| v.as_u64())
        .and_then(|p| u16::try_from(p).ok())
        .filter(|p| *p != 0)
        .unwrap_or(DEFAULT_PORT);

    // started before the window exists, so it already has a status when preferences opens
    let status = tauri::async_runtime::block_on(mcp.apply(&host, port));
    match (&status.url, &status.error) {
        (Some(url), _) => eprintln!("MCP server: {url}"),
        (_, Some(e)) => eprintln!("MCP server not started: {e}"),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use bridge::mock::Mock;

    fn mcp() -> Mcp {
        Mcp::new(Mock::new(|_, _| Ok(json!({}))))
    }

    /// A port nobody listens on right now.
    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    async fn reachable(port: u16) -> bool {
        tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_ok()
    }

    #[test]
    fn the_default_port_is_fixed() {
        assert_eq!(DEFAULT_PORT, 45555);
    }

    #[test]
    fn loopback_hosts() {
        for h in ["127.0.0.1", "localhost", "LOCALHOST", "::1", "127.0.0.5"] {
            assert!(is_loopback(h), "{h}");
        }
        for h in ["0.0.0.0", "192.168.1.5", "example.com", "::"] {
            assert!(!is_loopback(h), "{h}");
        }
    }

    #[test]
    fn bad_hosts_and_ports_are_explained() {
        assert!(check("127.0.0.1", 45555).is_ok());
        assert!(check("localhost", 1).is_ok());
        assert!(check("::1", 80).is_ok());
        for bad in ["", "a b", "http://x", "x/y", "ex;ample"] {
            assert!(check(bad, 45555).is_err(), "{bad:?}");
        }
        assert!(check("127.0.0.1", 0).unwrap_err().contains("1 and 65535"));
    }

    #[tokio::test]
    async fn serves_exactly_the_port_asked_for() {
        let m = mcp();
        let port = free_port();
        let s = m.apply("127.0.0.1", port).await;
        assert!(s.running && s.loopback && s.error.is_none(), "{s:?}");
        assert_eq!(s.url, Some(format!("http://127.0.0.1:{port}/mcp")));
        assert!(reachable(port).await);
        assert_eq!(m.status().await, s);
    }

    #[tokio::test]
    async fn changing_the_port_moves_the_server() {
        let m = mcp();
        let (a, b) = (free_port(), free_port());
        m.apply("127.0.0.1", a).await;
        assert!(reachable(a).await);
        let s = m.apply("127.0.0.1", b).await;
        assert!(s.running, "{s:?}");
        assert!(reachable(b).await);
        assert!(!reachable(a).await, "the old port must be released");
        // and back again on the same port
        assert!(m.apply("127.0.0.1", a).await.running);
    }

    #[tokio::test]
    async fn a_busy_port_is_reported_not_replaced() {
        let m = mcp();
        let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = taken.local_addr().unwrap().port();
        let s = m.apply("127.0.0.1", port).await;
        assert!(!s.running && s.url.is_none(), "{s:?}");
        assert!(
            s.error.as_deref().unwrap().contains("already in use"),
            "{s:?}"
        );
        assert_eq!(s.port, port, "it must not quietly pick another port");
        // the failed apply leaves nothing listening on a different port either
        drop(taken);
        // (parallel tests also grab ephemeral ports, so give it a few tries)
        let mut running = false;
        for _ in 0..40 {
            if m.apply("127.0.0.1", port).await.running {
                running = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(running, "works once the port is free");
    }

    #[tokio::test]
    async fn bad_input_stops_the_server_and_says_why() {
        let m = mcp();
        let port = free_port();
        m.apply("127.0.0.1", port).await;
        let s = m.apply("not a host", port).await;
        assert!(!s.running && s.error.is_some());
        assert!(
            !reachable(port).await,
            "an invalid configuration must not leave the old server up"
        );
        assert!(!m.apply("127.0.0.1", 0).await.running);
    }

    #[tokio::test]
    async fn non_loopback_hosts_are_flagged() {
        let m = mcp();
        let s = m.apply("0.0.0.0", free_port()).await;
        assert!(s.running && !s.loopback, "{s:?}");
        let s = m.apply("127.0.0.1", free_port()).await;
        assert!(s.loopback);
    }
}
