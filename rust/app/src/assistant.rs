//! The assistant column: chat with Claude about the open scene. Like the web app's bridge
//! (tools/assistant.ts), each message runs Claude Code (`claude -p`) on this PC with Magic
//! Mirror's tools, so it uses the person's own Claude login and no API key.
//!
//! The tools are served over MCP from inside the app on 127.0.0.1 only. Other Claude apps on
//! this PC can use them too: `claude mcp add --transport http magic-mirror http://localhost:PORT/mcp`.
//!
//! The transcript shows every tool call with what it was asked to do and how it went, whoever
//! made it: the chat's own Claude, or another Claude app using the tools over MCP (those rows
//! are headed "From another Claude app"). Previews the assistant renders are shown under their
//! tool call. A reply that changed the scene ends with "Undo this reply" (see edit/reply.rs).

use crate::theme;
use crate::tools;
use eframe::egui::{self, RichText};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A tool call from Claude, waiting for the UI thread to run it.
pub struct ToolCall {
    pub name: String,
    pub args: Value,
    pub reply: Sender<Value>,
    /// It came from this panel's own Claude (not another Claude app on this PC).
    pub panel: bool,
}

/// How a tool call went.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// Not answered yet.
    Pending,
    Done,
    Error(String),
}

/// A tool call in the transcript.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolRow {
    pub name: String,
    /// What it was asked to do, in a few words (`summary`).
    pub summary: String,
    pub status: Status,
    /// The preview it rendered (an id in `Assistant::shots`).
    pub image: Option<u64>,
    /// From another Claude app, not this panel's chat.
    pub external: bool,
    /// Claude's reply stream has named it.
    announced: bool,
    /// The call itself has arrived.
    called: bool,
}

#[derive(Debug, PartialEq)]
enum Msg {
    User(String),
    Claude(String),
    Tool(ToolRow),
    Error(String),
    /// "Undo this reply" for the reply above: its id in the editor's history.
    Undo(u64),
}

/// The transcript. A panel tool call is heard of twice, in either order: named in Claude's reply
/// stream (`announce`) and arriving at the tool server (`called`); both land on one row.
#[derive(Default)]
struct Chat {
    messages: Vec<Msg>,
}

/// How many tool calls from other Claude apps the transcript keeps (the oldest go first).
const EXTERNAL_ROWS: usize = 200;
/// How many preview images the transcript keeps.
const SHOTS: usize = 20;
/// Previews are kept at most this many pixels on their longer side.
const SHOT_SIZE: u32 = 640;

impl Chat {
    /// Where the reply in progress starts: after the last message the user sent.
    fn turn(&self) -> usize {
        self.messages.iter().rposition(|m| matches!(m, Msg::User(_))).map_or(0, |i| i + 1)
    }

    /// Claude's reply stream says it is calling `name`.
    fn announce(&mut self, name: &str) {
        let turn = self.turn();
        for m in self.messages[turn..].iter_mut().rev() {
            if let Msg::Tool(r) = m {
                if !r.external && r.name == name && r.called && !r.announced {
                    r.announced = true;
                    return;
                }
            }
        }
        self.messages.push(Msg::Tool(ToolRow { name: name.into(), summary: String::new(), status: Status::Pending, image: None, external: false, announced: true, called: false }));
    }

    /// A tool call has arrived. Returns its row, for `finish`.
    fn called(&mut self, name: &str, summary: String, external: bool) -> usize {
        if external {
            let mut rows = self.messages.iter().filter(|m| matches!(m, Msg::Tool(r) if r.external)).count();
            while rows >= EXTERNAL_ROWS {
                let oldest = self.messages.iter().position(|m| matches!(m, Msg::Tool(r) if r.external)).unwrap();
                self.messages.remove(oldest);
                rows -= 1;
            }
        } else {
            let turn = self.turn();
            for (i, m) in self.messages.iter_mut().enumerate().skip(turn) {
                if let Msg::Tool(r) = m {
                    if !r.external && r.name == name && r.announced && !r.called {
                        r.called = true;
                        r.summary = summary;
                        return i;
                    }
                }
            }
        }
        self.messages.push(Msg::Tool(ToolRow { name: name.into(), summary, status: Status::Pending, image: None, external, announced: external, called: true }));
        self.messages.len() - 1
    }

    /// The call on `row` was answered.
    fn finish(&mut self, row: usize, status: Status, image: Option<u64>) {
        if let Some(Msg::Tool(r)) = self.messages.get_mut(row) {
            r.status = status;
            r.image = image;
        }
    }

    /// The whole conversation as text (Copy chat).
    fn text(&self) -> String {
        let all: Vec<String> = self
            .messages
            .iter()
            .filter_map(|m| match m {
                Msg::User(t) => Some(format!("You: {t}")),
                Msg::Claude(t) => Some(format!("Claude: {t}")),
                Msg::Tool(r) => {
                    let mut line = format!("  [{}{}", if r.external { "another Claude app: " } else { "" }, label(&r.name));
                    if !r.summary.is_empty() {
                        line += &format!(" {}", r.summary);
                    }
                    if let Status::Error(e) = &r.status {
                        line += &format!(": failed: {e}");
                    }
                    Some(line + "]")
                }
                Msg::Error(e) => Some(format!("  ! {e}")),
                Msg::Undo(_) => None,
            })
            .collect();
        all.join("\n\n")
    }
}

