//! MCP endpoint (Model Context Protocol) for Elapse.
//!
//! - Transport `stdio`: `elapse --mcp <project.elapse>` (headless)
//! - Transport HTTP: `127.0.0.1:<port>/mcp`, local only and only with a bearer token, for the running app
//!
//! Every writing tool call becomes [`EditOp`]s and goes through [`Document::apply`].
//! It is thus undoable and visible in the history as „MCP: <Client>“.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub mod activity;
mod check;
mod edit;
mod guide;
pub mod hub;
mod jobs;
mod look;
mod picture;
mod requests;
mod sense;
mod sound;
mod tools;
pub use guide::topic as guide_text;
pub use tools::remove_half_files;
#[cfg(test)]
mod flow_tests;
#[cfg(test)]
mod hub_tests;
#[cfg(test)]
mod transport_tests;

use cl_core::*;
use serde_json::{json, Value};
use std::result::Result;

pub const SUPPORTED_PROTOCOLS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

#[derive(Clone)]
pub struct McpServer {
    pub doc: Arc<Mutex<Document>>,
    pub fonts: Option<Arc<Mutex<cl_fonts::FontLibrary>>>,
    /// Allow read-only tools only (switch in the app).
    pub read_only: bool,
    /// Set by the app while no project is open (start screen): write tools refuse then, because
    /// the next project opened replaces what they would change.
    pub closed: Arc<AtomicBool>,
    /// May pictures and transcript go to the client? Off until the app says so (a setting):
    /// a client usually passes on what it reads to a language model on the internet.
    pub share: Arc<AtomicBool>,
    /// Folder with the speech models
    pub models: Option<PathBuf>,
    /// Folder for sound the server makes (room tone); without it next to the recording
    pub generated: Option<PathBuf>,
    /// What the client is doing right now (live display in the app)
    pub activity: Arc<activity::Activity>,
    client: Arc<Mutex<String>>,
    jobs: Arc<jobs::Jobs>,
    cache: Arc<sense::Cache>,
    session: Arc<Mutex<Session>>,
    requests: Arc<requests::Requests>,
    /// Set once this server is stopped: what still arrives or waits is refused
    stop: Arc<AtomicBool>,
    /// Revision and length of the project right after the write of the running call
    wrote: Arc<Mutex<Option<(u64, Time)>>>,
    /// Several clients in several projects (running app)
    pub hub: Option<hub::Hub>,
    /// Where the client of this call sits
    seat: Option<hub::Seat>,
    /// A call answers after this long at the latest, with a job number if it is not done (tools
    /// with a `wait` of their own: after that and a little more)
    patience: Duration,
}

/// What must outlive a restart of the server inside the app (other port, new token, read-only
/// switched): job numbers and the writes named with a `request_id`. Gone when the app ends.
#[derive(Clone, Default)]
pub struct Memory {
    jobs: Arc<jobs::Jobs>,
    requests: Arc<requests::Requests>,
}

/// The changes still running at the end of the headless mode get this long before the last save
const LAST_WRITES: Duration = Duration::from_secs(10);

/// A line in the log if `what` took longer than `limit`, to explain a client's timeouts afterwards.
/// Never what a call is about: no arguments, names or paths.
pub(crate) fn slow(what: &str, since: Instant, limit: Duration) {
    let t = since.elapsed();
    if t > limit {
        log::warn!(target: "mcp", "{what}: {} ms", t.as_millis());
    }
}

/// What the client knows about the project, to notice what the user does in between
#[derive(Default)]
struct Session {
    /// Places of all clips as the client last read or made them
    layout: Option<u64>,
    /// End of the last call
    last: Option<std::time::SystemTime>,
    /// Working in the background was suggested already
    offered: bool,
}

pub(crate) struct ToolErr(String);
impl<E: std::fmt::Display> From<E> for ToolErr {
    fn from(e: E) -> Self {
        ToolErr(e.to_string())
    }
}

/// Answer of a tool: JSON and, for the seeing ones, pictures (JPEG)
#[derive(Clone, Default)]
pub(crate) struct Out {
    value: Value,
    images: Vec<Arc<Vec<u8>>>,
    /// Holds something that needs the user's permission (its name for the message)
    private: Option<&'static str>,
}
impl Out {
    fn private(mut self, what: &'static str) -> Self {
        self.private = Some(what);
        self
    }
}
impl From<Value> for Out {
    fn from(value: Value) -> Self {
        Out { value, ..Default::default() }
    }
}
type ToolResult = Result<Out, ToolErr>;

impl McpServer {
    pub fn new(
        doc: Arc<Mutex<Document>>,
        fonts: Option<Arc<Mutex<cl_fonts::FontLibrary>>>,
    ) -> Self {
        Self {
            doc,
            fonts,
            read_only: false,
            closed: Default::default(),
            share: Default::default(),
            models: None,
            generated: None,
            activity: Default::default(),
            jobs: Default::default(),
            cache: Default::default(),
            session: Default::default(),
            requests: Default::default(),
            stop: Default::default(),
            wrote: Default::default(),
            hub: None,
            seat: None,
            patience: Duration::from_secs(10),
            client: Arc::new(Mutex::new("unknown".into())),
        }
    }

    /// Go on with the jobs and requests of the server before (see [`Memory`]).
    pub fn remember(&mut self, m: &Memory) {
        (self.jobs, self.requests) = (m.jobs.clone(), m.requests.clone());
    }

    pub fn client_name(&self) -> String {
        self.client.lock().unwrap().clone()
    }

