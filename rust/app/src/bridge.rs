//! The bridge for Claude desktop: `magic-mirror --claude-bridge`. Claude desktop runs its local
//! MCP servers as programs it starts itself and talks to over their stdin and stdout (one JSON-RPC
//! message per line); it can't use the app's address (connect.rs) directly. So Claude desktop's
//! `claude_desktop_config.json` starts this executable with the flag, and the bridge passes tool
//! calls on to the app's server at `http://127.0.0.1:8791/mcp`.
//!
//! Claude desktop starts the bridge when it starts, usually before Magic Mirror is open, and reads
//! the tool list once: so the bridge answers `initialize`, `ping` and `tools/list` itself (the
//! same answers as the server, from the same functions), and connects to the app only for a tool
//! call, again after the app was closed and opened. A call while the app isn't serving gets a
//! tool result that says so. Nothing but JSON lines goes to stdout; notes go to stderr (Claude
//! desktop keeps them in its MCP log). No window, no GPU: it starts at once and stays small.

use crate::connect;
use crate::tools;
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The flag that runs the bridge instead of the app.
pub const FLAG: &str = "--claude-bridge";

/// What a tool call gets while nothing listens at the address. The server is either not running
/// (the app is closed) or switched off: from here the two look the same.
pub const CLOSED: &str = "Magic Mirror isn't open on this PC, or it is open but 'Claude apps' is switched off in its History panel. Ask the user to start Magic Mirror (or switch 'Claude apps' on), then try again.";

/// Run the bridge on this process's stdin and stdout until stdin ends.
pub fn main() {
    note(&format!("Magic Mirror {} bridge for Claude desktop: tool calls go to {}", env!("CARGO_PKG_VERSION"), connect::address(connect::PORT)));
    let stdin = std::io::stdin();
    run(stdin.lock(), std::io::stdout(), connect::address(connect::PORT));
}

/// A line for Claude desktop's log (stderr). Never fails, even with no stderr at all.
fn note(s: &str) {
    let mut e = std::io::stderr().lock();
    let _ = writeln!(e, "magic-mirror bridge: {s}");
    let _ = e.flush();
}

/// One message on its own line (serde_json's compact form has no newlines in it).
fn send<W: Write>(out: &Mutex<W>, v: &Value) {
    let mut o = out.lock().unwrap_or_else(|e| e.into_inner());
    let _ = writeln!(o, "{v}");
    let _ = o.flush();
}

fn error(id: Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// Read messages until stdin ends; answers go to `out`. Tool calls run on threads of their own,
/// so a ping or another call isn't held up by a long render; the bridge waits for them before it
/// returns.
pub fn run<R: BufRead, W: Write + Send + 'static>(mut input: R, out: W, endpoint: String) {
    let out = Arc::new(Mutex::new(out));
    let bridge = Arc::new(Bridge::new(endpoint));
    let mut calls = vec![];
    let mut line = vec![];
    loop {
        line.clear();
        match input.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let msg: Value = match std::str::from_utf8(&line).ok().map(str::trim).filter(|t| !t.is_empty()).map(serde_json::from_str) {
            None if line.iter().all(u8::is_ascii_whitespace) => continue,
            Some(Ok(v)) => v,
            _ => {
                send(&out, &error(Value::Null, -32700, "Parse error"));
                continue;
            }
        };
        let forwards = match &msg {
            Value::Array(b) => b.iter().any(|m| m["method"] == "tools/call"),
            m => m["method"] == "tools/call",
        };
        let (bridge, out2) = (bridge.clone(), out.clone());
        let answer = move || {
            if let Some(v) = bridge.handle_line(&msg) {
                send(&out2, &v);
            }
        };
        if forwards {
            calls.push(std::thread::spawn(answer));
            calls.retain(|t| !t.is_finished());
        } else {
            answer();
        }
    }
    for t in calls {
        let _ = t.join();
    }
}

/// How a request to the app went.
enum Posted {
    /// Its answer (Null for a notification's 202).
    Answer(Value, Option<String>),
    /// The app doesn't know our session: it was restarted since.
    UnknownSession,
    /// Nothing listens: the app is closed or not serving.
    Closed,
    /// It went wrong after the request may have reached the app.
    Failed(String),
}

pub struct Bridge {
    endpoint: String,
    agent: ureq::Agent,
    /// The app's session for us, once connected.
    session: Mutex<Option<String>>,
    /// Claude desktop's own initialize params (its clientInfo goes on to the app, so the History
    /// panel says which Claude app made a step).
    client: Mutex<Value>,
}

