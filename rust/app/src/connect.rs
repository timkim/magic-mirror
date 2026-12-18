//! Letting Claude apps on this PC use Magic Mirror. The app serves its tools (tools.rs) over MCP
//! at a fixed address on this PC only, `http://127.0.0.1:8791/mcp`, so Claude desktop or Claude
//! Code can build and change the open scene while it is on screen:
//! `claude mcp add --transport http magic-mirror http://127.0.0.1:8791/mcp`.
//!
//! The server is on unless switched off ("Let Claude apps on this PC use this app", in the
//! History panel and the preferences). A second copy of the app finds the address taken and
//! runs without it, saying so: there is no fallback port, because the Claude apps are set up
//! with this one address and would quietly keep talking to the first copy anyway.
//!
//! Tool calls run on the UI thread between frames (`connect_tick`). Steps they make go in the
//! history as Claude's, under the tool's name (edit/history.rs); calls that change nothing
//! (get_scene, render_preview…) are listed as Claude's activity in the History panel.

use crate::edit::Actor;
use crate::tools;
use eframe::egui;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

/// The one address Claude apps are given.
pub const PORT: u16 = 8791;

pub fn address(port: u16) -> String {
    format!("http://127.0.0.1:{port}/mcp")
}

/// The command that adds Magic Mirror to Claude Code.
pub fn claude_code_command(port: u16) -> String {
    format!("claude mcp add --transport http magic-mirror {}", address(port))
}

/// What a connecting Claude app is told first (MCP `instructions`): what the app is, the rules
/// that matter for using the tools well (from the old assistant's prompt, tools::GUIDE), and how
/// its changes show.
pub fn instructions() -> String {
    format!(
        "Magic Mirror is open on the user's PC, showing one scene; these tools work on whatever scene is open in it, live. Every change you make is one step in the app's History panel, marked as made by Claude, and the user can step back through it (the undo tool does the same). Look before you change things (get_scene, list_objects). Don't save (save_vox) unless the user asks: the user saves.\n\n{}",
        tools::GUIDE
    )
}

/// The answer to a Claude app's `initialize` (its `params`): the protocol version it asked for,
/// tools only, and the instructions. The stdio bridge (bridge.rs) answers with the same.
pub fn initialize_result(params: &Value) -> Value {
    json!({
        "protocolVersion": params["protocolVersion"].as_str().unwrap_or("2025-06-18"),
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": { "name": "magic-mirror", "title": "Magic Mirror", "version": env!("CARGO_PKG_VERSION") },
        "instructions": instructions(),
    })
}

/// How long a tool call may take on the app's side before the server stops waiting (big scenes:
/// open_file, import_file, render_preview).
pub const CALL_WAIT: Duration = Duration::from_secs(600);

/// The header the stdio bridge sends: with it, a session id this server didn't issue (one from
/// before the app was restarted) gets 404, as MCP says, so the bridge connects again before its
/// call runs and the call is still shown as made by its Claude app. Without it (Claude Code)
/// such requests are served as before.
pub const BRIDGE_HEADER: &str = "X-Magic-Mirror-Bridge";

/// A tool call from a Claude app, waiting for the UI thread to run it.
pub struct ToolCall {
    pub name: String,
    pub args: Value,
    pub reply: Sender<Value>,
    /// The name the Claude app gave when it connected (MCP clientInfo), if it did.
    pub client: Option<String>,
}

/// Whether the server is listening.
#[derive(Clone, Debug, PartialEq)]
pub enum Serving {
    /// Switched off.
    Off,
    On(u16),
    /// Something else on this PC already listens at the address (most likely another copy of
    /// the app).
    Taken(u16),
    Failed(String),
}

/// A tool call that made no step in the history (it looked, rendered, saved or failed).
#[derive(Clone, Debug, PartialEq)]
pub struct Activity {
    pub tool: String,
    pub client: Option<String>,
    pub at: SystemTime,
    /// Its error, when it failed.
    pub error: Option<String>,
}