/// A tool's name as the transcript shows it (the web app's labels).
pub fn label(name: &str) -> String {
    match name {
        "get_scene" => "Looked at the scene",
        "list_objects" => "Listed objects",
        "get_object" => "Read an object",
        "get_model" => "Read a model",
        "set_voxels" => "Set voxels",
        "draw_shapes" => "Drew",
        "add_model" => "New model",
        "move_object" => "Moved",
        "set_object" => "Object",
        "duplicate_object" => "Duplicated",
        "delete_object" => "Deleted",
        "resize_model" => "Resized",
        "set_layer" => "Layer",
        "set_object_animation" => "Animated",
        "set_palette" => "Palette",
        "set_material" => "Material",
        "list_settings" => "Read settings",
        "set_settings" => "Settings",
        "set_lights" => "Lights",
        "set_camera_keyframes" => "Camera keys",
        "group_objects" => "Grouped",
        "ungroup" => "Ungrouped",
        "set_key_ease" => "Key ease",
        "set_frame" => "Frame",
        "render_preview" => "Rendered a preview",
        "undo" => "Undid",
        "save_vox" => "Saved .vox",
        "render_on_farm" => "Sent to the farm",
        "farm_status" => "Checked the farm",
        "get_app_log" => "Read the log",
        "report_bug" => "Filed a bug report",
        "list_bugs" => "Read the bug list",
        "list_assets" => "Browsed the library",
        "place_asset" => "Placed",
        "save_asset" => "Saved to library",
        other => return other.replace('_', " "),
    }
    .to_string()
}

/// What a tool call was asked to do, in a few words (the web app's summaries, src/assistant/client.ts).
pub fn summary(name: &str, a: &Value) -> String {
    let count = |k: &str| a[k].as_array().map_or(0, |v| v.len());
    let join = |v: &Value, sep: &str| v.as_array().map(|v| v.iter().map(|x| x.as_str().map(String::from).unwrap_or_else(|| x.to_string())).collect::<Vec<_>>().join(sep)).unwrap_or_default();
    let plural = |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
    let id = |k: &str| a[k].to_string();
    let shown = |h: &Value| if h.as_bool() == Some(true) { "hidden" } else { "shown" };
    let s = match name {
        "draw_shapes" => format!("{} in model {}", plural(count("shapes"), "shape"), id("model_id")),
        "set_voxels" => format!("{} in model {}", plural(count("voxels"), "voxel"), id("model_id")),
        "get_model" => format!("model {}", id("model_id")),
        "add_model" => format!("\"{}\" {}", a["name"].as_str().unwrap_or(""), join(&a["size"], "×")),
        "set_settings" => a["values"].as_object().map(|o| o.keys().cloned().collect::<Vec<_>>().join(", ")).unwrap_or_default(),
        "list_settings" => a["group"].as_str().unwrap_or("").to_string(),
        "set_object_animation" => format!("object {}, {}", id("object_id"), plural(count("keyframes"), "key")),
        "move_object" => format!("object {} → {}", id("object_id"), join(&a["position"], ", ")),
        "set_material" => format!("colour {}: {}", id("index"), a["type"].as_str().unwrap_or("")),
        "set_palette" => plural(count("colors"), "colour"),
        "set_frame" => format!("frame {}", id("frame")),
        "set_object" => {
            let mut s = format!("object {}", id("object_id"));
            if a["move_by"].is_array() {
                s += &format!(" by {}", join(&a["move_by"], ", "));
            }
            if let Some(q) = a["rotate"].as_i64().filter(|q| *q != 0) {
                s += &format!(", {}°", q * 90);
            }
            if let Some(n) = a["name"].as_str() {
                s += &format!(", named \"{n}\"");
            }
            if !a["hidden"].is_null() {
                s += &format!(", {}", shown(&a["hidden"]));
            }
            if !a["layer"].is_null() {
                s += &format!(", layer {}", id("layer"));
            }
            s
        }
        "get_object" | "delete_object" => format!("object {}", id("object_id")),
        "duplicate_object" => format!("object {}{}", id("object_id"), if a["offset"].is_array() { format!(" → +{}", join(&a["offset"], ", ")) } else { String::new() }),
        "resize_model" => format!("model {} → {}", id("model_id"), join(&a["size"], "×")),
        "set_layer" => format!("layer {}{}", id("layer_id"), if a["hidden"].is_null() { String::new() } else { format!(" {}", shown(&a["hidden"])) }),
        "set_camera_keyframes" => format!("{}{}", plural(count("keyframes"), "key"), if a["end_frame"].is_null() { String::new() } else { format!(", end {}", id("end_frame")) }),
        "set_lights" if a["lights"].is_array() => plural(count("lights"), "light"),
        "set_lights" => format!("layer {}", if a["layer_on"].as_bool() == Some(false) { "off" } else { "on" }),
        "group_objects" => plural(count("object_ids"), "object"),
        "ungroup" => format!("group {}", id("group_id")),
        "set_key_ease" => format!("{} to {}", a["target"].as_str().map(String::from).unwrap_or_else(|| format!("object {}", id("target"))), a["ease"].as_str().unwrap_or("")),
        "list_objects" => match (a["name"].as_str(), a["group"].as_i64()) {
            (Some(n), _) => format!("named \"{n}\""),
            (None, Some(g)) => format!("in group {g}"),
            _ => String::new(),
        },
        "undo" => plural(a["steps"].as_u64().unwrap_or(1) as usize, "step"),
        "render_on_farm" if !a["first_frame"].is_null() || !a["last_frame"].is_null() => format!("frames {}-{}", a["first_frame"].as_i64().unwrap_or(0), a["last_frame"].as_i64().map(|f| f.to_string()).unwrap_or_else(|| "end".into())),
        "report_bug" => a["title"].as_str().unwrap_or("").to_string(),
        "place_asset" => format!("{} at {}", a["asset_id"].as_str().map(String::from).unwrap_or_else(|| id("asset_id")), join(&a["position"], ", ")),
        "save_asset" => format!("\"{}\"", a["name"].as_str().unwrap_or("")),
        _ => String::new(),
    };
    if s.chars().count() > 80 {
        s.chars().take(79).chain(['…']).collect()
    } else {
        s
    }
}

/// How a tool's answer (MCP's `{content, isError?}`) went.
pub fn status_of(result: &Value) -> Status {
    if result["isError"].as_bool() != Some(true) {
        return Status::Done;
    }
    let text = result["content"].as_array().and_then(|c| c.iter().find_map(|c| c["text"].as_str())).unwrap_or("failed");
    Status::Error(if text.chars().count() > 200 { text.chars().take(199).chain(['…']).collect() } else { text.to_string() })
}