impl Bridge {
    pub fn new(endpoint: String) -> Self {
        // Long reads: render_preview, open_file and import_file on big scenes take minutes. The
        // server gives up after connect::CALL_WAIT, so wait a little longer than that.
        // No kept-alive connections: one left from an app that has since closed would fail as
        // "lost touch" instead of "isn't open". A new connection on this PC costs nothing.
        let agent = ureq::AgentBuilder::new().max_idle_connections(0).timeout_connect(Duration::from_secs(3)).timeout_read(connect::CALL_WAIT + Duration::from_secs(30)).timeout_write(Duration::from_secs(60)).build();
        Bridge { endpoint, agent, session: Mutex::new(None), client: Mutex::new(Value::Null) }
    }

    /// One line's message or batch: its answer, if it gets one.
    pub fn handle_line(&self, msg: &Value) -> Option<Value> {
        match msg {
            Value::Array(b) if b.is_empty() => Some(error(Value::Null, -32600, "Invalid Request: empty batch")),
            Value::Array(b) => {
                let out: Vec<Value> = b.iter().filter_map(|m| self.handle(m)).collect();
                (!out.is_empty()).then_some(Value::Array(out))
            }
            m => self.handle(m),
        }
    }

    /// One message: requests get an answer; notifications and responses don't.
    pub fn handle(&self, msg: &Value) -> Option<Value> {
        let Some(obj) = msg.as_object() else {
            return Some(error(Value::Null, -32600, "Invalid Request"));
        };
        let id = obj.get("id").cloned();
        let Some(method) = obj.get("method").and_then(Value::as_str) else {
            // A response to a request of ours (we make none), or not JSON-RPC at all.
            return match id {
                Some(_) if obj.contains_key("result") || obj.contains_key("error") => None,
                id => Some(error(id.unwrap_or(Value::Null), -32600, "Invalid Request")),
            };
        };
        // Notifications (initialized, cancelled, …) need nothing from the app.
        let id = id?;
        let reply = |result: Value| Some(json!({ "jsonrpc": "2.0", "id": id.clone(), "result": result }));
        match method {
            "initialize" => {
                let params = msg.get("params").cloned().unwrap_or(Value::Null);
                let r = connect::initialize_result(&params);
                *self.client.lock().unwrap() = params;
                // A new client session: the app hears its name on the next call.
                *self.session.lock().unwrap() = None;
                reply(r)
            }
            "ping" => reply(json!({})),
            "tools/list" => reply(json!({ "tools": tools::defs() })),
            "tools/call" => {
                let name = msg["params"]["name"].as_str().unwrap_or("");
                if !tools::defs().as_array().unwrap().iter().any(|d| d["name"] == name) {
                    return Some(error(id, -32602, &format!("Unknown tool {name}")));
                }
                Some(self.call(msg, id, name))
            }
            m => Some(error(id, -32601, &format!("Method not found: {m}"))),
        }
    }

    fn post(&self, body: &Value, session: Option<&str>) -> Posted {
        let mut req = self.agent.post(&self.endpoint).set("Content-Type", "application/json").set("Accept", "application/json, text/event-stream").set(connect::BRIDGE_HEADER, "1");
        if let Some(s) = session {
            req = req.set("Mcp-Session-Id", s);
        }
        match req.send_string(&body.to_string()) {
            Ok(r) => {
                let sid = r.header("Mcp-Session-Id").map(String::from);
                let text = r.into_string().unwrap_or_default();
                if text.trim().is_empty() {
                    return Posted::Answer(Value::Null, sid);
                }
                match serde_json::from_str(&text) {
                    Ok(v) => Posted::Answer(v, sid),
                    Err(e) => Posted::Failed(format!("unreadable answer ({e})")),
                }
            }
            Err(ureq::Error::Status(404, _)) if session.is_some() => Posted::UnknownSession,
            Err(ureq::Error::Status(code, r)) => Posted::Failed(format!("HTTP {code} {}", r.status_text())),
            Err(ureq::Error::Transport(t)) if t.kind() == ureq::ErrorKind::ConnectionFailed => Posted::Closed,
            Err(ureq::Error::Transport(t)) => Posted::Failed(t.to_string()),
        }
    }