/// How many activity rows are kept.
pub const ACTIVITY: usize = 8;

pub struct Connect {
    pub state: Serving,
    pub port: u16,
    calls: Receiver<ToolCall>,
    tx: Sender<ToolCall>,
    server: Option<Arc<tiny_http::Server>>,
    ctx: Option<egui::Context>,
    /// Connected Claude apps by MCP session id: the name each gave.
    clients: Arc<Mutex<HashMap<String, String>>>,
    /// Newest first.
    pub activity: VecDeque<Activity>,
}

/// Tool calls go to the app through `calls`; the repaint wakes it up to run them.
fn rpc(msg: &Value, calls: &Sender<ToolCall>, ctx: &Option<egui::Context>, client: &Option<String>) -> Option<Value> {
    let id = msg.get("id").cloned();
    let reply = |result: Value| Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    let err = |code: i32, m: String| Some(json!({ "jsonrpc": "2.0", "id": id.clone().unwrap_or(Value::Null), "error": { "code": code, "message": m } }));
    match msg["method"].as_str().unwrap_or("") {
        "initialize" => reply(initialize_result(&msg["params"])),
        "ping" => reply(json!({})),
        "tools/list" => reply(json!({ "tools": tools::defs() })),
        "tools/call" => {
            let name = msg["params"]["name"].as_str().unwrap_or("").to_string();
            if !tools::defs().as_array().unwrap().iter().any(|d| d["name"] == name.as_str()) {
                return err(-32602, format!("Unknown tool {name}"));
            }
            let (tx, rx) = channel();
            if calls.send(ToolCall { name: name.clone(), args: msg["params"]["arguments"].clone(), reply: tx, client: client.clone() }).is_err() {
                return reply(tools::error("Magic Mirror is closing"));
            }
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
            match rx.recv_timeout(CALL_WAIT) {
                Ok(v) => reply(v),
                Err(_) => reply(tools::error(format!("Magic Mirror didn't answer {name} within {} minutes.", CALL_WAIT.as_secs() / 60))),
            }
        }
        _ if id.is_none() || id == Some(Value::Null) => None,
        m => err(-32601, format!("Method not found: {m}")),
    }
}

/// The name a Claude app gave in its initialize request.
fn client_name(msg: &Value) -> Option<String> {
    let info = &msg["params"]["clientInfo"];
    info["title"].as_str().or(info["name"].as_str()).map(|s| s.chars().take(60).collect())
}

/// A session id for a newly connected Claude app.
fn session_id() -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let t = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("mm-{:x}-{:x}-{n}", std::process::id(), t)
}