/// An RGBA image made at most `max` pixels on its longer side, by averaging whole blocks of
/// pixels. Images already small enough come back as they are.
pub fn shrink(w: u32, h: u32, px: &[u8], max: u32) -> (u32, u32, Vec<u8>) {
    let k = w.max(h).div_ceil(max.max(1)).max(1);
    if k == 1 || px.len() < (w as usize) * (h as usize) * 4 {
        return (w, h, px.to_vec());
    }
    let (ow, oh) = ((w / k).max(1), (h / k).max(1));
    let mut out = Vec::with_capacity((ow * oh * 4) as usize);
    for y in 0..oh {
        for x in 0..ow {
            let mut sum = [0u32; 4];
            let mut n = 0;
            for sy in y * k..((y + 1) * k).min(h) {
                for sx in x * k..((x + 1) * k).min(w) {
                    let i = ((sy * w + sx) * 4) as usize;
                    for c in 0..4 {
                        sum[c] += px[i + c] as u32;
                    }
                    n += 1;
                }
            }
            out.extend(sum.map(|v| (v / n.max(1)) as u8));
        }
    }
    (ow, oh, out)
}

/// The last few things of a kind, each under an id of its own; older ones are dropped (which,
/// for the transcript's preview textures, frees them).
pub struct Kept<T> {
    items: VecDeque<(u64, T)>,
    next: u64,
    cap: usize,
}

impl<T> Kept<T> {
    pub fn new(cap: usize) -> Self {
        Kept { items: VecDeque::new(), next: 1, cap: cap.max(1) }
    }
    pub fn push(&mut self, item: T) -> u64 {
        let id = self.next;
        self.next += 1;
        self.items.push_back((id, item));
        while self.items.len() > self.cap {
            self.items.pop_front();
        }
        id
    }
    pub fn get(&self, id: u64) -> Option<&T> {
        self.items.iter().find(|x| x.0 == id).map(|x| &x.1)
    }
    pub fn get_mut(&mut self, id: u64) -> Option<&mut T> {
        self.items.iter_mut().find(|x| x.0 == id).map(|x| &mut x.1)
    }
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.items.len()
    }
    pub fn clear(&mut self) {
        self.items.clear();
    }
}

/// A preview image in the transcript.
struct Shot {
    tex: egui::TextureHandle,
    /// Clicked to show it large.
    big: bool,
}

enum Event {
    Session(String),
    Text(String),
    Tool(String),
    Error(String),
    Done,
}

struct Run {
    child: Child,
    events: Receiver<Event>,
}

pub struct Assistant {
    pub port: Option<u16>,
    calls: Receiver<ToolCall>,
    claude: String,
    version: Arc<Mutex<Option<Result<String, String>>>>,
    chat: Chat,
    input: String,
    session: Option<String>,
    run: Option<Run>,
    files: Option<(PathBuf, PathBuf)>,
    /// The preview render_preview just made (width, height, RGBA), for the transcript.
    pub(crate) shot: Option<(u32, u32, Vec<u8>)>,
    /// The transcript's preview images: one texture each, made once.
    shots: Kept<Shot>,
    /// The reply in progress: its id, and the shortest the undo list has been since it started.
    reply: Option<(u64, usize)>,
    replies: u64,
    /// A reply that has just ended, to be marked in the undo history.
    ended: Option<(u64, usize)>,
    /// Where the transcript's replies are in the undo history (refreshed every frame while the
    /// transcript has any "Undo this reply").
    marks: crate::edit::ReplyMarks,
    has_undo: bool,
    /// "Undo this reply" was clicked.
    undo_request: Option<u64>,
    /// Replies parsed for display (markdown.rs).
    md: crate::markdown::Cache,
}

fn rpc(msg: &Value, calls: &Sender<ToolCall>, ctx: &egui::Context, panel: bool) -> Option<Value> {
    let id = msg.get("id").cloned();
    let reply = |result: Value| Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    let err = |code: i32, m: String| Some(json!({ "jsonrpc": "2.0", "id": id.clone().unwrap_or(Value::Null), "error": { "code": code, "message": m } }));
    match msg["method"].as_str().unwrap_or("") {
        "initialize" => reply(json!({
            "protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": { "name": "magic-mirror", "title": "Magic Mirror", "version": env!("CARGO_PKG_VERSION") },
            "instructions": tools::GUIDE,
        })),
        "ping" => reply(json!({})),
        "tools/list" => reply(json!({ "tools": tools::defs() })),
        "tools/call" => {
            let name = msg["params"]["name"].as_str().unwrap_or("").to_string();
            if !tools::defs().as_array().unwrap().iter().any(|d| d["name"] == name.as_str()) {
                return err(-32602, format!("Unknown tool {name}"));
            }
            let (tx, rx) = channel();
            if calls.send(ToolCall { name: name.clone(), args: msg["params"]["arguments"].clone(), reply: tx, panel }).is_err() {
                return reply(tools::error("Magic Mirror is closing"));
            }
            ctx.request_repaint();
            match rx.recv_timeout(Duration::from_secs(180)) {
                Ok(v) => reply(v),
                Err(_) => reply(tools::error(format!("Magic Mirror didn't answer {name} within 3 minutes."))),
            }
        }
        _ if id.is_none() || id == Some(Value::Null) => None,
        m => err(-32601, format!("Method not found: {m}")),
    }
}