    /// Our session with the app, connecting (initialize, then initialized) when there is none.
    fn session(&self) -> Result<String, Posted> {
        let mut s = self.session.lock().unwrap();
        if let Some(s) = s.as_ref() {
            return Ok(s.clone());
        }
        let client = self.client.lock().unwrap().clone();
        let params = json!({
            "protocolVersion": client["protocolVersion"].as_str().unwrap_or("2025-06-18"),
            "capabilities": {},
            "clientInfo": if client["clientInfo"].is_object() { client["clientInfo"].clone() } else { json!({ "name": "claude-desktop-bridge", "version": env!("CARGO_PKG_VERSION") }) },
        });
        match self.post(&json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": params }), None) {
            Posted::Answer(_, Some(sid)) => {
                let _ = self.post(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }), Some(&sid));
                note("connected to Magic Mirror");
                *s = Some(sid.clone());
                Ok(sid)
            }
            Posted::Answer(..) => Err(Posted::Failed("no session from the app".into())),
            other => Err(other),
        }
    }

    fn forget(&self, sid: &str) {
        let mut s = self.session.lock().unwrap();
        if s.as_deref() == Some(sid) {
            *s = None;
        }
    }

    /// Pass a tool call on to the app; its answer comes back as it is (images and all), under
    /// Claude desktop's id. A call is sent again only when the app said it never ran it (the app
    /// was restarted and didn't know our session).
    fn call(&self, msg: &Value, id: Value, name: &str) -> Value {
        let result = |r: Value| json!({ "jsonrpc": "2.0", "id": id.clone(), "result": r });
        for _ in 0..2 {
            let sid = match self.session() {
                Ok(s) => s,
                Err(Posted::Closed) => return result(tools::error(CLOSED)),
                Err(Posted::Failed(e)) => return result(tools::error(format!("Couldn't reach Magic Mirror: {e}"))),
                Err(_) => continue,
            };
            match self.post(msg, Some(&sid)) {
                Posted::Answer(mut v, _) if v.get("result").is_some() || v.get("error").is_some() => {
                    v["id"] = id;
                    return v;
                }
                Posted::Answer(..) => return error(id, -32603, "Magic Mirror gave no answer"),
                Posted::UnknownSession => {
                    note("Magic Mirror was restarted: connecting again");
                    self.forget(&sid);
                }
                Posted::Closed => {
                    self.forget(&sid);
                    return result(tools::error(CLOSED));
                }
                Posted::Failed(e) => {
                    note(&format!("{name}: {e}"));
                    self.forget(&sid);
                    return result(tools::error(format!("Lost touch with Magic Mirror during {name} ({e}). It may have been done anyway: look at the scene before trying again.")));
                }
            }
        }
        result(tools::error("Couldn't connect to Magic Mirror."))
    }
}

/// The entry for Claude desktop's `mcpServers`: this executable, with the flag.
pub fn desktop_entry(exe: &std::path::Path) -> Value {
    json!({ "command": exe.to_string_lossy(), "args": [FLAG] })
}

/// The whole `claude_desktop_config.json` for an empty file (JSON escapes the path's backslashes).
pub fn desktop_config(exe: &std::path::Path) -> String {
    serde_json::to_string_pretty(&json!({ "mcpServers": { "magic-mirror": desktop_entry(exe) } })).unwrap()
}

/// Just the `"magic-mirror": {…}` part, to paste inside an existing `"mcpServers"`.
pub fn desktop_config_entry(exe: &std::path::Path) -> String {
    let entry = serde_json::to_string_pretty(&desktop_entry(exe)).unwrap();
    format!("\"magic-mirror\": {entry}")
}