    /// Processes a JSON-RPC message (or a batch). `None` for pure notifications.
    pub fn handle(&self, msg: Value) -> Option<Value> {
        // not a request at all (a number, a text, an empty batch): answer, or the client waits forever
        let invalid = || json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32600, "message": "Invalid request" } });
        if let Value::Array(batch) = msg {
            if batch.is_empty() {
                return Some(invalid());
            }
            // the calls of a batch run one after the other and are answered together: after a while
            // the rest is refused, or the client gives up and does not know what was done
            let until = Instant::now() + self.patience * 2;
            let out: Vec<Value> = batch
                .into_iter()
                .filter_map(|m| {
                    if m["method"] == "tools/call" && m.get("id").is_some() && Instant::now() > until {
                        let text = "Not done: the calls before it in this batch took too long. Send it again on its own.";
                        return Some(json!({ "jsonrpc": "2.0", "id": m["id"], "result": { "content": [{ "type": "text", "text": text }], "isError": true } }));
                    }
                    self.handle(m)
                })
                .collect();
            return (!out.is_empty()).then_some(Value::Array(out));
        }
        if !msg.is_object() {
            return Some(invalid());
        }
        let id = msg.get("id").cloned();
        // without a method it is no notification either (`{}`): answer, or the client waits forever
        if !msg.get("method").is_some_and(Value::is_string) {
            let mut e = invalid();
            e["id"] = id.unwrap_or(Value::Null);
            return Some(e);
        }
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let id = id?; // notification (e.g. notifications/initialized): no response

        let result = match method {
            "initialize" => {
                *self.session.lock().unwrap_or_else(|e| e.into_inner()) = Session::default();
                self.activity.set_background(false);
                if let Some(name) = params.pointer("/clientInfo/name").and_then(Value::as_str) {
                    *self.client.lock().unwrap() = name.to_string();
                }
                let requested = params
                    .get("protocolVersion")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let version = if SUPPORTED_PROTOCOLS.contains(&requested) {
                    requested
                } else {
                    SUPPORTED_PROTOCOLS[0]
                };
                Ok(json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": { "listChanged": false }, "resources": { "listChanged": false }, "prompts": { "listChanged": false } },
                    "serverInfo": { "name": "elapse", "title": "Elapse Videoeditor", "version": env!("CARGO_PKG_VERSION") },
                    "instructions": guide::INSTRUCTIONS
                }))
            }
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": tools::list(self.read_only, self.seat.is_some()) })),
            "tools/call" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                Ok(match self.call_tool(name, &args) {
                    Ok(o) => {
                        let mut content = vec![json!({ "type": "text", "text": o.value.to_string() })];
                        content.extend(o.images.iter().map(|i| json!({ "type": "image", "data": base64(i), "mimeType": "image/jpeg" })));
                        let mut r = json!({ "content": content, "isError": false });
                        // an object by the protocol; with pictures some clients show only this part
                        if o.images.is_empty() && o.value.is_object() {
                            r["structuredContent"] = o.value;
                        }
                        r
                    }
                    Err(ToolErr(e)) => {
                        json!({ "content": [{ "type": "text", "text": e }], "isError": true })
                    }
                })
            }
            "prompts/list" => Ok(json!({ "prompts": [guide::prompt_info()] })),
            "prompts/get" => match params.get("name").and_then(Value::as_str) {
                Some("edit") => Ok(guide::prompt(params.pointer("/arguments/task").and_then(Value::as_str).unwrap_or(""))),
                n => Err((-32602, format!("Unknown prompt: {}", n.unwrap_or("")))),
            },
            "resources/list" => Ok(json!({ "resources": [
                { "uri": "project://current", "name": "Current project", "mimeType": "application/json" },
                { "uri": "project://timeline", "name": "Timeline", "mimeType": "application/json" },
                { "uri": "elapse://guide", "name": "How to edit with Elapse", "mimeType": "text/markdown" }
            ]})),
            "resources/read" => {
                let uri = params.get("uri").and_then(Value::as_str).unwrap_or("");
                let Some(doc) = self.lock_within(self.patience) else {
                    return Some(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": "The project is busy, try again" } }));
                };
                let text = match uri {
                    "project://current" => Some(doc.project().to_json()),
                    "project://timeline" => Some(tools::timeline_json(doc.project(), None, None).to_string()),
                    "elapse://guide" => {
                        return Some(json!({ "jsonrpc": "2.0", "id": id, "result": { "contents": [{ "uri": uri, "mimeType": "text/markdown", "text": guide::all() }] } }));
                    }
                    _ => None,
                };
                match text {
                    Some(t) => Ok(
                        json!({ "contents": [{ "uri": uri, "mimeType": "application/json", "text": t }] }),
                    ),
                    None => Err((-32002, format!("Resource not found: {uri}"))),
                }
            }
            "" => Err((-32600, "Invalid request".into())),
            m => Err((-32601, format!("Method not found: {m}"))),
        };
        Some(match result {
            Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
            Err((code, message)) => {
                json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
            }
        })
    }

    /// Line-based JSON-RPC over stdin/stdout (MCP transport `stdio`).
    /// `after` runs after every message (headless mode saves there). Returns once the changes still
    /// running are done ([`LAST_WRITES`] at most), so that the last save has them.
    pub fn serve_stdio(&self, mut after: impl FnMut()) -> std::io::Result<()> {
        self.serve(std::io::stdin().lock(), std::io::stdout().lock(), &mut after)
    }

    fn serve(&self, input: impl BufRead, stdout: impl Write, after: &mut dyn FnMut()) -> std::io::Result<()> {
        let r = self.serve_lines(input, stdout, after);
        if !self.jobs.settle(LAST_WRITES) {
            log::warn!(target: "mcp", "a change was still running at the end");
        }
        r
    }

    fn serve_lines(&self, input: impl BufRead, mut stdout: impl Write, after: &mut dyn FnMut()) -> std::io::Result<()> {
        for line in input.lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            let resp = match serde_json::from_str::<Value>(&line) {
                Ok(v) => self.handle(v),
                Err(e) => Some(
                    json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": e.to_string() } }),
                ),
            };
            after(); // before responding: saved even if the output is closed
            if let Some(r) = resp {
                writeln!(stdout, "{r}")?;
                stdout.flush()?;
            }
        }
        Ok(())
    }

    /// Starts the local HTTP endpoint (POST /mcp, JSON responses) in a background thread.
    /// Binds exclusively to 127.0.0.1 and requires `Authorization: Bearer <token>`.
    pub fn serve_http(
        self,
        port: u16,
        token: String,
    ) -> std::io::Result<(SocketAddr, std::thread::JoinHandle<()>)> {
        self.serve_http_until(
            port,
            token,
            Arc::new(AtomicBool::new(false)),
        )
    }

    /// Like [`serve_http`](Self::serve_http), but ends as soon as `stop` is set
    /// (the port is then free immediately).
    pub fn serve_http_until(
        mut self,
        port: u16,
        token: String,
        stop: Arc<AtomicBool>,
    ) -> std::io::Result<(SocketAddr, std::thread::JoinHandle<()>)> {
        // a port just freed by our own server can stay taken for a moment: a child process being
        // started elsewhere (fork before exec) still holds a copy of the old socket. Wait briefly.
        let mut tries = 0;
        let listener = loop {
            match TcpListener::bind(("127.0.0.1", port)) {
                Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && port != 0 && tries < 50 => {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                r => break r?,
            }
        };
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        self.stop = stop.clone();
        let handle = std::thread::Builder::new()
            .name("cl-mcp-http".into())
            .spawn(move || {
                let (mut turn, mut failing) = (Instant::now(), false);
                while !stop.load(Ordering::Relaxed) {
                    slow("no client was accepted for", turn, Duration::from_secs(1));
                    turn = Instant::now();
                    match listener.accept() {
                        Ok((stream, _)) => {
                            failing = false;
                            let _ = stream.set_nonblocking(false);
                            let srv = self.clone();
                            let token = token.clone();
                            // no thread to be had: this client is turned away, the next one is served
                            let r = std::thread::Builder::new().name("cl-mcp-call".into()).spawn(move || {
                                slow("a connection waited for its thread", turn, Duration::from_secs(1));
                                let end = stream.try_clone();
                                if let Err(e) = srv.http_connection(stream, &token) {
                                    slow(&format!("connection ended without an answer ({:?})", e.kind()), turn, Duration::from_secs(1));
                                }
                                // close in order: first FIN, then wait (bounded) until the
                                // client closes – closing immediately occasionally delivered RST under load
                                // instead of the already sent response
                                if let Ok(s) = end {
                                    let _ = s.shutdown(std::net::Shutdown::Write);
                                    let _ = std::io::copy(&mut (&s).take(64 * 1024), &mut std::io::sink());
                                }
                            });
                            if let Err(e) = r {
                                log::warn!(target: "mcp", "no thread for a connection: {:?}", e.kind());
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(std::time::Duration::from_millis(40))
                        }
                        Err(e) => {
                            // once per series, not 25 times a second
                            if !std::mem::replace(&mut failing, true) {
                                log::warn!(target: "mcp", "accepting failed: {:?}", e.kind());
                            }
                            std::thread::sleep(std::time::Duration::from_millis(40))
                        }
                    }
                }
                self.jobs.cancel_all();
            })?;
        Ok((addr, handle))
    }

    fn http_connection(&self, stream: TcpStream, token: &str) -> std::io::Result<()> {
        let came = Instant::now();
        stream.set_read_timeout(Some(std::time::Duration::from_secs(30)))?;
        // a client that takes no more of its answer must not keep the thread for good
        stream.set_write_timeout(Some(std::time::Duration::from_secs(60)))?;
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut out = stream;
        // read at most 64 KiB of headers before authentication (otherwise unbounded memory)
        let mut head = (&mut reader).take(64 * 1024);
        let mut request_line = String::new();
        head.read_line(&mut request_line)?;
        let mut parts = request_line.split_whitespace();
        let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        let (mut len, mut auth, mut origin, mut host) =
            (0usize, String::new(), None::<String>, String::new());
        let (mut complete, mut encoding, mut expects) = (false, None::<String>, false);
        let mut session = String::new();
        loop {
            let mut h = String::new();
            if head.read_line(&mut h)? == 0 {
                break;
            }
            if h == "\r\n" || h == "\n" {
                complete = true;
                break;
            }
            if let Some((k, v)) = h.split_once(':') {
                match k.trim().to_ascii_lowercase().as_str() {
                    "content-length" => len = v.trim().parse().unwrap_or(0),
                    "authorization" => auth = v.trim().to_string(),
                    "origin" => origin = Some(v.trim().to_string()),
                    "mcp-session-id" => session = v.trim().to_string(),
                    "host" => host = v.trim().to_ascii_lowercase(),
                    "transfer-encoding" => encoding = Some(v.trim().to_ascii_lowercase()),
                    "expect" => expects = v.trim().eq_ignore_ascii_case("100-continue"),
                    _ => {}
                }
            }
        }
        let reply = |out: &mut TcpStream, status: &str, body: &str| -> std::io::Result<()> {
            // In one piece: `write!` on the socket sends each part on its own, and the rest waits until
            // the client has confirmed the first. Where packets get lost, answers broke off there.
            out.write_all(format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes())
        };
        if !complete {
            return reply(&mut out, "431 Request Header Fields Too Large", "{}");
        }
        // before an error response read and discard the announced body (at most 8 MiB):
        // if the server closes with unread data, the system sends RST instead of FIN, and a
        // client that sends header and body separately sees a connection reset instead of 401/403.
        let mut fail = |out: &mut TcpStream, status: &str, body: &str| -> std::io::Result<()> {
            // whoever asked first (`Expect`) has not sent it and waits for this very answer
            if !expects {
                let _ = std::io::copy(&mut (&mut reader).take(len.min(MAX_BODY) as u64), &mut std::io::sink());
            }
            reply(out, status, body)
        };
        // protection against DNS rebinding: Host and Origin must be exactly localhost.
        if !local_authority(&host) {
            return fail(&mut out, "403 Forbidden", r#"{"error":"host"}"#);
        }
        if let Some(o) = origin {
            if !o.strip_prefix("http://").is_some_and(local_authority) {
                return fail(&mut out, "403 Forbidden", r#"{"error":"origin"}"#);
            }
        }
        if path != "/mcp" {
            return fail(&mut out, "404 Not Found", r#"{"error":"not found"}"#);
        }
        if auth != format!("Bearer {token}") {
            return fail(&mut out, "401 Unauthorized", r#"{"error":"token"}"#);
        }
        if method != "POST" {
            return fail(
                &mut out,
                "405 Method Not Allowed",
                r#"{"error":"POST only"}"#,
            );
        }
        if len > MAX_BODY {
            return reply(&mut out, "413 Payload Too Large", "{}");
        }
        if encoding.as_ref().is_some_and(|e| e != "chunked") {
            return reply(&mut out, "501 Not Implemented", r#"{"error":"transfer-encoding"}"#);
        }
        // two lengths that may differ
        if encoding.is_some() && len > 0 {
            return reply(&mut out, "400 Bad Request", r#"{"error":"length"}"#);
        }
        if expects {
            out.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
        }
        let body = if encoding.is_some() {
            read_chunked(&mut reader)
        } else {
            let mut b = vec![0; len];
            reader.read_exact(&mut b).map(|_| b)
        };
        let body = match body {
            Ok(b) => b,
            Err(e) => {
                let status = match e.kind() {
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => "408 Request Timeout",
                    std::io::ErrorKind::FileTooLarge => "413 Payload Too Large",
                    _ => "400 Bad Request",
                };
                return reply(&mut out, status, r#"{"error":"body"}"#);
            }
        };
        slow("a request took to arrive", came, Duration::from_secs(1));
        // stopped while it was arriving: token and rights may be old ones
        if self.stop.load(Ordering::Relaxed) {
            return reply(&mut out, "503 Service Unavailable", r#"{"error":"stopped"}"#);
        }
        // a new connection gets an id of its own and sends it with every call from then on
        let begins = |v: &Value| v["method"] == "initialize";
        let mut given = String::new();
        let mut answer = |v: Value| {
            let seated = self.hub.as_ref().map(|h| {
                let key = if begins(&v) { h.connect() } else { std::mem::take(&mut session) };
                if begins(&v) {
                    given = format!("Mcp-Session-Id: {key}\r\n");
                }
                let calls = |v: &Value| v["method"] == "tools/call";
                h.seat(self, &key, calls(&v) || v.as_array().is_some_and(|l| l.iter().any(calls)))
            });
            let srv = seated.as_ref().unwrap_or(self);
            let id = v.get("id").cloned().unwrap_or(Value::Null);
            // a panic would close the connection without a word
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| srv.handle(v)))
                .unwrap_or_else(|_| Some(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32603, "message": "Internal error" } })))
        };
        match serde_json::from_slice::<Value>(&body) {
            Ok(v) => match answer(v) {
                // the header goes with the status line
                Some(r) => reply(&mut out, format!("200 OK\r\n{given}").trim_end(), &r.to_string()),
                None => write!(
                    out,
                    "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                ),
            },
            Err(e) => reply(
                &mut out,
                "400 Bad Request",
                &json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":e.to_string()}})
                    .to_string(),
            ),
        }
    }
}

/// Largest request body
const MAX_BODY: usize = 8 * 1024 * 1024;

/// Body in pieces (`Transfer-Encoding: chunked`), as clients send it that do not know its length
fn read_chunked(r: &mut impl BufRead) -> std::io::Result<Vec<u8>> {
    fn bad() -> std::io::Error {
        std::io::ErrorKind::InvalidData.into()
    }
    fn line(r: &mut impl BufRead) -> std::io::Result<String> {
        let mut l = String::new();
        r.take(4096).read_line(&mut l)?;
        if l.ends_with('\n') { Ok(l.trim().to_string()) } else { Err(bad()) }
    }
    let mut body = Vec::new();
    loop {
        let l = line(r)?;
        let size = l.split(';').next().unwrap_or("").trim();
        if size.is_empty() || !size.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(bad());
        }
        // too large for a number is too large anyway
        let n = usize::from_str_radix(size, 16).unwrap_or(usize::MAX);
        if n > MAX_BODY - body.len() {
            return Err(std::io::ErrorKind::FileTooLarge.into());
        }
        if n == 0 {
            // headers may follow; they end with an empty line
            for _ in 0..64 {
                if line(r)?.is_empty() {
                    return Ok(body);
                }
            }
            return Err(bad());
        }
        let at = body.len();
        body.resize(at + n, 0);
        r.read_exact(&mut body[at..])?;
        if !line(r)?.is_empty() {
            return Err(bad());
        }
    }
}

/// `127.0.0.1` or `localhost`, optionally with `:<port>` – nothing else (no prefix match).
fn local_authority(a: &str) -> bool {
    let (host, port) = match a.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (a, None),
    };
    matches!(host, "127.0.0.1" | "localhost")
        && port.is_none_or(|p| (1..=5).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()))
}

/// Standard Base64 with padding
fn base64(data: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { ABC[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// Random token for the HTTP transport.
pub fn new_token() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{shown, TOOLS};

    /// Longest wait of a test for something that must come. Only what never comes takes this long: a
    /// busy build machine needs many seconds for calls that are done at once elsewhere.
    pub(crate) const LIMIT: std::time::Duration = std::time::Duration::from_secs(120);

    /// Its calls wait long enough to give the result and no job number, however slow the machine is
    pub(crate) fn server() -> McpServer {
        let mut s = McpServer::new(
            Arc::new(Mutex::new(Document::new(Project::new("MCP-Test")))),
            None,
        );
        s.patience = LIMIT;
        s
    }

    pub(crate) fn call(s: &McpServer, name: &str, args: Value) -> Value {
        let r = s.handle(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}})).unwrap();
        r["result"].clone()
    }

    #[test]
    fn stdio_reports_each_message_before_a_broken_line() {
        let s = server();
        let mut input = format!(
            "{}\n",
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"add_text","arguments":{"text":"Hello","start":0.0,"duration":2.0}}})
        )
        .into_bytes();
        input.extend(b"\xff\xfe\n"); // invalid UTF-8 ends the loop with an error
        let mut seen = Vec::new();
        let r = s.serve(&input[..], Vec::new(), &mut || seen.push(s.doc.lock().unwrap().revision()));
        assert!(r.is_err());
        assert_eq!(seen.len(), 1);
        assert_ne!(seen[0], 0, "the change was already there at the callback");
    }

    #[test]
    fn handshake_and_listing() {
        let s = server();
        let r = s
            .handle(json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-03-26","clientInfo":{"name":"test-client"}}}))
            .unwrap();
        assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(s.client_name(), "test-client");
        assert!(s
            .handle(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
            .is_none());
        let tools = s
            .handle(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}))
            .unwrap();
        let names: Vec<_> = tools["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect();
        assert!(names.contains(&"split_clip".to_string()));
        let unknown = s
            .handle(json!({"jsonrpc":"2.0","id":3,"method":"foo"}))
            .unwrap();
        assert_eq!(unknown["error"]["code"], -32601);
    }

    #[test]
    fn edit_via_tools_is_undoable_and_attributed() {
        let s = server();
        s.handle(json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"clientInfo":{"name":"test-client"}}}));
        let r = call(
            &s,
            "add_text",
            json!({"text":"Hello","start":0.0,"duration":4.0,"font_family":"Impact","uppercase":true}),
        );
        assert_eq!(r["isError"], false, "{r}");
        let clip = r["structuredContent"]["clip_id"]
            .as_str()
            .unwrap()
            .to_string();
        let r = call(&s, "split_clip", json!({"clip_id": clip, "at": 1.5}));
        assert_eq!(r["isError"], false, "{r}");
        let tl = call(&s, "list_timeline", json!({}));
        assert_eq!(
            tl["structuredContent"]["tracks"][0]["clips"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        let h = call(&s, "history", json!({}));
        assert_eq!(h["structuredContent"]["steps"][1]["source"]["name"], "test-client");
        assert_eq!(
            call(&s, "undo", json!({}))["structuredContent"]["undone"],
            "Split"
        );
        let r = call(&s, "set_format", json!({"aspect":"9:16","fps":"60"}));
        assert_eq!(r["structuredContent"]["width"], 1080);
        assert_eq!(r["structuredContent"]["height"], 1920);
        // errors come back as isError, not as protocol errors
        let r = call(&s, "split_clip", json!({"clip_id": clip, "at": 99.0}));
        assert_eq!(r["isError"], true);
        // raw EditOps
        let r = call(
            &s,
            "apply_ops",
            json!({"ops":[{"op":"rename","name":"Per MCP"}]}),
        );
        assert_eq!(r["isError"], false, "{r}");
        assert_eq!(s.doc.lock().unwrap().project().name, "Per MCP");
    }

    #[test]
    fn read_only_blocks_writes() {
        let mut s = server();
        s.read_only = true;
        let tools = s
            .handle(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}))
            .unwrap();
        assert!(tools["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["annotations"]["readOnlyHint"] == true));
        assert_eq!(
            call(&s, "add_text", json!({"text":"x","start":0,"duration":1}))["isError"],
            true
        );
    }

    /// Bug (window test of 0.19.1): on the start screen write tools answered "ok", but the
    /// changes went into a project nobody sees and were gone with the next project opened.
    #[test]
    fn writes_are_refused_while_no_project_is_open() {
        let s = server();
        s.closed.store(true, Ordering::Relaxed);
        let r = call(&s, "add_text", json!({"text":"x","start":0,"duration":1}));
        assert!(r["isError"] == true && r["content"][0]["text"] == "No project open", "{r}");
        assert_eq!(call(&s, "project_info", json!({}))["isError"], false);
        s.closed.store(false, Ordering::Relaxed);
        assert_eq!(call(&s, "add_text", json!({"text":"x","start":0,"duration":1}))["isError"], false);
    }

    #[test]
    fn http_transport_requires_token() {
        let _watch = watch();
        let srv = Http::start(server());
        let addr = srv.addr;
        // send in one piece (`write!` on the stream wrote in many small parts)
        let post = |auth: &str, body: &str| -> String {
            let req = format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: {auth}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", addr.port(), body.len());
            http(addr, req.as_bytes())
        };
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
        assert!(post("Bearer wrong", body).starts_with("HTTP/1.1 401"));
        let ok = post("Bearer secret", body);
        assert!(ok.starts_with("HTTP/1.1 200"), "{ok}");
        assert!(ok.contains(r#""result":{}"#));
        let raw = |req: &[u8]| -> String {
            let mut c = connect(addr);
            let _ = c.write_all(req);
            read_reply(&mut c)
        };
        let req = |host: &str, origin: &str| {
            format!("POST /mcp HTTP/1.1\r\nHost: {host}\r\n{origin}Authorization: Bearer secret\r\nContent-Length: {}\r\n\r\n{body}", body.len())
        };
        // DNS rebinding: foreign host
        assert!(raw(req("evil.com", "").as_bytes()).starts_with("HTTP/1.1 403"));
        // Origin only exact, no prefix
        assert!(raw(req("localhost", "Origin: http://localhost.evil.com\r\n").as_bytes()).starts_with("HTTP/1.1 403"));
        assert!(raw(req("localhost:9", "Origin: http://localhost:9\r\n").as_bytes()).starts_with("HTTP/1.1 200"));
        // a header section without end is not read beyond 64 KiB
        let mut big = b"POST /mcp HTTP/1.1\r\nX: ".to_vec();
        big.resize(64 * 1024, b'a'); // exactly the limit: the server reads everything, no RST
        assert!(raw(&big).starts_with("HTTP/1.1 431"));
    }

    #[test]
    fn local_authority_is_exact() {
        assert!(local_authority("127.0.0.1") && local_authority("localhost:8080"));
        for bad in ["localhost.evil.com", "127.0.0.1.evil", "localhost:", "localhost:80x", "x"] {
            assert!(!local_authority(bad), "{bad}");
        }
    }

    fn rpc(s: &McpServer, method: &str, params: Value) -> Value {
        s.handle(json!({"jsonrpc":"2.0","id":7,"method":method,"params":params})).unwrap()
    }

    /// HTTP endpoint for one test; stopped (port freed, thread joined) when dropped, also on panic.
    pub(crate) struct Http {
        pub addr: SocketAddr,
        stop: Arc<AtomicBool>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl Http {
        pub fn start(s: McpServer) -> Self {
            let stop = Arc::new(AtomicBool::new(false));
            let (addr, t) = s.serve_http_until(0, "secret".into(), stop.clone()).unwrap();
            Self { addr, stop, thread: Some(t) }
        }
    }

    impl Drop for Http {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }

    /// Ends the whole test run with a message if the test that holds it is not over after ten minutes:
    /// a wait nobody thought of must not keep a build machine busy for hours.
    pub(crate) struct Watch(#[allow(dead_code)] std::sync::mpsc::Sender<()>);

    pub(crate) fn watch() -> Watch {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let name = std::thread::current().name().unwrap_or("a test").to_string();
        std::thread::spawn(move || {
            if rx.recv_timeout(LIMIT * 5) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                // not `eprintln`: that would be kept back until the test ends
                let _ = writeln!(std::io::stderr(), "\n{name} hangs: not over after {:?}", LIMIT * 5);
                std::process::exit(101);
            }
        });
        Watch(tx)
    }

    /// Sets the flag at the end of its scope, also after a panic: a thread that runs until then would
    /// keep `std::thread::scope` waiting for good.
    pub(crate) struct Raise<'a>(pub &'a AtomicBool);

    impl Drop for Raise<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }

    /// Client socket with a read timeout: a server that never answers fails the test instead of hanging it.
    pub(crate) fn connect(addr: SocketAddr) -> TcpStream {
        // The system makes the connection before the server sees it, and gives up when its packets get
        // lost (seen on a machine that lost them even on 127.0.0.1): says nothing about the server
        let until = std::time::Instant::now() + LIMIT;
        let c = loop {
            match TcpStream::connect(addr) {
                Err(e) if e.kind() == std::io::ErrorKind::TimedOut && std::time::Instant::now() < until => {}
                r => break r.unwrap(),
            }
        };
        c.set_read_timeout(Some(LIMIT)).unwrap();
        c
    }

    /// Everything until the server closes; a reset counts as the end, a timeout fails.
    pub(crate) fn read_reply(c: &mut TcpStream) -> String {
        let (mut b, begun) = (Vec::new(), std::time::Instant::now());
        // `read_to_end` keeps what came before an error
        let r = c.read_to_end(&mut b);
        let s = String::from_utf8_lossy(&b).into_owned();
        if let Err(e) = r {
            // Windows says `TimedOut`, macOS and Linux `WouldBlock`
            let timeout = matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut);
            // sooner than the limit: the system gave the connection up because its packets got lost
            assert!(!timeout, "no answer after {:?} of {LIMIT:?} ({e}), got so far: {s:?}", begun.elapsed());
        }
        s
    }

    pub(crate) fn http(addr: SocketAddr, raw: &[u8]) -> String {
        let mut c = connect(addr);
        let _ = c.write_all(raw);
        let _ = c.shutdown(std::net::Shutdown::Write);
        read_reply(&mut c)
    }

    /// Client sends header and body separately, wrong token: the 401 arrives (the server reads the
    /// body first, otherwise the connection breaks with RST and the response is lost).
    #[test]
    fn error_reply_arrives_when_body_follows_the_head() {
        let _watch = watch();
        let srv = Http::start(server());
        let addr = srv.addr;
        let body = vec![b' '; 1 << 20];
        for (host, auth, want) in [("localhost", "Bearer wrong", "HTTP/1.1 401"), ("evil.com", "Bearer secret", "HTTP/1.1 403")] {
            let mut c = connect(addr);
            let head = format!("POST /mcp HTTP/1.1\r\nHost: {host}\r\nAuthorization: {auth}\r\nContent-Length: {}\r\n\r\n", body.len());
            c.write_all(head.as_bytes()).unwrap();
            let _ = c.write_all(&body);
            let mut s = String::new();
            c.read_to_string(&mut s).unwrap_or_else(|e| panic!("{host}: {e} {s:?}"));
            assert!(s.starts_with(want), "{s}");
        }
    }

    #[test]
    fn token_must_match_exactly() {
        let _watch = watch();
        let srv = Http::start(server());
        let addr = srv.addr;
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
        let req = |auth: Option<&str>| {
            let a = auth.map(|a| format!("Authorization: {a}\r\n")).unwrap_or_default();
            format!("POST /mcp HTTP/1.1\r\nHost: localhost\r\n{a}Content-Length: {}\r\n\r\n{body}", body.len())
        };
        for bad in [None, Some(""), Some("Bearer"), Some("Bearer "), Some("Basic secret"), Some("bearer secret"), Some("Bearer secret2"), Some("Bearer secretx"), Some("Bearer secre")] {
            assert!(http(addr, req(bad).as_bytes()).starts_with("HTTP/1.1 401"), "{bad:?}");
        }
        assert!(http(addr, req(Some("Bearer secret")).as_bytes()).starts_with("HTTP/1.1 200"));
        // wrong method/path
        let get = "GET /mcp HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer secret\r\n\r\n";
        assert!(http(addr, get.as_bytes()).starts_with("HTTP/1.1 405"));
        let other = format!("POST /mcp/x HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer secret\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        assert!(http(addr, other.as_bytes()).starts_with("HTTP/1.1 404"));
        // an oversized request is rejected without reading the body
        let huge = "POST /mcp HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer secret\r\nContent-Length: 999999999999\r\n\r\n";
        assert!(http(addr, huge.as_bytes()).starts_with("HTTP/1.1 413"));
        // broken JSON → 400 with parse error
        let junk = "POST /mcp HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer secret\r\nContent-Length: 5\r\n\r\n{\"a\":";
        let r = http(addr, junk.as_bytes());
        assert!(r.starts_with("HTTP/1.1 400") && r.contains("-32700"), "{r}");
        // garbage instead of HTTP
        assert!(!http(addr, b"\x00\xff\xfe garbage\r\n\r\n").starts_with("HTTP/1.1 200"));
        // an empty request is an incomplete header section
        let empty = http(addr, b"");
        assert!(empty.starts_with("HTTP/1.1 431"), "{empty:?}");
        // the server is still alive
        assert!(http(addr, req(Some("Bearer secret")).as_bytes()).starts_with("HTTP/1.1 200"));
    }

    #[test]
    fn read_only_rejects_every_write_tool() {
        let mut s = server();
        s.read_only = true;
        let before = s.doc.lock().unwrap().project().clone();
        for t in TOOLS.iter() {
            let r = call(&s, t.name, json!({"text":"x","start":0,"duration":1,"path":"x","ops":[{"op":"rename","name":"x"}]}));
            if t.write {
                assert_eq!(r["isError"], true, "{}", t.name);
                assert!(r["content"][0]["text"].as_str().unwrap().contains("read only"), "{}", t.name);
            } else {
                // reading may fail for want of a clip or permission, never because of read only
                assert!(!r.to_string().contains("read only"), "{}: {r}", t.name);
            }
        }
        assert_eq!(s.doc.lock().unwrap().project(), &before);
        assert_eq!(s.doc.lock().unwrap().undo_entries().len(), 0);
    }

    /// Labels reach the client as shown in the window: without the translator context after `~`
    #[test]
    fn history_labels_without_context() {
        let id = cl_core::MediaId::new();
        let mut p = Project::new("MCP-Test");
        p.media.push(serde_json::from_value(json!({
            "id": id, "path": "a.mp4", "kind": "Video", "duration": 1000000,
            "width": 2, "height": 2, "fps": null, "has_audio": false, "video_codec": null, "audio_codec": null
        })).unwrap());
        let s = McpServer::new(Arc::new(Mutex::new(Document::new(p))), None);
        s.doc.lock().unwrap().apply(EditOp::RelinkMedia { media: id, path: "b.mp4".into() }, cl_core::OpSource::Ui).unwrap();
        assert_eq!(call(&s, "history", json!({}))["structuredContent"]["steps"][0]["label"], "Relink media");
        assert_eq!(call(&s, "undo", json!({"include_user":true}))["structuredContent"]["undone"], "Relink media");
        assert_eq!(call(&s, "redo", json!({"include_user":true}))["structuredContent"]["redone"], "Relink media");
        assert_eq!(shown("Track~verb"), "Track");
    }

    #[test]
    fn bare_object_and_fps_text() {
        let s = server();
        let r = s.handle(json!({})).unwrap();
        assert!(r["error"]["code"] == -32600 && r["id"].is_null(), "{r}");
        let tools = rpc(&s, "tools/list", json!({}));
        let fmt = tools["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "set_format").unwrap();
        assert!(fmt["inputSchema"]["properties"]["fps"]["description"].as_str().unwrap().starts_with("e.g."), "{fmt}");
    }

    #[test]
    fn broken_json_rpc_messages() {
        let s = server();
        // without method, with ID
        assert_eq!(s.handle(json!({"jsonrpc":"2.0","id":1})).unwrap()["error"]["code"], -32600);
        // no response to notifications, not even in a batch
        assert!(s.handle(json!([{"jsonrpc":"2.0","method":"ping"}])).is_none());
        let b = s.handle(json!([{"jsonrpc":"2.0","id":1,"method":"ping"}, {"jsonrpc":"2.0","method":"x"}, {"jsonrpc":"2.0","id":2,"method":"nope"}])).unwrap();
        assert_eq!(b.as_array().unwrap().len(), 2);
        // bug (window test of 0.19.1): `[1,2,3]`, `5` and `[]` got no answer, the client waited forever
        let b = s.handle(json!([1, 2, 3])).unwrap();
        assert!(b.as_array().unwrap().len() == 3 && b[0]["error"]["code"] == -32600 && b[0]["id"].is_null(), "{b}");
        for m in [json!(5), json!("x"), json!(null), json!([])] {
            assert_eq!(s.handle(m).unwrap()["error"]["code"], -32600);
        }
        // wrong types: no panic
        for m in [json!(5), json!("x"), json!(null), json!([]), json!({"id":{"a":1},"method":5}), json!({"id":1,"method":"tools/call","params":5}), json!({"id":1,"method":"tools/call","params":{"name":7,"arguments":"x"}})] {
            let _ = s.handle(m);
        }
        let r = rpc(&s, "tools/call", json!({"name":"there_it_not"}));
        assert_eq!(r["result"]["isError"], true);
        assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("Unknown tool"));
        assert_eq!(rpc(&s, "resources/read", json!({"uri":"project://secret"}))["error"]["code"], -32002);
        assert!(rpc(&s, "resources/read", json!({"uri":"project://current"}))["result"]["contents"][0]["text"].as_str().is_some());
        // deep nesting in the batch
        let mut deep = json!({"jsonrpc":"2.0","id":1,"method":"ping"});
        for _ in 0..50 {
            deep = json!([deep]);
        }
        assert!(s.handle(deep).is_some());
        // unknown protocol version → newest supported
        assert_eq!(rpc(&s, "initialize", json!({"protocolVersion":"1999-01-01"}))["result"]["protocolVersion"], SUPPORTED_PROTOCOLS[0]);
    }

    #[test]
    fn out_of_range_values_are_rejected_or_clamped() {
        let s = server();
        for args in [
            json!({"text":"x","start":0,"duration":0}),
            json!({"text":"x","start":0,"duration":-1}),
            json!({"text":"x","start":1e300,"duration":1}),
            json!({"text":"x","start":0,"duration":1e300}),
            json!({"text":"x","start":"0","duration":1}),
            json!({"text":"x","duration":1}),
        ] {
            assert_eq!(call(&s, "add_text", args.clone())["isError"], true, "{args}");
        }
        assert_eq!(s.doc.lock().unwrap().undo_entries().len(), 0);
        // negative start → 0; bug: font size 0/negative/huge was accepted
        for (size, want) in [(-5.0, 8.0), (0.0, 8.0), (1e9, 600.0), (72.0, 72.0)] {
            let r = call(&s, "add_text", json!({"text":"🎬 שלום","start":-3,"duration":1,"size":size}));
            assert_eq!(r["isError"], false, "{r}");
            let id: ClipId = r["structuredContent"]["clip_id"].as_str().unwrap().parse().unwrap();
            let doc = s.doc.lock().unwrap();
            let (_, c) = doc.project().find_clip(id).unwrap();
            assert_eq!(c.start, Time::ZERO);
            let ClipContent::Text(st) = &c.content else { panic!() };
            assert_eq!(st.size, want, "{size}");
        }
        for args in [json!({"width":8,"height":100}), json!({"width":20000,"height":100}), json!({"aspect":"7:3"}), json!({"fps":"0"}), json!({"fps":"500"}), json!({"fps":"abc"}), json!({"fps":"NaN"})] {
            assert_eq!(call(&s, "set_format", args.clone())["isError"], true, "{args}");
        }
        let r = call(&s, "set_format", json!({"width":1001,"height":721,"fps":"23.976"}));
        assert_eq!((r["structuredContent"]["width"].as_u64(), r["structuredContent"]["height"].as_u64()), (Some(1000), Some(720)));
        assert_eq!(s.doc.lock().unwrap().project().settings.fps, Rational::new(24000, 1001));
        // raw ops with infinite numbers (f32 overflow) change nothing
        let clip = s.doc.lock().unwrap().project().timeline.tracks[0].clips[0].id;
        let r = call(&s, "apply_ops", json!({"ops":[{"op":"set_transform","clip":clip.to_string(),"transform":{"x":1e300,"y":0,"scale":1,"rotation_deg":0}}]}));
        assert_eq!(r["isError"], true, "{r}");
        let json = s.doc.lock().unwrap().project().to_json();
        assert!(Project::from_json(&json).is_ok());
        // a broken op in the middle of the list: nothing stays (all or nothing), the error names the number
        let none = "00000000-0000-4000-8000-000000000001";
        for bad in [json!({"op":"zaubern"}), json!({"op":"remove_clip","clip":none})] {
            let before = s.doc.lock().unwrap().project().clone();
            let r = call(&s, "apply_ops", json!({"ops":[{"op":"rename","name":"A"}, bad]}));
            assert!(r["content"][0]["text"].as_str().unwrap().starts_with("Op 1"), "{r}");
            assert_eq!(s.doc.lock().unwrap().project(), &before);
        }
        assert_eq!(call(&s, "apply_ops", json!({"ops":"x"}))["isError"], true);
        // bug: any file could be added as project font and was then copied into the archive
        let font = json!({"op":"add_project_font","path":"C:/Users/x/.ssh/id_ed25519"});
        for ops in [json!([font]), json!([{"op":"batch","label":"x","ops":[font]}])] {
            let r = call(&s, "apply_ops", json!({"ops":ops}));
            assert_eq!(r["isError"], true, "{r}");
        }
        assert!(s.doc.lock().unwrap().project().project_fonts.is_empty());
    }

    /// Compound clips through raw ops: create and dissolve go through `apply_ops` (one step each),
    /// the timeline names the compound, and its render path cannot be pointed at another file.
    #[test]
    fn compound_ops_pass_and_render_path_stays_its_own() {
        let s = server();
        let text = |at: f64| json!({"op":"add_clip","track":null,"clip":serde_json::to_value(Clip::new(ClipContent::Text(TextStyle::default()), Time::from_secs_f64(at), Time::from_secs_f64(1.0))).unwrap()});
        assert_eq!(call(&s, "apply_ops", json!({"ops":[text(0.0), text(2.0)]}))["isError"], false);
        let ids: Vec<String> = s.doc.lock().unwrap().project().timeline.tracks.iter().flat_map(|t| &t.clips).map(|c| c.id.to_string()).collect();
        let r = call(&s, "apply_ops", json!({"ops":[{"op":"create_compound","clips":ids,"name":"Scene"}]}));
        assert_eq!(r["isError"], false, "{r}");
        let tl = call(&s, "list_timeline", json!({}));
        assert!(tl.to_string().contains("\"label\":\"Scene\""), "{tl}");
        let (media, path, clip) = {
            let d = s.doc.lock().unwrap();
            let p = d.project();
            let m = &p.media[0];
            (m.id, m.path.clone(), p.timeline.tracks.iter().flat_map(|t| &t.clips).next().unwrap().id)
        };
        assert!(cl_core::is_compound_path(&path));
        // inside: project_info names the open compound
        let seq = s.doc.lock().unwrap().project().sequences[0].id;
        assert!(s.doc.lock().unwrap().enter(seq));
        assert_eq!(call(&s, "project_info", json!({}))["structuredContent"]["open"], json!(["Scene"]));
        assert!(s.doc.lock().unwrap().leave());
        let r = call(&s, "apply_ops", json!({"ops":[{"op":"relink_media","media":media.to_string(),"path":"C:/Users/x/private.mov"}]}));
        assert_eq!(r["isError"], true, "{r}");
        assert_eq!(s.doc.lock().unwrap().project().media[0].path, path);
        let r = call(&s, "apply_ops", json!({"ops":[{"op":"dissolve_compound","clip":clip.to_string()}]}));
        assert_eq!(r["isError"], false, "{r}");
        assert!(s.doc.lock().unwrap().project().sequences.is_empty());
        // two texts in one call are one step now
        assert_eq!(s.doc.lock().unwrap().undo_entries().len(), 3);
    }

    /// Slower than its gap allows: the answer names the new track, for one clip and for several
    #[test]
    fn a_slowed_clip_says_which_track_it_went_to() {
        let s = server();
        let t = Time::from_secs_f64;
        let m = MediaRef { id: MediaId::new(), path: "a.mp4".into(), kind: MediaKind::Video, duration: t(100.0), width: 1920, height: 1080, fps: None, has_audio: true, audio_streams: 1, video_codec: None, audio_codec: None, has_alpha: false };
        let id = m.id.to_string();
        s.doc.lock().unwrap().apply(EditOp::ImportMedia { media: m }, OpSource::Ui).unwrap();
        let ids: Vec<Value> = (0..4).map(|i| call(&s, "add_media_clip", json!({"media_id": id, "duration": 4, "start": i * 4}))["structuredContent"]["clip_id"].clone()).collect();
        let place = |id: &Value| {
            let d = s.doc.lock().unwrap();
            let (t, c) = d.project().find_clip(id.as_str().unwrap().parse().unwrap()).unwrap();
            (t.main, t.id.to_string(), c.start.as_secs_f64())
        };
        // the last one has room
        let r = call(&s, "set_clip", json!({"clip_id": ids[3], "speed": 0.5}))["structuredContent"].clone();
        assert!(r.get("note").is_none() && place(&ids[3]).0, "{r}");
        let r = call(&s, "set_clip", json!({"clip_id": ids[2], "speed": 0.5, "volume_db": -3}))["structuredContent"].clone();
        let at = place(&ids[2]);
        assert!(r["note"].is_string() && !at.0 && r["track_id"] == at.1.as_str() && r["start"] == 8.0, "{r}");
        // several with other properties in between: each keeps the start it had
        let r = call(&s, "set_clip", json!({"clip_ids": [ids[0], ids[1]], "speed": 0.5, "volume_db": -3}))["structuredContent"]["clips"].clone();
        for i in 0..2 {
            assert_eq!((&r[i]["clip_id"], &r[i]["start"], place(&ids[i]).2), (&ids[i], &json!(i as f64 * 4.0), i as f64 * 4.0), "{r}");
            assert!(r[i]["note"].is_string() && r[i]["track_id"] == place(&ids[i]).1.as_str(), "{r}");
        }
    }

    /// Speeds in a row in apply_ops count as set together: any order, each clip keeps its start; the
    /// results still name each op's own outcome and an error its own op
    #[test]
    fn speeds_in_apply_ops_are_set_together() {
        let s = server();
        let t = Time::from_secs_f64;
        let m = MediaRef { id: MediaId::new(), path: "a.mp4".into(), kind: MediaKind::Video, duration: t(100.0), width: 1920, height: 1080, fps: None, has_audio: true, audio_streams: 1, video_codec: None, audio_codec: None, has_alpha: false };
        let id = m.id.to_string();
        s.doc.lock().unwrap().apply(EditOp::ImportMedia { media: m }, OpSource::Ui).unwrap();
        let ids: Vec<ClipId> = (0..3).map(|i| call(&s, "add_media_clip", json!({"media_id": id, "duration": 4, "start": i * 4}))["structuredContent"]["clip_id"].as_str().unwrap().parse().unwrap()).collect();
        let speed = |clip| serde_json::to_value(EditOp::SetSpeed { clip, speed: 0.5 }).unwrap();
        let volume = serde_json::to_value(EditOp::SetVolume { clip: ids[2], volume_db: -3.0 }).unwrap();
        let before = s.doc.lock().unwrap().project().clone();
        let r = call(&s, "apply_ops", json!({"ops": [volume, speed(ids[0]), speed(ClipId::new()), speed(ids[1])]}));
        assert!(r["isError"] == true && r.to_string().contains("Op 2:"), "{r}");
        assert_eq!(s.doc.lock().unwrap().project(), &before);
        let r = call(&s, "apply_ops", json!({"ops": [volume, speed(ids[0]), speed(ids[1]), speed(ids[2])]}));
        let d = s.doc.lock().unwrap();
        let out = &r["structuredContent"]["results"];
        assert_eq!(out.as_array().map(Vec::len), Some(4), "{r}");
        for i in 0..2 {
            let (t0, c) = d.project().find_clip(ids[i]).unwrap();
            assert_eq!(c.start, t(i as f64 * 4.0), "clip {i}");
            assert_eq!(out[i + 1], serde_json::to_value(OpOutput::Track(t0.id)).unwrap());
        }
        assert_eq!(out[3], serde_json::to_value(OpOutput::None).unwrap());
    }

    /// The core lets audio be longer than its file; a new clip still ends with it
    #[test]
    fn a_new_audio_clip_ends_with_its_file() {
        let s = server();
        let t = Time::from_secs_f64;
        let m = MediaRef { id: MediaId::new(), path: "a.wav".into(), kind: MediaKind::Audio, duration: t(8.0), width: 0, height: 0, fps: None, has_audio: true, audio_streams: 1, video_codec: None, audio_codec: None, has_alpha: false };
        let id = m.id.to_string();
        s.doc.lock().unwrap().apply(EditOp::ImportMedia { media: m }, OpSource::Ui).unwrap();
        for (source_in, want) in [(0.0, 8.0), (3.0, 5.0)] {
            let r = call(&s, "add_media_clip", json!({"media_id": id, "duration": 500, "source_in": source_in}));
            assert_eq!(r["isError"], false, "{r}");
            let c: ClipId = r["structuredContent"]["clip_id"].as_str().unwrap().parse().unwrap();
            assert_eq!(s.doc.lock().unwrap().project().find_clip(c).unwrap().1.duration, t(want));
        }
    }

    #[test]
    fn every_tool_once() {
        let s = server();
        assert_eq!(call(&s, "project_info", json!({}))["structuredContent"]["clips"], 0);
        assert_eq!(call(&s, "list_media", json!({}))["structuredContent"], json!({"media":[]}));
        assert_eq!(call(&s, "list_fonts", json!({}))["structuredContent"], json!({"fonts":[]}));
        assert_eq!(call(&s, "list_timeline", json!({}))["structuredContent"]["tracks"], json!([]));
        assert_eq!(call(&s, "history", json!({}))["structuredContent"], json!({"steps":[]}));
        assert_eq!(call(&s, "undo", json!({}))["isError"], true);
        assert_eq!(call(&s, "redo", json!({}))["isError"], true);
        assert_eq!(call(&s, "import_media", json!({"path":"C:/does/not/exist.mp4"}))["isError"], true);
        assert_eq!(call(&s, "import_media", json!({}))["isError"], true);
        assert_eq!(call(&s, "add_media_clip", json!({"media_id":"none-id"}))["isError"], true);
        assert_eq!(call(&s, "add_media_clip", json!({"media_id":MediaId::new().to_string()}))["isError"], true);
        let id = call(&s, "add_text", json!({"text":"a","start":0,"duration":2}))["structuredContent"]["clip_id"].clone();
        assert_eq!(call(&s, "trim_clip", json!({"clip_id":id,"edge":"middle","to":1}))["isError"], true);
        assert_eq!(call(&s, "trim_clip", json!({"clip_id":id,"edge":"end","to":1}))["isError"], false);
        assert_eq!(call(&s, "delete_clip", json!({"clip_id":id}))["isError"], false);
        assert_eq!(call(&s, "delete_clip", json!({"clip_id":id}))["isError"], true);
        assert_eq!(call(&s, "undo", json!({}))["structuredContent"]["undone"], "Delete clip");
        assert_eq!(call(&s, "redo", json!({}))["structuredContent"]["redone"], "Delete clip");
        if !cl_media::test_tools() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let v = dir.path().join("Ä b 🎬.mp4");
        assert!(cl_media::ffmpeg_command().unwrap()
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=160x90:r=25:d=1", "-threads", "2", "-pix_fmt", "yuv420p"])
            .arg(&v).status().unwrap().success());
        let r = call(&s, "import_media", json!({"path": v}));
        assert_eq!(r["isError"], false, "{r}");
        let mid = r["structuredContent"]["media_id"].clone();
        let r = call(&s, "add_media_clip", json!({"media_id": mid}));
        assert_eq!(r["isError"], false, "{r}");
        let info = call(&s, "project_info", json!({}));
        assert!((info["structuredContent"]["duration"].as_f64().unwrap() - 1.0).abs() < 0.1, "{info}");
        assert_eq!(call(&s, "list_media", json!({}))["structuredContent"]["media"][0]["kind"], "Video");
    }
}