fn serve(server: Arc<tiny_http::Server>, calls: Sender<ToolCall>, ctx: egui::Context) {
    for mut req in server.incoming_requests() {
        let (calls, ctx) = (calls.clone(), ctx.clone());
        std::thread::spawn(move || {
            let header = |k: &str, v: &str| tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap();
            let (path, query) = req.url().split_once('?').unwrap_or((req.url(), ""));
            // The panel's own Claude says so (see config_files); anything else is another app.
            let panel = from_panel(query, req.headers().iter().any(|h| h.field.equiv(PANEL_HEADER)));
            if path != "/mcp" || req.method() != &tiny_http::Method::Post {
                let _ = req.respond(tiny_http::Response::from_string("POST JSON-RPC messages to /mcp").with_status_code(405));
                return;
            }
            let mut body = String::new();
            let _ = req.as_reader().take(64 << 20).read_to_string(&mut body);
            let parsed: Value = match serde_json::from_str(&body) {
                Ok(v) => v,
                Err(_) => {
                    let _ = req.respond(tiny_http::Response::from_string(json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "Parse error" } }).to_string()).with_status_code(400).with_header(header("Content-Type", "application/json")));
                    return;
                }
            };
            let out: Vec<Value> = match &parsed {
                Value::Array(b) => b.iter().filter_map(|m| rpc(m, &calls, &ctx, panel)).collect(),
                m => rpc(m, &calls, &ctx, panel).into_iter().collect(),
            };
            let r = if out.is_empty() {
                tiny_http::Response::from_string("").with_status_code(202)
            } else {
                let body = if parsed.is_array() { Value::Array(out) } else { out.into_iter().next().unwrap() };
                tiny_http::Response::from_string(body.to_string()).with_header(header("Content-Type", "application/json"))
            };
            let _ = req.respond(r);
        });
    }
}

/// The header and the address's query that mark requests from the panel's own Claude.
const PANEL_HEADER: &str = "X-Magic-Mirror-Panel";
const PANEL_QUERY: &str = "from=panel";

/// Whether a request to the tool server came from the panel's own Claude.
fn from_panel(query: &str, header: bool) -> bool {
    header || query.split('&').any(|q| q == PANEL_QUERY)
}

/// Start Claude Code; on Windows npm installs it as claude.cmd, which Command finds by name.
/// Without a console window of its own (Windows).
fn spawn(claude: &str, args: &[String]) -> std::io::Result<Child> {
    let go = |cmd: &str| magic_prism::coordinator::quiet_command(cmd).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    match go(claude) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && cfg!(windows) && !claude.ends_with(".cmd") => go(&format!("{claude}.cmd")),
        r => r,
    }
}

impl Assistant {
    pub fn new(ctx: &egui::Context) -> Self {
        let (tx, rx) = channel();
        // The MCP server, on this PC only. Try a few ports.
        let mut port = None;
        for p in 8791..8801 {
            if let Ok(s) = tiny_http::Server::http(("127.0.0.1", p)) {
                let (s, tx, ctx) = (Arc::new(s), tx.clone(), ctx.clone());
                std::thread::spawn(move || serve(s, tx, ctx));
                port = Some(p);
                break;
            }
        }
        let mut a = Assistant { port, calls: rx, claude: "claude".into(), version: Default::default(), chat: Chat::default(), input: String::new(), session: None, run: None, files: None, shot: None, shots: Kept::new(SHOTS), reply: None, replies: 0, ended: None, marks: Default::default(), has_undo: false, undo_request: None, md: Default::default() };
        a.probe();
        a
    }

    /// Is Claude Code installed? (in the background)
    fn probe(&mut self) {
        let (v, claude) = (self.version.clone(), self.claude.clone());
        *v.lock().unwrap() = None;
        std::thread::spawn(move || {
            let r = spawn(&claude, &["--version".into()]).map_err(|e| e.to_string()).and_then(|c| c.wait_with_output().map_err(|e| e.to_string())).and_then(|o| {
                if o.status.success() {
                    Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
                } else {
                    Err(String::from_utf8_lossy(&o.stderr).trim().to_string())
                }
            });
            *v.lock().unwrap() = Some(r);
        });
    }

    /// Tool calls waiting to run on the UI thread.
    pub fn pending(&self) -> Vec<ToolCall> {
        self.calls.try_iter().collect()
    }

    pub fn busy(&self) -> bool {
        self.run.is_some()
    }

