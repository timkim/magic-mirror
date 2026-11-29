//! The assistant column: chat with Claude about the open scene. Like the web app's bridge
//! (tools/assistant.ts), each message runs Claude Code (`claude -p`) on this PC with Magic
//! Mirror's tools, so it uses the person's own Claude login and no API key.
//!
//! The tools are served over MCP from inside the app on 127.0.0.1 only. Other Claude apps on
//! this PC can use them too: `claude mcp add --transport http magic-mirror http://localhost:PORT/mcp`.

use crate::theme;
use crate::tools;
use eframe::egui::{self, RichText};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A tool call from Claude, waiting for the UI thread to run it.
pub struct ToolCall {
    pub name: String,
    pub args: Value,
    pub reply: Sender<Value>,
}

enum Msg {
    User(String),
    Claude(String),
    Tool(String),
    Error(String),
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
    messages: Vec<Msg>,
    input: String,
    session: Option<String>,
    run: Option<Run>,
    files: Option<(PathBuf, PathBuf)>,
}

fn rpc(msg: &Value, calls: &Sender<ToolCall>, ctx: &egui::Context) -> Option<Value> {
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
            if calls.send(ToolCall { name: name.clone(), args: msg["params"]["arguments"].clone(), reply: tx }).is_err() {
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
            if req.url() != "/mcp" || req.method() != &tiny_http::Method::Post {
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
                Value::Array(b) => b.iter().filter_map(|m| rpc(m, &calls, &ctx)).collect(),
                m => rpc(m, &calls, &ctx).into_iter().collect(),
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

/// Start Claude Code; on Windows npm installs it as claude.cmd, which Command finds by name.
fn spawn(claude: &str, args: &[String]) -> std::io::Result<Child> {
    let go = |cmd: &str| Command::new(cmd).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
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
        let mut a = Assistant { port, calls: rx, claude: "claude".into(), version: Default::default(), messages: vec![], input: String::new(), session: None, run: None, files: None };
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
        std::fs::write(&mcp, json!({ "mcpServers": { "magic-mirror": { "type": "http", "url": format!("http://127.0.0.1:{port}/mcp") } } }).to_string()).map_err(|e| e.to_string())?;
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
        self.messages.push(Msg::User(text.clone()));
        let (mcp, prompt) = match self.config_files() {
            Ok(f) => f,
            Err(e) => return self.messages.push(Msg::Error(e)),
        };
        let mut args: Vec<String> = ["-p", "--output-format", "stream-json", "--verbose", "--include-partial-messages", "--strict-mcp-config", "--tools", "", "--allowedTools", "mcp__magic-mirror"].iter().map(|s| s.to_string()).collect();
        args.extend(["--mcp-config".into(), mcp.display().to_string(), "--append-system-prompt-file".into(), prompt.display().to_string()]);
        if let Some(s) = &self.session {
            args.extend(["--resume".into(), s.clone()]);
        }
        let mut child = match spawn(&self.claude, &args) {
            Ok(c) => c,
            Err(e) => return self.messages.push(Msg::Error(format!("Couldn't start Claude Code (\"{}\"): {e}. Install it, run \"claude\" once to sign in, then try again.", self.claude))),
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
    }

    fn stop(&mut self) {
        if let Some(mut r) = self.run.take() {
            let _ = r.child.kill();
            self.messages.push(Msg::Error("Stopped".into()));
        }
    }

    fn drain(&mut self) {
        let Some(run) = &mut self.run else { return };
        let mut done = false;
        for e in run.events.try_iter() {
            match e {
                Event::Session(s) => self.session = Some(s),
                Event::Text(t) => match self.messages.last_mut() {
                    Some(Msg::Claude(s)) => s.push_str(&t),
                    _ => self.messages.push(Msg::Claude(t)),
                },
                Event::Tool(n) => self.messages.push(Msg::Tool(n)),
                Event::Error(e) => self.messages.push(Msg::Error(e)),
                Event::Done => done = true,
            }
        }
        if done {
            if let Some(mut r) = self.run.take() {
                let _ = r.child.wait();
            }
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        self.drain();
        ui.horizontal(|ui| {
            ui.label(RichText::new("Assistant").text_style(egui::TextStyle::Heading));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(!self.messages.is_empty() && self.run.is_none(), egui::Button::new("New chat")).clicked() {
                    self.messages.clear();
                    self.session = None;
                }
                if ui.add_enabled(!self.messages.is_empty(), egui::Button::new("Copy chat")).on_hover_text("Copy the whole conversation").clicked() {
                    let all: Vec<String> = self
                        .messages
                        .iter()
                        .map(|m| match m {
                            Msg::User(t) => format!("You: {t}"),
                            Msg::Claude(t) => format!("Claude: {t}"),
                            Msg::Tool(n) => format!("  [{n}]"),
                            Msg::Error(e) => format!("  ! {e}"),
                        })
                        .collect();
                    ui.ctx().copy_text(all.join("\n\n"));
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
        egui::ScrollArea::vertical().max_height((ui.available_height() - input_h - 40.0).max(80.0)).stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
            if self.messages.is_empty() {
                ui.label(theme::dim("Ask Claude to build or change something in the scene, set up a camera move, or render it on the farm. It can see the scene, edit voxels and objects, change settings and look at previews."));
            }
            for m in &self.messages {
                match m {
                    Msg::User(t) => {
                        egui::Frame::new().fill(theme::SLAB).corner_radius(6).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
                            ui.add(egui::Label::new(t).selectable(true));
                        });
                    }
                    Msg::Claude(t) => {
                        // Code blocks (```) in monospace; everything selectable.
                        for (k, part) in t.split("```").enumerate() {
                            if k % 2 == 1 {
                                let code = part.split_once('\n').map(|(first, rest)| if first.trim().chars().all(|c| c.is_alphanumeric()) { rest } else { part }).unwrap_or(part);
                                egui::Frame::new().fill(theme::WELL).corner_radius(4).inner_margin(egui::Margin::symmetric(8, 6)).show(ui, |ui| {
                                    ui.add(egui::Label::new(RichText::new(code.trim_end()).monospace()).selectable(true));
                                });
                            } else if !part.trim().is_empty() {
                                ui.add(egui::Label::new(part.trim()).selectable(true));
                            }
                        }
                        if ui.small_button(format!("{} Copy", crate::icons::COPY)).on_hover_text("Copy this reply").clicked() {
                            ui.ctx().copy_text(t.clone());
                        }
                    }
                    Msg::Tool(n) => {
                        ui.label(RichText::new(format!("{} {}", crate::icons::WRENCH, n.replace('_', " "))).small().color(theme::DIM));
                    }
                    Msg::Error(e) => {
                        ui.label(RichText::new(e).small().color(egui::Color32::from_rgb(0xf0, 0x80, 0x70)));
                    }
                }
                ui.add_space(4.0);
            }
            if self.run.is_some() {
                ui.label(theme::dim("…"));
            }
        });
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