fn serve(server: Arc<tiny_http::Server>, calls: Sender<ToolCall>, ctx: Option<egui::Context>, clients: Arc<Mutex<HashMap<String, String>>>) {
    for mut req in server.incoming_requests() {
        let (calls, ctx, clients) = (calls.clone(), ctx.clone(), clients.clone());
        std::thread::spawn(move || {
            let header = |k: &str, v: &str| tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap();
            let path = req.url().split_once('?').map_or(req.url(), |p| p.0).to_string();
            if path != "/mcp" || req.method() != &tiny_http::Method::Post {
                let _ = req.respond(tiny_http::Response::from_string("POST JSON-RPC messages to /mcp").with_status_code(405));
                return;
            }
            let session = req.headers().iter().find(|h| h.field.equiv("Mcp-Session-Id")).map(|h| h.value.as_str().to_string());
            let strict = req.headers().iter().any(|h| h.field.equiv(BRIDGE_HEADER));
            let mut body = String::new();
            let _ = req.as_reader().take(64 << 20).read_to_string(&mut body);
            let parsed: Value = match serde_json::from_str(&body) {
                Ok(v) => v,
                Err(_) => {
                    let _ = req.respond(tiny_http::Response::from_string(json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "Parse error" } }).to_string()).with_status_code(400).with_header(header("Content-Type", "application/json")));
                    return;
                }
            };
            let msgs: Vec<&Value> = match &parsed {
                Value::Array(b) => b.iter().collect(),
                m => vec![m],
            };
            // A new connection gets a session, which says who it is on its later requests.
            let mut new_session = None;
            let init = msgs.iter().find(|m| m["method"] == "initialize");
            if strict && init.is_none() && session.as_ref().is_some_and(|s| !clients.lock().unwrap().contains_key(s)) {
                let _ = req.respond(tiny_http::Response::from_string(json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32001, "message": "Session not found" } }).to_string()).with_status_code(404).with_header(header("Content-Type", "application/json")));
                return;
            }
            if let Some(init) = init {
                let id = session_id();
                clients.lock().unwrap().insert(id.clone(), client_name(init).unwrap_or_default());
                new_session = Some(id);
            }
            let client = new_session.as_ref().or(session.as_ref()).and_then(|s| clients.lock().unwrap().get(s).cloned()).filter(|c| !c.is_empty());
            let out: Vec<Value> = msgs.iter().filter_map(|m| rpc(m, &calls, &ctx, &client)).collect();
            let mut r = if out.is_empty() {
                tiny_http::Response::from_string("").with_status_code(202)
            } else {
                let body = if parsed.is_array() { Value::Array(out) } else { out.into_iter().next().unwrap() };
                tiny_http::Response::from_string(body.to_string()).with_header(header("Content-Type", "application/json"))
            };
            if let Some(s) = new_session {
                r = r.with_header(header("Mcp-Session-Id", &s));
            }
            let _ = req.respond(r);
        });
    }
}

impl Connect {
    /// Not listening yet: `set_enabled` starts it (from the preferences, when the app starts).
    pub fn new(ctx: Option<egui::Context>) -> Self {
        let (tx, calls) = channel();
        Connect { state: Serving::Off, port: PORT, calls, tx, server: None, ctx, clients: Default::default(), activity: VecDeque::new() }
    }

    /// Start or stop listening. Returns a line for the log when that changed anything.
    pub fn set_enabled(&mut self, on: bool) -> Option<String> {
        if !on {
            if let Some(s) = self.server.take() {
                // Ends the serving thread, which drops the last handle and closes the socket.
                s.unblock();
            }
            let was = std::mem::replace(&mut self.state, Serving::Off);
            return (was != Serving::Off).then(|| "Stopped serving Claude apps".into());
        }
        if self.server.is_some() {
            return None;
        }
        match tiny_http::Server::http(("127.0.0.1", self.port)) {
            Ok(s) => {
                let s = Arc::new(s);
                let (s2, tx, ctx, clients) = (s.clone(), self.tx.clone(), self.ctx.clone(), self.clients.clone());
                std::thread::spawn(move || serve(s2, tx, ctx, clients));
                self.server = Some(s);
                self.state = Serving::On(self.port);
                Some(format!("Serving Claude apps at {}", address(self.port)))
            }
            Err(e) if e.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::AddrInUse) => {
                self.state = Serving::Taken(self.port);
                Some(format!("Not serving Claude apps: {}", taken_text(self.port)))
            }
            Err(e) => {
                self.state = Serving::Failed(e.to_string());
                Some(format!("Couldn't serve Claude apps at {}: {e}", address(self.port)))
            }
        }
    }

    pub fn enabled(&self) -> bool {
        !matches!(self.state, Serving::Off)
    }

    /// Tool calls waiting to run on the UI thread.
    pub fn pending(&self) -> Vec<ToolCall> {
        self.calls.try_iter().collect()
    }

    /// Note a call that made no step.
    pub fn note(&mut self, a: Activity) {
        self.activity.push_front(a);
        self.activity.truncate(ACTIVITY);
    }

    /// The connection line under the History panel's heading.
    pub fn status_text(&self) -> String {
        match &self.state {
            Serving::Off => "Claude apps can't use this app (switched off)".into(),
            Serving::On(p) => format!("Claude apps on this PC can use this app at 127.0.0.1:{p}"),
            Serving::Taken(p) => taken_text(*p),
            Serving::Failed(e) => format!("Couldn't serve Claude apps: {e}"),
        }
    }
}