    fn config_files(&mut self) -> Result<(PathBuf, PathBuf), String> {
        if let Some(f) = &self.files {
            return Ok(f.clone());
        }
        let port = self.port.ok_or("The assistant's tool server couldn't start (ports 8791-8800 are busy)")?;
        let dir = std::env::temp_dir().join(format!("magic-mirror-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let mcp = dir.join("mcp.json");
        let prompt = dir.join("prompt.md");
        std::fs::write(&mcp, json!({ "mcpServers": { "magic-mirror": { "type": "http", "url": format!("http://127.0.0.1:{port}/mcp?{PANEL_QUERY}"), "headers": { PANEL_HEADER: "1" } } } }).to_string()).map_err(|e| e.to_string())?;
        std::fs::write(&prompt, format!("{}\n\nYou are chatting in Magic Mirror's assistant panel, next to the scene. You only have the Magic Mirror tools.", tools::GUIDE)).map_err(|e| e.to_string())?;
        self.files = Some((mcp.clone(), prompt.clone()));
        Ok((mcp, prompt))
    }

    fn send(&mut self, ctx: &egui::Context) {
        let text = self.input.trim().to_string();
        if text.is_empty() || self.run.is_some() {
            return;
        }
        self.input.clear();
        self.chat.messages.push(Msg::User(text.clone()));
        let (mcp, prompt) = match self.config_files() {
            Ok(f) => f,
            Err(e) => return self.chat.messages.push(Msg::Error(e)),
        };
        let mut args: Vec<String> = ["-p", "--output-format", "stream-json", "--verbose", "--include-partial-messages", "--strict-mcp-config", "--tools", "", "--allowedTools", "mcp__magic-mirror"].iter().map(|s| s.to_string()).collect();
        args.extend(["--mcp-config".into(), mcp.display().to_string(), "--append-system-prompt-file".into(), prompt.display().to_string()]);
        if let Some(s) = &self.session {
            args.extend(["--resume".into(), s.clone()]);
        }
        let mut child = match spawn(&self.claude, &args) {
            Ok(c) => c,
            Err(e) => return self.chat.messages.push(Msg::Error(format!("Couldn't start Claude Code (\"{}\"): {e}. Install it, run \"claude\" once to sign in, then try again.", self.claude))),
        };
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes());
        }
        let (tx, rx) = channel();
        let (out, err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
        let errors = Arc::new(Mutex::new(String::new()));
        let e2 = errors.clone();
        std::thread::spawn(move || {
            let mut s = String::new();
            let _ = BufReader::new(err).read_to_string(&mut s);
            *e2.lock().unwrap() = s;
        });
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut said = false;
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                let Ok(ev) = serde_json::from_str::<Value>(&line) else { continue };
                if let Some(s) = ev["session_id"].as_str() {
                    let _ = tx.send(Event::Session(s.into()));
                }
                match ev["type"].as_str() {
                    Some("stream_event") => {
                        let e = &ev["event"];
                        if e["type"] == "content_block_delta" && e["delta"]["type"] == "text_delta" {
                            said = true;
                            let _ = tx.send(Event::Text(e["delta"]["text"].as_str().unwrap_or("").into()));
                        } else if e["type"] == "content_block_start" && e["content_block"]["type"] == "tool_use" {
                            let name = e["content_block"]["name"].as_str().unwrap_or("").trim_start_matches("mcp__magic-mirror__").to_string();
                            let _ = tx.send(Event::Tool(name));
                        }
                    }
                    Some("result") if ev["is_error"].as_bool() == Some(true) => {
                        let _ = tx.send(Event::Error(ev["result"].as_str().unwrap_or("Claude Code reported an error").into()));
                    }
                    Some("result") if !said => {
                        if let Some(r) = ev["result"].as_str() {
                            let _ = tx.send(Event::Text(r.into()));
                        }
                    }
                    _ => {}
                }
                ctx.request_repaint();
            }
            std::thread::sleep(Duration::from_millis(50));
            let e = errors.lock().unwrap().trim().to_string();
            if !e.is_empty() && !said {
                let _ = tx.send(Event::Error(e.lines().last().unwrap_or("").chars().take(500).collect()));
            }
            let _ = tx.send(Event::Done);
            ctx.request_repaint();
        });
        self.run = Some(Run { child, events: rx });
        // What this reply changes is marked in the undo history when it ends (assistant_tick).
        self.replies += 1;
        self.reply = Some((self.replies, usize::MAX));
    }

    fn stop(&mut self) {
        if let Some(mut r) = self.run.take() {
            let _ = r.child.kill();
            self.chat.messages.push(Msg::Error("Stopped".into()));
            self.ended = self.reply.take().or(self.ended);
        }
    }

    /// While a reply is in progress: the undo list is `len` long now.
    fn watch(&mut self, len: usize) {
        if let Some(r) = &mut self.reply {
            r.1 = r.1.min(len);
        }
    }

    /// Keep a preview for the transcript: shrunk, and uploaded as a texture once.
    fn keep_image(&mut self, ctx: &egui::Context, w: u32, h: u32, px: &[u8]) -> u64 {
        let (w, h, px) = shrink(w, h, px, SHOT_SIZE);
        let image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px);
        let tex = ctx.load_texture(format!("assistant-preview-{}", self.shots.next), image, egui::TextureOptions::LINEAR);
        self.shots.push(Shot { tex, big: false })
    }

    fn new_chat(&mut self) {
        self.chat.messages.clear();
        // Dropping the textures frees them.
        self.shots.clear();
        self.session = None;
        self.has_undo = false;
        self.marks = Default::default();
    }

    fn drain(&mut self) {
        let Some(run) = &mut self.run else { return };
        let mut done = false;
        for e in run.events.try_iter() {
            match e {
                Event::Session(s) => self.session = Some(s),
                Event::Text(t) => match self.chat.messages.last_mut() {
                    Some(Msg::Claude(s)) => s.push_str(&t),
                    _ => self.chat.messages.push(Msg::Claude(t)),
                },
                Event::Tool(n) => self.chat.announce(&n),
                Event::Error(e) => self.chat.messages.push(Msg::Error(e)),
                Event::Done => done = true,
            }
        }
        if done {
            if let Some(mut r) = self.run.take() {
                let _ = r.child.wait();
            }
            self.ended = self.reply.take().or(self.ended);
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        self.drain();
        ui.horizontal(|ui| {
            ui.label(RichText::new("Assistant").text_style(egui::TextStyle::Heading));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(!self.chat.messages.is_empty() && self.run.is_none(), egui::Button::new("New chat")).clicked() {
                    self.new_chat();
                }
                if ui.add_enabled(!self.chat.messages.is_empty(), egui::Button::new("Copy chat")).on_hover_text("Copy the whole conversation").clicked() {
                    ui.ctx().copy_text(self.chat.text());
                }
            });
        });
        let status = self.version.lock().unwrap().clone();
        match status {
            None => {
                ui.label(theme::dim("Looking for Claude Code…"));
            }
            Some(Ok(v)) => {
                ui.label(theme::dim(format!("Claude Code {v} on this PC, with your Claude login")));
            }
            Some(Err(_)) => {
                ui.label(theme::dim("Claude Code isn't installed on this PC (or isn't on PATH). Install it, run \"claude\" once to sign in, then check again."));
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.claude).desired_width(140.0)).on_hover_text("The command (or full path) for Claude Code");
                    if ui.button("Check again").clicked() {
                        self.probe();
                    }
                });
            }
        }
        ui.separator();
        let input_h = 96.0;
        // Clicks in the transcript, acted on after it is drawn.
        let (mut enlarge, mut undo) = (None, None);
        let busy = self.run.is_some();
        egui::ScrollArea::vertical().max_height((ui.available_height() - input_h - 40.0).max(80.0)).stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
            if self.chat.messages.is_empty() {
                ui.label(theme::dim("Ask Claude to build or change something in the scene, set up a camera move, or render it on the farm. It can see the scene, edit voxels and objects, change settings and look at previews."));
            }
            for (i, m) in self.chat.messages.iter().enumerate() {
                match m {
                    Msg::User(t) => {
                        egui::Frame::new().fill(theme::SLAB).corner_radius(6).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
                            ui.add(egui::Label::new(t).selectable(true));
                        });
                    }
                    Msg::Claude(t) => {
                        // Markdown as formatted text (markdown.rs); Copy gives the reply as written.
                        crate::markdown::show(ui, &self.md.blocks(t));
                        if ui.small_button(format!("{} Copy", crate::icons::COPY)).on_hover_text("Copy this reply").clicked() {
                            ui.ctx().copy_text(t.clone());
                        }
                    }
                    Msg::Tool(r) => {
                        // Calls from other Claude apps: one heading for each run of them.
                        if r.external && !matches!(i.checked_sub(1).and_then(|p| self.chat.messages.get(p)), Some(Msg::Tool(p)) if p.external) {
                            ui.label(RichText::new(format!("{} From another Claude app", crate::icons::PLUGS_CONNECTED)).small().color(theme::DIM));
                        }
                        let mut line = format!("{} {}", crate::icons::WRENCH, label(&r.name));
                        if !r.summary.is_empty() {
                            line += &format!("  {}", r.summary);
                        }
                        match r.status {
                            Status::Done => line += &format!("  {}", crate::icons::CHECK),
                            Status::Pending if r.called => line += " …",
                            _ => {}
                        }
                        ui.add(egui::Label::new(RichText::new(line).small().color(theme::DIM)).truncate()).on_hover_text(format!("{} {}", r.name, r.summary));
                        if let Status::Error(e) = &r.status {
                            ui.add(egui::Label::new(RichText::new(format!("{} {e}", crate::icons::WARNING)).small().color(ERROR)).selectable(true));
                        }
                        if let Some((id, shot)) = r.image.and_then(|id| self.shots.get(id).map(|s| (id, s))) {
                            let size = shot.tex.size_vec2();
                            let w = if shot.big { size.x } else { size.x.min(SHOT_WIDTH) }.min(ui.available_width()).max(1.0);
                            let image = egui::Image::new(&shot.tex).fit_to_exact_size(egui::vec2(w, w * size.y / size.x.max(1.0))).corner_radius(4).sense(egui::Sense::click());
                            if ui.add(image).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(if shot.big { "Click to make it small again" } else { "Click to enlarge" }).clicked() {
                                enlarge = Some(id);
                            }
                        }
                    }
                    Msg::Error(e) => {
                        ui.label(RichText::new(e).small().color(ERROR));
                    }
                    Msg::Undo(id) => {
                        use crate::edit::ReplyState;
                        let button = egui::Button::new(format!("{} Undo this reply", crate::icons::ARROW_U_UP_LEFT)).small();
                        match self.marks.state(*id) {
                            ReplyState::Ready => {
                                if ui.add_enabled(!busy, button).on_hover_text("Undo everything this reply changed, as one step. Redo (Ctrl+Y) brings it back.").on_disabled_hover_text("Wait for the assistant to finish").clicked() {
                                    undo = Some(*id);
                                }
                            }
                            ReplyState::Buried => {
                                ui.add_enabled(false, button).on_disabled_hover_text("The scene was changed after this reply. Undo those changes first (Ctrl+Z); then this reply can be undone as one step.");
                            }
                            ReplyState::Undone => {
                                ui.label(RichText::new("Undone. Redo (Ctrl+Y) brings it back.").small().color(theme::DIM));
                            }
                            // No longer in the undo history: nothing to offer.
                            ReplyState::Gone => continue,
                        }
                    }
                }
                ui.add_space(4.0);
            }
            if self.run.is_some() {
                ui.label(theme::dim("…"));
            }
        });
        if let Some(s) = enlarge.and_then(|id| self.shots.get_mut(id)) {
            s.big = !s.big;
        }
        if undo.is_some() {
            self.undo_request = undo;
            ui.ctx().request_repaint();
        }
        ui.separator();
        let ctx = ui.ctx().clone();
        let edit = ui.add(egui::TextEdit::multiline(&mut self.input).hint_text("Ask Claude… (Enter sends, Shift+Enter for a new line)").desired_rows(3).desired_width(f32::INFINITY));
        let enter = edit.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift);
        if enter {
            // The Enter also added a newline.
            while self.input.ends_with('\n') {
                self.input.pop();
            }
        }
        ui.horizontal(|ui| {
            if self.run.is_some() {
                if ui.button("Stop").clicked() {
                    self.stop();
                }
            } else if ui.add_enabled(!self.input.trim().is_empty(), egui::Button::new("Send")).clicked() || enter {
                self.send(&ctx);
            }
            if let Some(p) = self.port {
                ui.label(theme::dim("Other Claude apps")).on_hover_text(format!("Other Claude apps on this PC can use these tools too:\nclaude mcp add --transport http magic-mirror http://localhost:{p}/mcp"));
            }
        });
    }
}