/// The folder Claude desktop keeps claude_desktop_config.json in, when it is there.
pub fn desktop_config_dir() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    let dir = std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join("Claude"));
    #[cfg(target_os = "macos")]
    let dir = std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join("Library/Application Support/Claude"));
    #[cfg(all(unix, not(target_os = "macos")))]
    let dir = std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config/Claude"));
    dir.filter(|d| d.is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// stdout for the tests: a shared buffer.
    #[derive(Clone, Default)]
    struct Out(Arc<Mutex<Vec<u8>>>);
    impl Write for Out {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Run the bridge over these lines; every line it wrote, each parsed as JSON (so stdout
    /// carries nothing else).
    fn bridge(lines: &[&str], endpoint: &str) -> Vec<Value> {
        let out = Out::default();
        run(std::io::Cursor::new(lines.join("\r\n").into_bytes()), out.clone(), endpoint.to_string());
        let text = String::from_utf8(out.0.lock().unwrap().clone()).unwrap();
        assert!(text.is_empty() || text.ends_with('\n'));
        text.lines().map(|l| serde_json::from_str(l).unwrap_or_else(|_| panic!("not a JSON line: {l}"))).collect()
    }

    /// A port nothing listens on.
    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
    }

    /// A stand-in for the app's server: answers each request with `answer(request, its
    /// headers)` -> (status, extra headers, body), and keeps what it was sent.
    struct Fake {
        server: Arc<tiny_http::Server>,
        seen: Arc<Mutex<Vec<(Value, Option<String>, bool)>>>,
    }
    type Answer = Box<dyn Fn(&Value, Option<&str>) -> (u16, Vec<(String, String)>, String) + Send + Sync>;
    fn fake(port: u16, answer: Answer) -> Fake {
        let server = Arc::new(tiny_http::Server::http(("127.0.0.1", port)).unwrap());
        let seen: Arc<Mutex<Vec<(Value, Option<String>, bool)>>> = Default::default();
        let (s, seen2) = (server.clone(), seen.clone());
        std::thread::spawn(move || {
            for mut req in s.incoming_requests() {
                let sid = req.headers().iter().find(|h| h.field.equiv("Mcp-Session-Id")).map(|h| h.value.to_string());
                let bridged = req.headers().iter().any(|h| h.field.equiv(connect::BRIDGE_HEADER));
                let mut body = String::new();
                let _ = req.as_reader().read_to_string(&mut body);
                let v: Value = serde_json::from_str(&body).unwrap();
                seen2.lock().unwrap().push((v.clone(), sid.clone(), bridged));
                let (status, headers, text) = answer(&v, sid.as_deref());
                let mut r = tiny_http::Response::from_string(text).with_status_code(status);
                for (k, val) in headers {
                    r = r.with_header(tiny_http::Header::from_bytes(k.as_bytes(), val.as_bytes()).unwrap());
                }
                let _ = req.respond(r);
            }
        });
        Fake { server, seen }
    }
    impl Drop for Fake {
        fn drop(&mut self) {
            self.server.unblock();
        }
    }

    const INIT: &str = r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"claude-ai","version":"0.1.0"}}}"#;
    const INITIALIZED: &str = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
    const LIST: &str = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}"#;
    const CALL: &str = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"set_frame","arguments":{"frame":12}}}"#;

    /// With no app running: initialize and tools/list are answered as the app's server answers
    /// them; a tool call says the app isn't open, and the bridge keeps going.
    #[test]
    fn answers_without_the_app() {
        let endpoint = connect::address(free_port());
        let mut out = bridge(&[INIT, INITIALIZED, LIST, CALL, r#"{"jsonrpc":"2.0","id":3,"method":"ping"}"#], &endpoint);
        assert_eq!(out.len(), 4, "the notification gets no answer: {out:?}");
        // The call runs on a thread of its own, so its answer may come after the ping's.
        out.sort_by_key(|v| v["id"].as_i64());
        let params = json!({ "protocolVersion": "2025-06-18" });
        assert_eq!(out[0]["result"], connect::initialize_result(&params));
        assert_eq!(out[0]["result"]["capabilities"], json!({ "tools": { "listChanged": false } }));
        assert_eq!(out[0]["id"], 0);
        assert_eq!(out[1]["result"]["tools"], tools::defs());
        assert_eq!(out[2]["id"], 2);
        assert_eq!(out[2]["result"]["isError"], true);
        assert_eq!(out[2]["result"]["content"][0]["text"], CLOSED);
        assert_eq!(out[3], json!({ "jsonrpc": "2.0", "id": 3, "result": {} }));
        // Another protocol version is echoed, as the server does.
        let out = bridge(&[r#"{"jsonrpc":"2.0","id":"a","method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#], &endpoint);
        assert_eq!(out[0]["result"]["protocolVersion"], "2024-11-05");
        assert_eq!(out[0]["id"], "a");
    }

    /// Bad input gets JSON-RPC errors, and the bridge carries on.
    #[test]
    fn bad_input() {
        let endpoint = connect::address(free_port());
        let out = bridge(&["{not json", "", "   ", "[]", "42", r#"{"jsonrpc":"2.0","id":5,"method":"resources/list"}"#, r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"nope"}}"#, r#"{"jsonrpc":"2.0","id":9,"result":{}}"#, r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":2}}"#, LIST], &endpoint);
        // The tools/call is answered on its own thread: its place in the output may vary.
        let codes: Vec<i64> = out.iter().map(|v| v["error"]["code"].as_i64().unwrap_or(0)).filter(|c| *c != -32602).collect();
        assert_eq!(codes, [-32700, -32600, -32600, -32601, 0]);
        assert_eq!(out.len(), 6);
        assert_eq!(out[0]["id"], Value::Null);
        assert_eq!(out[3]["id"], 5);
        assert!(out.iter().any(|v| v["id"] == 6 && v["error"]["code"] == -32602));
        assert!(out.iter().any(|v| v["result"]["tools"].is_array()));
        // Not UTF-8.
        let o = Out::default();
        run(std::io::Cursor::new(b"\xff\xfe\n".to_vec()), o.clone(), endpoint);
        assert_eq!(serde_json::from_slice::<Value>(o.0.lock().unwrap().trim_ascii()).unwrap()["error"]["code"], -32700);
    }

    /// Batches: each request answered, in one array; notifications in it get nothing.
    #[test]
    fn batches() {
        let endpoint = connect::address(free_port());
        let out = bridge(&[&format!("[{INIT},{INITIALIZED},{LIST}]"), &format!("[{INITIALIZED}]")], &endpoint);
        assert_eq!(out.len(), 1);
        let b = out[0].as_array().unwrap();
        assert_eq!(b.len(), 2);
        assert_eq!(b[1]["result"]["tools"], tools::defs());
    }

    /// Calls go to the app with Claude desktop's name and the session the app gave; the answer
    /// (an image here) comes back unchanged under the caller's id. When the app was restarted
    /// (it doesn't know the session: 404) the bridge connects again and the call runs once.
    #[test]
    fn forwards_calls_and_reconnects() {
        let port = free_port();
        let image = json!({ "content": [{ "type": "image", "data": "iVBORw0KGgo=", "mimeType": "image/png" }, { "type": "text", "text": "64x64" }] });
        let sessions = Arc::new(Mutex::new(0));
        let known = Arc::new(Mutex::new(None::<String>));
        let (image2, sessions2, known2) = (image.clone(), sessions.clone(), known.clone());
        let f = fake(
            port,
            Box::new(move |v, sid| {
                let json_ = |b: Value| (200, vec![("Content-Type".to_string(), "application/json".to_string())], b.to_string());
                match v["method"].as_str().unwrap() {
                    "initialize" => {
                        let mut n = sessions2.lock().unwrap();
                        *n += 1;
                        let s = format!("s{n}");
                        *known2.lock().unwrap() = Some(s.clone());
                        let (c, mut h, b) = json_(json!({ "jsonrpc": "2.0", "id": v["id"], "result": connect::initialize_result(&v["params"]) }));
                        h.push(("Mcp-Session-Id".into(), s));
                        (c, h, b)
                    }
                    _ if sid.map(String::from) != *known2.lock().unwrap() => (404, vec![], "{}".into()),
                    "notifications/initialized" => (202, vec![], String::new()),
                    _ => json_(json!({ "jsonrpc": "2.0", "id": v["id"], "result": image2 })),
                }
            }),
        );
        let endpoint = connect::address(port);
        let b = Bridge::new(endpoint);
        assert!(b.handle(&serde_json::from_str(INIT).unwrap()).is_some());
        let call = |id: i64| b.handle(&json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": "render_preview", "arguments": {} } })).unwrap();
        assert_eq!(call(7), json!({ "jsonrpc": "2.0", "id": 7, "result": image }));
        assert_eq!(call(8)["id"], 8);
        {
            let seen = f.seen.lock().unwrap();
            let methods: Vec<_> = seen.iter().map(|(v, s, _)| (v["method"].as_str().unwrap().to_string(), s.clone())).collect();
            let s1 = Some("s1".to_string());
            assert_eq!(methods, [("initialize".into(), None), ("notifications/initialized".into(), s1.clone()), ("tools/call".into(), s1.clone()), ("tools/call".into(), s1)]);
            assert_eq!(seen[0].0["params"]["clientInfo"]["name"], "claude-ai");
            assert!(seen.iter().all(|s| s.2), "every request says it is the bridge");
        }
        // The app restarts: it knows no session.
        *known.lock().unwrap() = None;
        f.seen.lock().unwrap().clear();
        assert_eq!(call(9)["result"], image);
        let seen = f.seen.lock().unwrap();
        let methods: Vec<_> = seen.iter().map(|(v, _, _)| v["method"].as_str().unwrap().to_string()).collect();
        assert_eq!(methods, ["tools/call", "initialize", "notifications/initialized", "tools/call"]);
        assert_eq!(seen[3].1.as_deref(), Some("s2"));
        drop(seen);
        drop(f);
    }

    /// The app closed, then opened again mid-session: the call in between says the app isn't
    /// open; the next one connects again, through the real server (connect.rs), whose app side
    /// (a stand-in thread) hears Claude desktop's name. stdout stays JSON lines only.
    #[test]
    fn app_closed_then_opened() {
        let _turn = connect::tests::PORT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut c = connect::Connect::new(None);
        connect::tests::start(&mut c);
        let calls = c.take_calls();
        let app = std::thread::spawn(move || {
            let mut got = vec![];
            while let Ok(call) = calls.recv_timeout(Duration::from_secs(20)) {
                got.push((call.name.clone(), call.client.clone()));
                call.reply.send(tools::text("Frame 12")).unwrap();
                if got.len() == 2 {
                    break;
                }
            }
            got
        });
        let b = Bridge::new(connect::address(connect::PORT));
        b.handle(&serde_json::from_str(INIT).unwrap());
        let call: Value = serde_json::from_str(CALL).unwrap();
        assert_eq!(b.handle(&call).unwrap()["result"]["content"][0]["text"], "Frame 12");
        // Closed (once the socket has let go: until then it still takes connections).
        c.set_enabled(false);
        for _ in 0..100 {
            if std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], connect::PORT).into(), Duration::from_millis(200)).is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(b.handle(&call).unwrap()["result"]["content"][0]["text"], CLOSED);
        assert_eq!(b.handle(&call).unwrap()["result"]["isError"], true, "and again: the bridge keeps going");
        // Opened again (a new server: it knows no session).
        let mut c2 = connect::Connect::new(None);
        c2.set_calls_from(&c);
        connect::tests::start(&mut c2);
        assert_eq!(b.handle(&call).unwrap()["result"]["content"][0]["text"], "Frame 12");
        let got = app.join().unwrap();
        assert_eq!(got, vec![("set_frame".to_string(), Some("claude-ai".to_string())); 2]);
        c2.set_enabled(false);
    }

    /// The real server, with a stale session: from the bridge it is turned away with 404 (so
    /// the bridge connects again before its call runs); from anyone else it is served as before.
    #[test]
    fn server_turns_away_unknown_sessions_only_for_the_bridge() {
        let _turn = connect::tests::PORT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut c = connect::Connect::new(None);
        connect::tests::start(&mut c);
        let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }).to_string();
        let post = |bridged: bool| {
            let mut r = ureq::post(&connect::address(connect::PORT)).set("Content-Type", "application/json").set("Mcp-Session-Id", "mm-old");
            if bridged {
                r = r.set(connect::BRIDGE_HEADER, "1");
            }
            match r.send_string(&ping) {
                Ok(r) => r.status(),
                Err(ureq::Error::Status(c, _)) => c,
                Err(e) => panic!("{e}"),
            }
        };
        assert_eq!(post(false), 200);
        assert_eq!(post(true), 404);
        c.set_enabled(false);
    }

    /// The config Claude desktop is given is valid JSON with the exe's path, backslashes and all.
    #[test]
    fn desktop_config_is_valid_json() {
        let exe = std::path::Path::new(r#"C:\Users\Tim\Magic "Mirror"\magic-mirror.exe"#);
        let text = desktop_config(exe);
        assert!(text.contains(r#""C:\\Users\\Tim\\Magic \"Mirror\"\\magic-mirror.exe""#), "{text}");
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["mcpServers"]["magic-mirror"]["command"], exe.to_str().unwrap());
        assert_eq!(v["mcpServers"]["magic-mirror"]["args"], json!(["--claude-bridge"]));
        // The entry alone fits inside an existing mcpServers object.
        let wrapped: Value = serde_json::from_str(&format!("{{ \"mcpServers\": {{ \"other\": {{ \"command\": \"x\" }}, {} }} }}", desktop_config_entry(exe))).unwrap();
        assert_eq!(wrapped["mcpServers"]["magic-mirror"], v["mcpServers"]["magic-mirror"]);
    }
}