fn taken_text(port: u16) -> String {
    format!("Another Magic Mirror is already serving Claude apps on this PC (127.0.0.1:{port} is in use), so this one isn't. Close the other one and switch this back on to use this one.")
}

/// A tool's name as the activity strip shows it.
pub fn label(name: &str) -> String {
    match name {
        "get_scene" => "Looked at the scene",
        "list_objects" => "Listed objects",
        "get_object" => "Read an object",
        "get_model" => "Read a model",
        "set_voxels" => "Set voxels",
        "draw_shapes" => "Drew shapes",
        "add_model" => "Added a model",
        "move_object" => "Moved an object",
        "set_object" => "Changed an object",
        "duplicate_object" => "Duplicated",
        "delete_object" => "Deleted",
        "resize_model" => "Resized a model",
        "set_layer" => "Changed a layer",
        "set_object_animation" => "Animated",
        "set_palette" => "Set the palette",
        "set_material" => "Set a material",
        "list_settings" => "Read settings",
        "set_settings" => "Changed settings",
        "set_lights" => "Set the lights",
        "set_camera_keyframes" => "Set camera keys",
        "group_objects" => "Grouped",
        "ungroup" => "Ungrouped",
        "set_key_ease" => "Set key ease",
        "set_frame" => "Went to a frame",
        "render_preview" => "Rendered a preview",
        "undo" => "Undid",
        "save_vox" => "Saved .vox",
        "render_on_farm" => "Sent to the farm",
        "farm_status" => "Checked the farm",
        "get_app_log" => "Read the log",
        "report_bug" => "Filed a bug report",
        "list_bugs" => "Read the bug list",
        "list_assets" => "Browsed the library",
        "place_asset" => "Placed an asset",
        "save_asset" => "Saved to library",
        "open_file" => "Opened a file",
        "new_scene" => "New scene",
        "import_file" => "Imported a file",
        "get_selection" => "Read the selection",
        "select_objects" => "Selected objects",
        "get_view" => "Looked at the view",
        "set_current_layer" => "Set the current layer",
        other => return other.replace('_', " "),
    }
    .to_string()
}