/// Tool errors and chat errors.
const ERROR: egui::Color32 = egui::Color32::from_rgb(0xf0, 0x80, 0x70);
/// How wide a preview is shown in the transcript until it is clicked.
const SHOT_WIDTH: f32 = 240.0;

impl crate::app::MirrorApp {
    /// Once a frame, between frames: run the tool calls that are waiting (from the chat's Claude
    /// or another Claude app), show them in the transcript, and keep "Undo this reply" in step
    /// with the undo history.
    pub fn assistant_tick(&mut self, ctx: &egui::Context) {
        self.assistant.drain();
        self.assistant.watch(self.editor.undo_len());
        for call in self.assistant.pending() {
            let row = self.assistant.chat.called(&call.name, summary(&call.name, &call.args), !call.panel);
            let r = self.run_tool(&call.name, &call.args);
            let image = self.assistant.shot.take().map(|(w, h, px)| self.assistant.keep_image(ctx, w, h, &px));
            self.assistant.chat.finish(row, status_of(&r), image);
            self.assistant.watch(self.editor.undo_len());
            let _ = call.reply.send(r);
        }
        // A reply has ended: mark what it changed, and offer to undo it.
        if let Some((id, from)) = self.assistant.ended.take() {
            if self.editor.tag_reply(from, id) {
                self.assistant.chat.messages.push(Msg::Undo(id));
                self.assistant.has_undo = true;
            }
        }
        if let Some(id) = self.assistant.undo_request.take() {
            self.undo_reply(id);
        }
        if self.assistant.has_undo {
            self.assistant.marks = self.editor.reply_marks();
        }
    }

    /// "Undo this reply": everything reply `id` changed, as one undo step (Redo brings it back).
    pub fn undo_reply(&mut self, id: u64) {
        if self.scene.is_none() || self.assistant.busy() {
            return;
        }
        if self.editor.group_reply(id) {
            self.undo();
            self.say("Undid the assistant's reply (Ctrl+Y brings it back)");
        } else {
            self.say("That reply can't be undone as one step any more: the scene was changed after it");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(c: &Chat) -> Vec<(String, String, Status, bool)> {
        c.messages.iter().filter_map(|m| if let Msg::Tool(r) = m { Some((r.name.clone(), r.summary.clone(), r.status.clone(), r.external)) } else { None }).collect()
    }

    /// A panel tool call is one row whichever arrives first: its name in Claude's reply stream
    /// or the call itself.
    #[test]
    fn a_panel_call_is_one_row_in_either_order() {
        let mut c = Chat::default();
        c.messages.push(Msg::User("build a tower".into()));
        // Named first, then called.
        c.announce("add_model");
        let row = c.called("add_model", "\"tower\" 9×9×20".into(), false);
        c.finish(row, Status::Done, None);
        // Called first, then named.
        let row = c.called("draw_shapes", "3 shapes in model 1".into(), false);
        c.announce("draw_shapes");
        c.finish(row, Status::Error("No model 1".into()), None);
        // The same tool twice in a row: two rows, answered in order.
        c.announce("set_frame");
        c.announce("set_frame");
        let a = c.called("set_frame", "frame 1".into(), false);
        let b = c.called("set_frame", "frame 2".into(), false);
        assert_ne!(a, b);
        c.finish(a, Status::Done, None);
        assert_eq!(
            rows(&c),
            vec![
                ("add_model".into(), "\"tower\" 9×9×20".into(), Status::Done, false),
                ("draw_shapes".into(), "3 shapes in model 1".into(), Status::Error("No model 1".into()), false),
                ("set_frame".into(), "frame 1".into(), Status::Done, false),
                ("set_frame".into(), "frame 2".into(), Status::Pending, false),
            ]
        );
        // A new message starts a new reply: an earlier unanswered row isn't reused.
        c.messages.push(Msg::User("again".into()));
        c.called("set_frame", "frame 3".into(), false);
        assert_eq!(rows(&c).len(), 5);
    }

    /// Calls from another Claude app get rows of their own, never mixed up with the chat's, and
    /// only the last EXTERNAL_ROWS of them are kept.
    #[test]
    fn calls_from_another_claude_app_have_their_own_rows() {
        let mut c = Chat::default();
        c.messages.push(Msg::User("hello".into()));
        c.announce("get_scene");
        let ext = c.called("get_scene", String::new(), true);
        let own = c.called("get_scene", String::new(), false);
        assert_ne!(ext, own);
        c.finish(ext, Status::Done, Some(4));
        assert_eq!(rows(&c), vec![("get_scene".into(), String::new(), Status::Pending, false), ("get_scene".into(), String::new(), Status::Done, true)]);
        assert!(matches!(&c.messages[ext], Msg::Tool(r) if r.image == Some(4)));
        for i in 0..EXTERNAL_ROWS + 50 {
            let row = c.called("set_frame", format!("frame {i}"), true);
            c.finish(row, Status::Done, None);
        }
        let all = rows(&c);
        assert_eq!(all.iter().filter(|r| r.3).count(), EXTERNAL_ROWS);
        assert_eq!(all.iter().filter(|r| !r.3).count(), 1, "the chat's own rows stay");
        assert_eq!(all.last().unwrap().1, format!("frame {}", EXTERNAL_ROWS + 49));
        assert!(matches!(c.messages[0], Msg::User(_)));
    }

    #[test]
    fn copy_chat_text() {
        let mut c = Chat::default();
        c.messages.push(Msg::User("hi".into()));
        c.messages.push(Msg::Claude("Done.".into()));
        let r = c.called("set_frame", "frame 3".into(), false);
        c.finish(r, Status::Error("No scene".into()), None);
        c.called("get_scene", String::new(), true);
        c.messages.push(Msg::Undo(1));
        assert_eq!(c.text(), "You: hi\n\nClaude: Done.\n\n  [Frame frame 3: failed: No scene]\n\n  [another Claude app: Looked at the scene]");
    }

    /// The summaries the web app showed (src/assistant/client.ts), and the native-only tools'.
    #[test]
    fn summaries() {
        let s = |n: &str, a: Value| summary(n, &a);
        assert_eq!(s("draw_shapes", json!({ "model_id": 2, "shapes": [{}, {}] })), "2 shapes in model 2");
        assert_eq!(s("draw_shapes", json!({ "model_id": 2, "shapes": [{}] })), "1 shape in model 2");
        assert_eq!(s("set_voxels", json!({ "model_id": 0, "voxels": [[0, 0, 0, 1]] })), "1 voxel in model 0");
        assert_eq!(s("add_model", json!({ "name": "tower", "size": [9, 9, 20], "position": [0, 0, 10] })), "\"tower\" 9×9×20");
        assert_eq!(s("set_settings", json!({ "values": { "cam.yaw": 30, "sun.pitch": 15 } })), "cam.yaw, sun.pitch");
        assert_eq!(s("set_object_animation", json!({ "object_id": 4, "keyframes": [{}, {}] })), "object 4, 2 keys");
        assert_eq!(s("move_object", json!({ "object_id": 4, "position": [1, 2, 3] })), "object 4 → 1, 2, 3");
        assert_eq!(s("set_material", json!({ "index": 9, "type": "glass" })), "colour 9: glass");
        assert_eq!(s("set_palette", json!({ "colors": [{}, {}, {}] })), "3 colours");
        assert_eq!(s("set_frame", json!({ "frame": 12 })), "frame 12");
        assert_eq!(s("set_object", json!({ "object_id": 4, "move_by": [0, 0, 5], "rotate": 1, "hidden": false })), "object 4 by 0, 0, 5, 90°, shown");
        assert_eq!(s("set_object", json!({ "object_id": 4, "hidden": true })), "object 4, hidden");
        assert_eq!(s("duplicate_object", json!({ "object_id": 4, "offset": [10, 0, 0] })), "object 4 → +10, 0, 0");
        assert_eq!(s("duplicate_object", json!({ "object_id": 4 })), "object 4");
        assert_eq!(s("delete_object", json!({ "object_id": 4 })), "object 4");
        assert_eq!(s("resize_model", json!({ "model_id": 1, "size": [8, 8, 8] })), "model 1 → 8×8×8");
        assert_eq!(s("set_layer", json!({ "layer_id": 3, "hidden": true })), "layer 3 hidden");
        assert_eq!(s("set_camera_keyframes", json!({ "keyframes": [{}, {}], "end_frame": 119 })), "2 keys, end 119");
        assert_eq!(s("set_key_ease", json!({ "target": "camera", "ease": "smooth" })), "camera to smooth");
        assert_eq!(s("set_key_ease", json!({ "target": 6, "ease": "hold" })), "object 6 to hold");
        assert_eq!(s("undo", json!({})), "1 step");
        assert_eq!(s("get_scene", json!({})), "");
        assert_eq!(s("render_preview", Value::Null), "");
        // Long ones are cut, on a character boundary.
        let long = s("report_bug", json!({ "title": "é".repeat(300) }));
        assert_eq!(long.chars().count(), 80);
        assert!(long.ends_with('…'));
        assert_eq!(label("render_preview"), "Rendered a preview");
        assert_eq!(label("some_new_tool"), "some new tool");
    }

    /// Copy chat gives replies as Claude wrote them, Markdown marks and all.
    #[test]
    fn copy_chat_keeps_the_markdown_as_written() {
        let reply = "**Where it is:** on the roof\n\n- `add_model` first\n- [docs](https://example.com)";
        let chat = Chat { messages: vec![Msg::User("where?".into()), Msg::Claude(reply.into())], ..Default::default() };
        assert_eq!(chat.text(), format!("You: where?\n\nClaude: {reply}"));
        // What is shown has no marks.
        let blocks = crate::markdown::parse(reply);
        assert_eq!(blocks.len(), 3);
        assert!(!format!("{blocks:?}").contains("**"));
    }

    /// Every program the app starts goes through `quiet_command` (no console window on
    /// Windows): nothing in the app or the renderer crate builds a `Command` of its own.
    #[test]
    fn every_child_process_is_started_without_a_window() {
        let needle = concat!("Command::", "new(");
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut dirs = vec![root.join("src"), root.join("../src")];
        let (mut files, mut found) = (0, vec![]);
        while let Some(dir) = dirs.pop() {
            for e in std::fs::read_dir(&dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    dirs.push(p);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    files += 1;
                    let n = std::fs::read_to_string(&p).unwrap().matches(needle).count();
                    if n > 0 {
                        found.push((p.file_name().unwrap().to_string_lossy().to_string(), n));
                    }
                }
            }
        }
        assert!(files > 30);
        assert_eq!(found, [("coordinator.rs".to_string(), 1)], "start programs with magic_prism::coordinator::quiet_command");
    }

    /// Every tool the app offers has a label of its own (not just its name with spaces).
    #[test]
    fn every_tool_has_a_label() {
        for d in tools::defs().as_array().unwrap() {
            let name = d["name"].as_str().unwrap();
            assert_ne!(label(name), name.replace('_', " "), "{name} has no label in assistant.rs");
        }
    }

    #[test]
    fn result_status() {
        assert_eq!(status_of(&tools::text("Changed 4 voxels")), Status::Done);
        assert_eq!(status_of(&tools::error("No model 9")), Status::Error("No model 9".into()));
        assert_eq!(status_of(&json!({ "content": [], "isError": true })), Status::Error("failed".into()));
    }

    #[test]
    fn shrinking_previews() {
        // Small enough: unchanged.
        let px: Vec<u8> = (0..4 * 3 * 4).map(|i| i as u8).collect();
        assert_eq!(shrink(4, 3, &px, 640), (4, 3, px.clone()));
        // 4×2 → 2×1 by averaging 2×2 blocks.
        let mut px = vec![];
        for v in [0u8, 100, 10, 30, 200, 100, 50, 70] {
            px.extend([v, v, v, 255]);
        }
        let (w, h, out) = shrink(4, 2, &px, 2);
        assert_eq!((w, h), (2, 1));
        assert_eq!(out, vec![100, 100, 100, 255, 40, 40, 40, 255]);
        // A size that doesn't divide evenly still fits and has the right length.
        let px = vec![255u8; 1601 * 900 * 4];
        let (w, h, out) = shrink(1601, 900, &px, 640);
        assert!(w <= 640 && h <= 640 && w >= 500);
        assert_eq!(out.len(), (w * h * 4) as usize);
        assert!(out.iter().all(|&v| v == 255));
    }

    /// Only the last few previews are kept; ids stay valid for the ones that are, and clearing
    /// (New chat) drops them all.
    #[test]
    fn kept_previews_are_capped() {
        let mut k = Kept::new(3);
        let ids: Vec<u64> = (0..5).map(|i| k.push(i * 10)).collect();
        assert_eq!(k.len(), 3);
        assert_eq!(k.get(ids[0]), None);
        assert_eq!(k.get(ids[1]), None);
        assert_eq!(k.get(ids[2]), Some(&20));
        assert_eq!(k.get(ids[4]), Some(&40));
        *k.get_mut(ids[4]).unwrap() = 41;
        assert_eq!(k.get(ids[4]), Some(&41));
        k.clear();
        assert_eq!(k.len(), 0);
        assert_eq!(k.get(ids[4]), None);
        // Ids aren't reused after a clear.
        assert!(k.push(1) > ids[4]);
    }

    #[test]
    fn requests_from_the_panel() {
        assert!(from_panel("from=panel", false));
        assert!(from_panel("a=1&from=panel", false));
        assert!(from_panel("", true));
        assert!(!from_panel("", false));
        assert!(!from_panel("from=panels", false));
    }
}