/// The name of a history step a tool call made: what it does, and to what when that is short.
pub fn step_label(name: &str, a: &Value) -> String {
    let verb = match name {
        "set_voxels" => "Set voxels",
        "draw_shapes" => "Draw shapes",
        "add_model" => "Add model",
        "move_object" => "Move object",
        "set_object" => "Change object",
        "duplicate_object" => "Duplicate object",
        "delete_object" => "Delete object",
        "resize_model" => "Resize model",
        "set_layer" => "Change layer",
        "set_object_animation" => "Animate object",
        "set_palette" => "Set palette",
        "set_material" => "Set material",
        "set_settings" => "Change settings",
        "set_lights" => "Set lights",
        "set_camera_keyframes" => "Set camera keys",
        "group_objects" => "Group objects",
        "ungroup" => "Ungroup",
        "set_key_ease" => "Set key ease",
        "place_asset" => "Place asset",
        other => return label(other),
    };
    let s = summary(name, a);
    if s.is_empty() {
        verb.to_string()
    } else {
        format!("{verb}: {s}")
    }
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

/// A tool's answer's error text, when it failed (MCP's `isError`).
pub fn error_of(result: &Value) -> Option<String> {
    if result["isError"].as_bool() != Some(true) {
        return None;
    }
    let text = result["content"].as_array().and_then(|c| c.iter().find_map(|c| c["text"].as_str())).unwrap_or("failed");
    Some(if text.chars().count() > 200 { text.chars().take(199).chain(['…']).collect() } else { text.to_string() })
}

impl crate::app::MirrorApp {
    /// Once a frame, between frames: run the tool calls that are waiting. Their steps go in the
    /// history as Claude's, named after the tool; calls that make none are noted as activity.
    pub fn connect_tick(&mut self) {
        for call in self.connect.pending() {
            let r = self.run_claude_tool(&call.name, &call.args, call.client.clone());
            let _ = call.reply.send(r);
        }
    }

    /// Run one tool call as Claude (`client`: the Claude app's name).
    pub fn run_claude_tool(&mut self, name: &str, args: &Value, client: Option<String>) -> Value {
        let len = self.editor.begin_call(Actor::Claude { tool: name.to_string(), client: client.clone() });
        let r = self.run_tool(name, args);
        self.editor.record_call_selection(len, self.scene.as_ref().map(|s| &s.baker.file));
        if !self.editor.end_call(len, &step_label(name, args)) {
            self.connect.note(Activity { tool: name.to_string(), client, at: SystemTime::now(), error: error_of(&r) });
        }
        r
    }
}

#[cfg(test)]
impl Connect {
    /// The calls the server passes on, for a test's stand-in for the app.
    pub fn take_calls(&mut self) -> Receiver<ToolCall> {
        std::mem::replace(&mut self.calls, channel().1)
    }

    /// Pass calls on to where `other`'s go (a test's app opened again).
    pub fn set_calls_from(&mut self, other: &Connect) {
        self.tx = other.tx.clone();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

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
        assert_eq!(s("resize_model", json!({ "model_id": 1, "size": [8, 8, 8] })), "model 1 → 8×8×8");
        assert_eq!(s("set_layer", json!({ "layer_id": 3, "hidden": true })), "layer 3 hidden");
        assert_eq!(s("set_camera_keyframes", json!({ "keyframes": [{}, {}], "end_frame": 119 })), "2 keys, end 119");
        assert_eq!(s("set_key_ease", json!({ "target": "camera", "ease": "smooth" })), "camera to smooth");
        assert_eq!(s("set_key_ease", json!({ "target": 6, "ease": "hold" })), "object 6 to hold");
        assert_eq!(s("undo", json!({})), "1 step");
        assert_eq!(s("get_scene", json!({})), "");
        let long = s("report_bug", json!({ "title": "é".repeat(300) }));
        assert_eq!(long.chars().count(), 80);
        assert!(long.ends_with('…'));
        assert_eq!(step_label("move_object", &json!({ "object_id": 4, "position": [1, 2, 3] })), "Move object: object 4 → 1, 2, 3");
        assert_eq!(step_label("set_lights", &json!({ "layer_on": false })), "Set lights: layer off");
        assert_eq!(label("some_new_tool"), "some new tool");
    }

    /// Every tool has a name of its own in the activity strip (not just its name with spaces).
    #[test]
    fn every_tool_has_a_label() {
        for d in tools::defs().as_array().unwrap() {
            let name = d["name"].as_str().unwrap();
            assert_ne!(label(name), name.replace('_', " "), "{name} has no label in connect.rs");
        }
    }

    #[test]
    fn errors_of_results() {
        assert_eq!(error_of(&tools::text("Changed 4 voxels")), None);
        assert_eq!(error_of(&tools::error("No model 9")), Some("No model 9".into()));
        assert_eq!(error_of(&json!({ "content": [], "isError": true })), Some("failed".into()));
    }

    /// What a connecting Claude app is told keeps the old assistant's rules, and adds how its
    /// changes show and that it saves only when asked.
    #[test]
    fn instructions_carry_the_rules() {
        let i = instructions();
        assert!(i.contains("Z is up"));
        assert!(i.contains("up to 256 per axis"));
        assert!(i.contains("position is the CENTRE of the model's box"));
        assert!(i.contains("History panel"));
        assert!(i.contains("Don't save (save_vox) unless the user asks"));
        assert_eq!(claude_code_command(PORT), "claude mcp add --transport http magic-mirror http://127.0.0.1:8791/mcp");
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

    /// One request to the server: (status, Mcp-Session-Id, body).
    fn post(port: u16, body: &Value, session: Option<&str>) -> (u16, Option<String>, Value) {
        let mut req = ureq::post(&address(port)).set("Content-Type", "application/json").set("Accept", "application/json, text/event-stream");
        if let Some(s) = session {
            req = req.set("Mcp-Session-Id", s);
        }
        match req.send_string(&body.to_string()) {
            Ok(r) => {
                let status = r.status();
                let sid = r.header("Mcp-Session-Id").map(String::from);
                let text = r.into_string().unwrap();
                (status, sid, serde_json::from_str(&text).unwrap_or(Value::Null))
            }
            Err(ureq::Error::Status(c, r)) => (c, None, serde_json::from_str(&r.into_string().unwrap_or_default()).unwrap_or(Value::Null)),
            Err(e) => panic!("{e}"),
        }
    }

    /// The tests that listen at the fixed address take turns.
    pub(crate) static PORT_LOCK: Mutex<()> = Mutex::new(());

    /// Bind the port, retrying while a server just switched off is still letting go of it.
    pub(crate) fn start(c: &mut Connect) {
        for _ in 0..50 {
            c.set_enabled(true);
            if c.state == Serving::On(PORT) {
                return;
            }
            c.set_enabled(false);
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("127.0.0.1:{PORT} stayed busy: {:?}", c.state);
    }

    /// The server at 127.0.0.1:8791 lists the tools and runs a call end to end; the app's side
    /// (here a stand-in thread) gets the call with the Claude app's name. Switched off, nothing
    /// listens; a second server finds the address taken and says so.
    #[test]
    fn serves_tools_at_the_fixed_address() {
        let _turn = PORT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut c = Connect::new(None);
        assert_eq!(c.state, Serving::Off);
        start(&mut c);
        assert!(c.status_text().contains("127.0.0.1:8791"));

        let (status, sid, init) = post(PORT, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "claude-code", "version": "2" } } }), None);
        assert_eq!(status, 200);
        assert_eq!(init["result"]["serverInfo"]["name"], "magic-mirror");
        assert!(init["result"]["instructions"].as_str().unwrap().contains("History panel"));
        let sid = sid.expect("a session id");
        let (status, _, _) = post(PORT, &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }), Some(&sid));
        assert_eq!(status, 202);
        let (_, _, list) = post(PORT, &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }), Some(&sid));
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), tools::defs().as_array().unwrap().len());

        // The app's side: answer one call.
        let calls = std::mem::replace(&mut c.calls, channel().1);
        let app = std::thread::spawn(move || {
            let call = calls.recv_timeout(Duration::from_secs(10)).unwrap();
            let got = (call.name.clone(), call.args.clone(), call.client.clone());
            call.reply.send(tools::text("Frame 12")).unwrap();
            got
        });
        let (_, _, r) = post(PORT, &json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "set_frame", "arguments": { "frame": 12 } } }), Some(&sid));
        assert_eq!(r["result"]["content"][0]["text"], "Frame 12");
        assert_eq!(app.join().unwrap(), ("set_frame".to_string(), json!({ "frame": 12 }), Some("claude-code".to_string())));
        let (_, _, r) = post(PORT, &json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "no_such_tool" } }), Some(&sid));
        assert_eq!(r["error"]["code"], -32602);

        // A second copy finds the address taken.
        let mut second = Connect::new(None);
        second.set_enabled(true);
        assert_eq!(second.state, Serving::Taken(PORT));
        assert!(second.status_text().contains("Another Magic Mirror is already serving Claude apps on this PC"));
        assert!(second.enabled(), "it stays switched on, just without the server");

        // Switched off: nothing listens.
        assert!(c.set_enabled(false).is_some());
        assert_eq!(c.state, Serving::Off);
        let mut closed = false;
        for _ in 0..50 {
            if std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], PORT).into(), Duration::from_millis(200)).is_err() {
                closed = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(closed, "still listening after being switched off");
        // And on again (the second copy can have it now).
        start(&mut second);
        second.set_enabled(false);
    }
}
