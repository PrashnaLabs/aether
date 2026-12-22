//! Any agent that speaks the Agent Client Protocol (agentclientprotocol.com,
//! v1): JSON-RPC lines over the stdio of a command the user sets.

use std::collections::{HashMap, HashSet};
use std::io::{BufReader, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::channel::mpsc::UnboundedSender;
use serde_json::{Value, json};

use aether_core::{
    AccessMode, Answer, Approval, ApprovalKind, ApprovalOption, Ask, Attachment, MutexExt, Notice,
    NoticeKind, NoticeState, ToolCall, ToolDetail, ToolStatus, Update, find_binary,
};

use super::lines::{MAX_LINE, capped_lines, oversized};
use super::record::{self, Recorder};
use super::spawn::{StderrTail, command as spawn_command, visible_stderr};
use super::tool::{Throttle, clip, finish, halted, now_ms, result_text, start};
use super::{Driver, DriverStartOptions, LeadTools};

/// Long, as the command may be an `npx` that downloads the agent first.
const START_TIMEOUT: Duration = Duration::from_secs(120);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const CANCEL_TIMEOUT: Duration = Duration::from_secs(10);
/// The protocol's error code for an agent that isn't signed in.
const AUTH_REQUIRED: i64 = -32000;
const METHOD_NOT_FOUND: i64 = -32601;

/// Splits a command line at spaces outside single or double quotes. No escapes,
/// so Windows paths keep their backslashes.
pub fn split_command(line: &str) -> Vec<String> {
    let (mut words, mut word, mut quote) = (Vec::new(), None::<String>, None);
    for c in line.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => word.get_or_insert_default().push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            None if c.is_whitespace() => words.extend(word.take()),
            None => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    words
}

/// The program a command line starts, found on PATH unless it is a path, and
/// its arguments.
pub fn resolve(line: &str) -> Option<(PathBuf, Vec<String>)> {
    let mut words = split_command(line);
    if words.is_empty() {
        return None;
    }
    let program = words.remove(0);
    let path = if program.contains(['/', '\\']) {
        find_binary("", &program)
    } else {
        find_binary(&program, "")
    };
    path.map(|path| (path, words))
}

pub struct AcpDriver {
    child: Arc<Mutex<Option<Child>>>,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    tx: UnboundedSender<Update>,
    state: Arc<Mutex<State>>,
    resumed: bool,
    rec: Option<Arc<Recorder>>,
}

#[derive(Default)]
struct State {
    next_id: u64,
    pending: HashMap<u64, Sender<Value>>,
    session: String,
    /// `session/load` is replaying the past, which the chat already shows.
    replaying: bool,
    /// Id of the running `session/prompt`.
    prompt: Option<u64>,
    turn: u64,
    accepted: bool,
    cancelled: bool,
    access: AccessMode,
    cwd: PathBuf,
    tools: HashMap<String, Tool>,
    /// Tool calls the user declined.
    denied: HashSet<String>,
    asks: HashMap<u64, Asked>,
    next_ask: u64,
    /// The session's cumulative cost so far; `None` until known.
    spent: Option<f64>,
    /// The model the session was set to.
    model: String,
    options: Value,
    dead: Option<String>,
    stderr: StderrTail,
    /// Lines for the agent, written after the one that queued them.
    outbox: Vec<Value>,
}

/// A tool call's fields as merged from its updates, and the rows they made.
#[derive(Default)]
struct Tool {
    raw: Value,
    started: i64,
    rows: Vec<ToolCall>,
}

struct Asked {
    rpc: Value,
    options: Value,
    tool: String,
}

impl AcpDriver {
    pub fn spawn(opts: DriverStartOptions, tx: UnboundedSender<Update>) -> Self {
        let state = State {
            access: opts.access,
            cwd: opts.cwd.clone(),
            // a resumed session's cost isn't known until its first report
            spent: opts.resume.is_empty().then_some(0.),
            ..State::default()
        };
        let mut me = Self {
            child: Arc::default(),
            stdin: Arc::default(),
            tx,
            state: Arc::new(Mutex::new(state)),
            resumed: false,
            rec: record::from_env("acp", &opts.cwd),
        };
        if let Err(why) = me.launch(&opts) {
            let why = me.state.guard().stderr.fatal(&why);
            me.state.guard().dead = Some(why);
        }
        me
    }

    fn launch(&mut self, opts: &DriverStartOptions) -> Result<(), String> {
        self.startup("startup-spawn", "Starting the agent", NoticeState::Running);
        let (path, args) = resolve(&opts.binary).ok_or_else(|| missing(&opts.binary))?;
        let found =
            DriverStartOptions { binary: path.to_string_lossy().into_owned(), ..opts.clone() };
        let mut cmd = spawn_command(&found, "").ok_or_else(|| missing(&opts.binary))?;
        cmd.args(args).stdin(Stdio::piped()).stdout(Stdio::piped());
        // not `spawn_logged`: the arguments are the user's and may hold a key
        eprintln!("spawning: {}", path.display());
        let mut child = cmd.spawn().map_err(|e| format!("The agent failed to start: {e}"))?;
        *self.stdin.guard() = child.stdin.take();
        if let Some(stdout) = child.stdout.take() {
            self.read(stdout);
        }
        if let Some(stderr) = child.stderr.take() {
            let (tx, state) = (self.tx.clone(), self.state.clone());
            std::thread::spawn(move || {
                for line in capped_lines(BufReader::new(stderr), MAX_LINE).flatten() {
                    state.guard().stderr.push(&line);
                    if visible_stderr(&line) && tx.unbounded_send(Update::Warning(line)).is_err() {
                        return;
                    }
                }
            });
        }
        *self.child.guard() = Some(child);
        self.handshake(opts)?;
        self.startup("startup-spawn", "Starting the agent", NoticeState::Done);
        Ok(())
    }

    fn read(&self, stdout: std::process::ChildStdout) {
        let (tx, state) = (self.tx.clone(), self.state.clone());
        let (stdin, rec) = (self.stdin.clone(), self.rec.clone());
        std::thread::spawn(move || {
            let throttle = Throttle::new(tx);
            for line in capped_lines(BufReader::new(stdout), MAX_LINE) {
                let Some(line) = line else {
                    throttle.send(oversized("acp"));
                    continue;
                };
                if let Some(rec) = &rec {
                    rec.line(&line);
                }
                let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
                let mut s = state.guard();
                if s.dead.is_some() {
                    return;
                }
                for u in map_event(&mut s, &v) {
                    throttle.send(u);
                }
                let outbox = std::mem::take(&mut s.outbox);
                drop(s);
                for line in outbox {
                    send(&stdin, &line);
                }
            }
            let mut s = state.guard();
            // wakes a handshake that waits for a reply
            s.pending.clear();
            if s.dead.is_none() {
                let why = s.stderr.fatal("The agent exited");
                for u in on_exit(&mut s, why) {
                    throttle.send(u);
                }
            }
        });
    }

    fn handshake(&mut self, opts: &DriverStartOptions) -> Result<(), String> {
        let deadline = Instant::now() + START_TIMEOUT;
        let hello = self.request(
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientCapabilities": {
                    "fs": {"readTextFile": false, "writeTextFile": false},
                    "terminal": false,
                },
                "clientInfo": {
                    "name": "aether", "title": "Aether", "version": env!("CARGO_PKG_VERSION"),
                },
            }),
            deadline,
        )?;
        if hello["protocolVersion"] != 1 {
            return Err(format!(
                "The agent speaks version {} of the Agent Client Protocol; Aether speaks version 1",
                hello["protocolVersion"]
            ));
        }
        let can = &hello["agentCapabilities"];
        let mut params = json!({
            "cwd": opts.cwd,
            "mcpServers": opts.lead.as_ref().map(lead_server).into_iter().collect::<Vec<_>>(),
        });
        let how = if !can["sessionCapabilities"]["resume"].is_null() {
            Some("session/resume")
        } else if can["loadSession"] == true {
            Some("session/load")
        } else {
            None
        };
        let mut session = Value::Null;
        if let Some(how) = how.filter(|_| !opts.resume.is_empty()) {
            params["sessionId"] = opts.resume.clone().into();
            self.state.guard().replaying = true;
            // a session that is gone starts over, and the chat's history goes in the prompt
            let loaded = self.request(how, params.clone(), deadline);
            self.state.guard().replaying = false;
            if let Ok(loaded) = loaded {
                session = if loaded.is_object() { loaded } else { json!({}) };
                session["sessionId"] = opts.resume.clone().into();
                self.resumed = true;
            }
        }
        if !self.resumed {
            if let Some(params) = params.as_object_mut() {
                params.remove("sessionId");
            }
            session = self.request("session/new", params, deadline)?;
            self.state.guard().spent = Some(0.);
        }
        let id = session["sessionId"].as_str().ok_or("The agent opened no session")?.to_string();
        {
            let mut s = self.state.guard();
            s.session = id.clone();
            s.options = session["configOptions"].take();
        }
        let _ = self.tx.unbounded_send(Update::Session(id));
        self.pick_model(&opts.model);
        Ok(())
    }

    /// Asks the session for `model`, warning when the agent doesn't offer it.
    fn pick_model(&mut self, model: &str) {
        if model.is_empty() || model == self.state.guard().model {
            return;
        }
        let found = model_option(&self.state.guard().options, model);
        let set = found.ok_or_else(|| "it doesn't offer that model".to_string()).and_then(
            |(option, value)| {
                let session = self.state.guard().session.clone();
                let params = json!({"sessionId": session, "configId": option, "value": value});
                let deadline = Instant::now() + REQUEST_TIMEOUT;
                self.request("session/set_config_option", params, deadline)
            },
        );
        match set {
            Ok(_) => self.state.guard().model = model.into(),
            Err(e) => {
                let why = format!("Couldn't switch the agent to {model}: {e}");
                let _ = self.tx.unbounded_send(Update::Warning(why));
            }
        }
    }

    fn request(&self, method: &str, params: Value, deadline: Instant) -> Result<Value, String> {
        let (tx, rx) = channel();
        let line = {
            let mut s = self.state.guard();
            let (id, line) = call(&mut s, method, params);
            s.pending.insert(id, tx);
            line
        };
        self.write(&line);
        let mut reply = rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| format!("The agent didn't answer {method}"))?;
        if !reply["error"].is_null() {
            return Err(error_text(&reply["error"]));
        }
        Ok(reply["result"].take())
    }

    fn startup(&self, id: &str, text: &str, state: NoticeState) {
        let notice = Notice { state, ..Notice::new(id, NoticeKind::Startup, text) };
        let _ = self.tx.unbounded_send(Update::Notice(notice));
    }

    fn write(&self, v: &Value) {
        if let Some(rec) = &self.rec {
            rec.line(&json!({"aether": v}).to_string());
        }
        send(&self.stdin, v);
    }
}

impl Driver for AcpDriver {
    fn prompt(&mut self, text: String, _images: Vec<Attachment>) {
        let mut s = self.state.guard();
        if let Some(why) = &s.dead {
            let _ = self.tx.unbounded_send(Update::Error(why.clone()));
            let _ = self.tx.unbounded_send(Update::Final(String::new()));
            return;
        }
        let line = on_prompt(&mut s, &text);
        drop(s);
        self.write(&line);
    }

    /// The protocol has no steering, so the caller sends it as the next prompt.
    fn steer(&mut self, _text: String, _images: Vec<Attachment>) -> bool {
        false
    }

    fn set_options(&mut self, model: &str, _effort: &str) -> bool {
        if model.is_empty() && !self.state.guard().model.is_empty() {
            // only a new session knows the agent's own default
            return false;
        }
        self.pick_model(model);
        true
    }

    fn cancel(&mut self) {
        let mut s = self.state.guard();
        let (lines, updates) = on_cancel(&mut s);
        let (turn, running) = (s.turn, s.prompt.is_some());
        drop(s);
        for u in updates {
            let _ = self.tx.unbounded_send(u);
        }
        for line in &lines {
            self.write(line);
        }
        if !running {
            return;
        }
        let (state, tx, child) = (self.state.clone(), self.tx.clone(), self.child.clone());
        std::thread::spawn(move || {
            std::thread::sleep(CANCEL_TIMEOUT);
            let mut s = state.guard();
            if s.prompt.is_some() && s.turn == turn && s.dead.is_none() {
                let why = s.stderr.fatal("The agent did not stop after cancel");
                let out = on_exit(&mut s, why);
                if let Some(child) = child.guard().as_mut() {
                    let _ = child.kill();
                }
                for u in out {
                    let _ = tx.unbounded_send(u);
                }
            }
        });
    }

    fn answer(&mut self, id: u64, answer: Answer) {
        let line = reply(&mut self.state.guard(), id, &answer);
        if let Some(line) = line {
            self.write(&line);
        }
    }

    fn resumed(&self) -> bool {
        self.resumed
    }

    fn alive(&self) -> bool {
        self.state.guard().dead.is_none()
    }

    fn pid(&self) -> Option<u32> {
        self.child.guard().as_ref().map(Child::id)
    }
}

impl Drop for AcpDriver {
    fn drop(&mut self) {
        self.state.guard().dead.get_or_insert_with(|| "The agent's session closed".into());
        // closing stdin is how a stdio agent is told to quit
        self.stdin.guard().take();
        let child = self.child.guard().take();
        if let Some(mut child) = child {
            std::thread::spawn(move || {
                for _ in 0..30 {
                    if !matches!(child.try_wait(), Ok(None)) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                let _ = child.kill();
                let _ = child.wait();
            });
        }
    }
}

fn send(stdin: &Mutex<Option<ChildStdin>>, v: &Value) {
    if let Some(stdin) = stdin.guard().as_mut() {
        let _ = stdin.write_all(format!("{v}\n").as_bytes());
    }
}

/// Why `line` can't start.
pub fn missing(line: &str) -> String {
    match split_command(line).first() {
        None => "Set the command that starts your ACP agent in Settings → Coding agents".into(),
        Some(program) => format!("{program} is not installed, or not on PATH"),
    }
}

/// Aether's own tools, as an MCP server for the session.
fn lead_server(lead: &LeadTools) -> Value {
    json!({
        "name": "aether",
        "command": lead.exe,
        "args": ["mcp"],
        "env": [
            {"name": "AETHER_ORCH_SOCK", "value": lead.sock},
            {"name": "AETHER_ORCH_TOKEN", "value": lead.token},
        ],
    })
}

fn call(s: &mut State, method: &str, params: Value) -> (u64, Value) {
    s.next_id += 1;
    (s.next_id, json!({"jsonrpc": "2.0", "id": s.next_id, "method": method, "params": params}))
}

fn error_text(e: &Value) -> String {
    let message = e["message"].as_str().unwrap_or("unknown error");
    let detail = ["message", "details"].iter().find_map(|k| e["data"][*k].as_str());
    let text = match e["data"].as_str().or(detail).filter(|d| *d != message) {
        Some(detail) => format!("{message}: {detail}"),
        None => message.to_string(),
    };
    if e["code"] == AUTH_REQUIRED {
        return format!(
            "Sign in with the agent's own command in a terminal, then try again ({text})"
        );
    }
    text
}

/// The model option's id and the value that stands for `model`, by value or name.
fn model_option(options: &Value, model: &str) -> Option<(String, String)> {
    let option = options.as_array()?.iter().find(|o| o["category"] == "model")?;
    let values = option["options"].as_array()?.iter().flat_map(|o| match o["options"].as_array() {
        Some(group) => group.iter().collect(),
        None => vec![o],
    });
    let value = values.filter_map(|v| Some((v["value"].as_str()?, v["name"].as_str()))).find(
        |(value, name)| *value == model || name.is_some_and(|n| n.eq_ignore_ascii_case(model)),
    )?;
    Some((option["id"].as_str()?.to_string(), value.0.to_string()))
}

fn on_prompt(s: &mut State, text: &str) -> Value {
    let params = json!({"sessionId": s.session, "prompt": [{"type": "text", "text": text}]});
    let (id, line) = call(s, "session/prompt", params);
    s.prompt = Some(id);
    s.turn += 1;
    s.accepted = false;
    s.cancelled = false;
    s.tools.clear();
    s.denied.clear();
    line
}

fn on_cancel(s: &mut State) -> (Vec<Value>, Vec<Update>) {
    let (mut lines, mut updates) = (vec![], vec![]);
    for (id, asked) in s.asks.drain() {
        lines.push(outcome(&asked.rpc, None));
        updates.push(Update::AskResolved(id));
    }
    if s.prompt.is_some() {
        s.cancelled = true;
        lines.push(json!({
            "jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": s.session},
        }));
    }
    (lines, updates)
}

/// The agent is gone: ends the running turn with `why`.
fn on_exit(s: &mut State, why: String) -> Vec<Update> {
    let mut out = vec![];
    if s.prompt.is_some() {
        out = end_turn(s);
        out.insert(out.len() - 1, Update::Error(why.clone()));
    }
    s.dead = Some(why);
    out
}

/// Closes the turn: open asks, tool rows still running, then the reply.
fn end_turn(s: &mut State) -> Vec<Update> {
    s.prompt = None;
    let mut out: Vec<Update> = s.asks.drain().map(|(id, _)| Update::AskResolved(id)).collect();
    let status = if s.cancelled { ToolStatus::Stopped } else { ToolStatus::Done };
    for (_, tool) in s.tools.drain() {
        let open = tool.rows.into_iter().filter(|r| r.status == ToolStatus::Running);
        out.extend(open.map(|row| Update::Tool(ToolCall { status, ..row })));
    }
    // every word already went out as a Delta
    out.push(Update::Final(String::new()));
    out
}

fn map_event(s: &mut State, v: &Value) -> Vec<Update> {
    match (v["method"].as_str(), &v["id"]) {
        (Some("session/update"), _) => {
            let p = &v["params"];
            let ours = s.session.is_empty() || p["sessionId"] == s.session;
            if ours && !s.replaying { on_update(s, &p["update"]) } else { vec![] }
        }
        (Some("session/request_permission"), id) if !id.is_null() => {
            on_permission(s, id, &v["params"])
        }
        // a notification we don't know
        (Some(_), Value::Null) => vec![],
        (Some(method), id) => {
            let error =
                json!({"code": METHOD_NOT_FOUND, "message": format!("{method} isn't supported")});
            s.outbox.push(json!({"jsonrpc": "2.0", "id": id, "error": error}));
            vec![]
        }
        (None, id) => {
            let Some(id) = id.as_u64() else { return vec![] };
            if let Some(waiter) = s.pending.remove(&id) {
                let _ = waiter.send(v.clone());
                return vec![];
            }
            if s.prompt == Some(id) { on_stop(s, v) } else { vec![] }
        }
    }
}

/// The reply to `session/prompt`, which ends the turn.
fn on_stop(s: &mut State, v: &Value) -> Vec<Update> {
    let mut out = vec![];
    let failed = (!v["error"].is_null() && !s.cancelled).then(|| error_text(&v["error"]));
    if failed.is_none() && !s.accepted {
        out.push(Update::Accepted);
    }
    out.extend(end_turn(s));
    let last = match (failed, v["result"]["stopReason"].as_str()) {
        (Some(e), _) => Update::Error(e),
        (_, Some("max_tokens")) => Update::Warning("The agent hit its output limit".into()),
        (_, Some("max_turn_requests")) => {
            Update::Warning("The agent hit its limit of model calls in one turn".into())
        }
        (_, Some("refusal")) => Update::Warning("The agent refused to go on".into()),
        _ => return out,
    };
    out.insert(out.len() - 1, last);
    out
}

fn on_update(s: &mut State, u: &Value) -> Vec<Update> {
    let kind = u["sessionUpdate"].as_str().unwrap_or_default();
    let mut out = match kind {
        "usage_update" => return usage(s, u),
        "session_info_update" => {
            let title = u["title"].as_str().filter(|t| !t.is_empty());
            return title.map(|t| Update::Title(t.into())).into_iter().collect();
        }
        // a late update belongs to no reply
        _ if s.prompt.is_none() => return vec![],
        "agent_message_chunk" => vec![Update::Delta(text_of(&u["content"]))],
        "agent_thought_chunk" => vec![Update::Thinking(text_of(&u["content"]))],
        "tool_call" | "tool_call_update" => on_tool(s, u),
        "plan" => {
            let mut row =
                start(format!("plan-{}", s.turn), "update_plan", &json!({"plan": u["entries"]}));
            finish(&mut row, "", false);
            vec![Update::Tool(row)]
        }
        _ => return vec![],
    };
    if !std::mem::replace(&mut s.accepted, true) {
        out.insert(0, Update::Accepted);
    }
    out
}

fn usage(s: &mut State, u: &Value) -> Vec<Update> {
    let mut out = vec![];
    out.extend(u["used"].as_u64().map(Update::Usage));
    out.extend(u["size"].as_u64().filter(|w| *w > 0).map(Update::Window));
    if u["cost"]["currency"] == "USD"
        && let Some(total) = u["cost"]["amount"].as_f64()
    {
        // reported for the whole session, wanted per reply
        let new = s.spent.replace(total).map_or(0., |before| total - before);
        if new > 0. {
            out.push(Update::Cost((new * 1e6).round() as u64));
        }
    }
    out
}

fn text_of(content: &Value) -> String {
    content["text"].as_str().unwrap_or_default().to_string()
}

/// Lays an update's non-null fields over what is known of its tool call.
fn merge(raw: &mut Value, update: &Value) {
    if !raw.is_object() {
        *raw = json!({});
    }
    for (key, value) in update.as_object().into_iter().flatten() {
        if !value.is_null() {
            raw[key] = value.clone();
        }
    }
}

fn on_tool(s: &mut State, u: &Value) -> Vec<Update> {
    let Some(id) = u["toolCallId"].as_str() else { return vec![] };
    let tool = s.tools.entry(id.to_string()).or_default();
    if tool.started == 0 {
        tool.started = now_ms();
    }
    merge(&mut tool.raw, u);
    let mut rows = tool_rows(id, &tool.raw);
    for row in &mut rows {
        row.started_ms = Some(tool.started);
        if row.status != ToolStatus::Running {
            row.ms = Some((now_ms() - tool.started).max(0) as u64);
        }
        halted(row, s.denied.contains(id), s.cancelled);
    }
    tool.rows = rows.clone();
    rows.into_iter().map(Update::Tool).collect()
}

/// The diffs in a tool call's content, as (path, block).
fn diffs(raw: &Value) -> Vec<(&str, &Value)> {
    let blocks = raw["content"].as_array().into_iter().flatten();
    blocks.filter(|b| b["type"] == "diff").filter_map(|b| Some((b["path"].as_str()?, b))).collect()
}

/// A tool call's rows: one per file it edits, else one.
fn tool_rows(id: &str, raw: &Value) -> Vec<ToolCall> {
    let blocks = raw["content"].as_array().into_iter().flatten();
    let blocks: Vec<Value> =
        blocks.filter(|b| b["type"] == "content").map(|b| b["content"].clone()).collect();
    let mut output = result_text(&Value::Array(blocks));
    if output.is_empty() {
        output = raw["rawOutput"].as_str().unwrap_or_default().to_string();
    }
    let mut rows: Vec<ToolCall> = diffs(raw)
        .into_iter()
        .enumerate()
        .map(|(i, (path, diff))| {
            let id = if i == 0 { id.to_string() } else { format!("{id}:{i}") };
            match diff["oldText"].as_str() {
                Some(_) => start(id, "edit", diff),
                None => start(id, "write", &json!({"path": path, "content": diff["newText"]})),
            }
        })
        .collect();
    if rows.is_empty() {
        rows.push(plain_row(id, raw));
    }
    for row in &mut rows {
        match raw["status"].as_str() {
            Some("completed") => finish(row, &output, false),
            Some("failed") => finish(row, &output, true),
            _ => super::tool::set_output(&mut row.detail, &output),
        }
    }
    rows
}

fn plain_row(id: &str, raw: &Value) -> ToolCall {
    let (input, title) = (&raw["rawInput"], raw["title"].as_str().unwrap_or_default());
    let text = |keys: &[&str]| keys.iter().find_map(|k| input[*k].as_str());
    let place = &raw["locations"][0];
    let path = place["path"].as_str().or_else(|| text(&["path", "file_path", "filePath"]));
    match raw["kind"].as_str().unwrap_or_default() {
        "execute" => {
            let command = command_of(input).unwrap_or_else(|| title.to_string());
            start(id, "bash", &json!({"command": command, "cwd": text(&["cwd", "workdir"])}))
        }
        "read" if path.is_some() => {
            start(id, "read", &json!({"path": path, "offset": place["line"]}))
        }
        "search" => {
            let pattern = text(&["pattern", "query"]).unwrap_or(title);
            start(id, "search", &json!({"pattern": pattern, "path": path}))
        }
        "fetch" => start(id, "webfetch", &json!({"url": text(&["url", "query"]).unwrap_or(title)})),
        kind => {
            let name = raw["name"].as_str().unwrap_or(kind);
            let mut row = start(id, if name.is_empty() { "tool" } else { name }, input);
            if let Some(line) = title.lines().next().filter(|l| !l.is_empty())
                && matches!(row.detail, ToolDetail::Other { .. })
            {
                row.title = clip(line, 200);
            }
            row
        }
    }
}

/// The command a tool runs, given as a string or a list of words.
fn command_of(input: &Value) -> Option<String> {
    match &input["command"] {
        Value::String(command) => Some(command.clone()),
        Value::Array(words) => {
            Some(words.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "))
        }
        _ => None,
    }
}

/// Whether a request only edits files inside `cwd`, shown as diffs, and none
/// in `.git`, where an edit can run code later.
// ponytail: compares paths as written, so a symlink inside the folder can lead out of it
fn edits_inside(cwd: &Path, raw: &Value) -> bool {
    let inside = |path: &str| {
        let path = Path::new(path);
        path.starts_with(cwd)
            && !path.components().any(|c| {
                matches!(c, Component::ParentDir)
                    || c.as_os_str().to_string_lossy().eq_ignore_ascii_case(".git")
            })
    };
    let changed = diffs(raw);
    raw["kind"] == "edit"
        && !changed.is_empty()
        && raw["content"].as_array().is_some_and(|c| c.len() == changed.len())
        && changed.iter().all(|(path, _)| inside(path))
        && raw["locations"]
            .as_array()
            .into_iter()
            .flatten()
            .all(|l| l["path"].as_str().is_some_and(inside))
}

/// The id of the first option of `kind`.
fn option<'a>(options: &'a Value, kind: &str) -> Option<&'a str> {
    options.as_array()?.iter().find(|o| o["kind"] == kind)?["optionId"].as_str()
}

/// The answer to a permission request; `None` cancels it.
fn outcome(rpc: &Value, option: Option<&str>) -> Value {
    let outcome = match option {
        Some(id) => json!({"outcome": "selected", "optionId": id}),
        None => json!({"outcome": "cancelled"}),
    };
    json!({"jsonrpc": "2.0", "id": rpc, "result": {"outcome": outcome}})
}

fn on_permission(s: &mut State, rpc: &Value, p: &Value) -> Vec<Update> {
    let (call, options) = (&p["toolCall"], &p["options"]);
    let id = call["toolCallId"].as_str().unwrap_or_default().to_string();
    if s.prompt.is_none() || s.cancelled {
        s.outbox.push(outcome(rpc, None));
        return vec![];
    }
    let mut out = on_tool(s, call);
    let raw = s.tools.get(&id).map_or_else(|| call.clone(), |t| t.raw.clone());
    let once = option(options, "allow_once");
    let auto = match s.access {
        AccessMode::ReadOnly => Some(option(options, "reject_once")),
        AccessMode::Full => once.or_else(|| option(options, "allow_always")).map(Some),
        AccessMode::AutoEdit if edits_inside(&s.cwd, &raw) => once.map(Some),
        _ => None,
    };
    if let Some(choice) = auto {
        if s.access == AccessMode::ReadOnly {
            s.denied.insert(id);
        }
        s.outbox.push(outcome(rpc, choice));
        return out;
    }
    s.next_ask += 1;
    out.push(Update::Ask {
        id: s.next_ask,
        ask: Ask::Approval(approval(&id, &raw, options, &s.cwd)),
    });
    s.asks.insert(s.next_ask, Asked { rpc: rpc.clone(), options: options.clone(), tool: id });
    out
}

fn approval(id: &str, raw: &Value, options: &Value, cwd: &Path) -> Approval {
    let title = raw["title"].as_str().unwrap_or("Use a tool").to_string();
    let changed = diffs(raw);
    let kind = match raw["kind"].as_str() {
        Some("execute") => ApprovalKind::Command,
        Some("edit" | "delete" | "move") => ApprovalKind::Edit,
        Some("fetch") => ApprovalKind::Fetch,
        _ => ApprovalKind::Other,
    };
    let input = command_of(&raw["rawInput"]).unwrap_or_else(|| {
        if !changed.is_empty() {
            return changed.iter().map(|(path, _)| *path).collect::<Vec<_>>().join("\n");
        }
        match &raw["rawInput"] {
            Value::Null => title.clone(),
            input => serde_json::to_string_pretty(input).unwrap_or_default(),
        }
    });
    let diff: Vec<String> = tool_rows(id, raw)
        .into_iter()
        .filter_map(|row| match row.detail {
            ToolDetail::Edit { diff, .. } if !changed.is_empty() => Some(diff),
            _ => None,
        })
        .collect();
    // allow once and deny have their own buttons
    let options = options
        .as_array()
        .into_iter()
        .flatten()
        .filter(|o| !matches!(o["kind"].as_str(), Some("allow_once" | "reject_once")))
        .filter_map(|o| {
            let id = o["optionId"].as_str()?;
            Some(ApprovalOption { id: id.into(), label: o["name"].as_str().unwrap_or(id).into() })
        })
        .collect();
    Approval {
        tool: raw["kind"].as_str().unwrap_or("tool").into(),
        title,
        input,
        tool_id: Some(id.to_string()),
        kind,
        diff: (!diff.is_empty()).then(|| diff.join("\n")),
        cwd: Some(cwd.to_string_lossy().into_owned()),
        options,
        ..Approval::default()
    }
}

/// The line that answers ask `id`. An option the agent didn't offer cancels the
/// request, so a one-time yes never turns into a standing one.
fn reply(s: &mut State, id: u64, answer: &Answer) -> Option<Value> {
    let asked = s.asks.remove(&id)?;
    let kind = |k| option(&asked.options, k);
    let choice = match answer {
        Answer::Pick(picked) => {
            let mut offered = asked.options.as_array().into_iter().flatten();
            offered.find(|o| o["optionId"] == picked.as_str()).and_then(|o| o["optionId"].as_str())
        }
        Answer::Approve { always: true, .. } => kind("allow_always").or(kind("allow_once")),
        Answer::Approve { .. } | Answer::Reply(_) => kind("allow_once"),
        _ => kind("reject_once"),
    };
    let chosen = asked
        .options
        .as_array()
        .into_iter()
        .flatten()
        .find(|o| choice.is_some_and(|c| o["optionId"] == c));
    if !chosen.and_then(|o| o["kind"].as_str()).is_some_and(|k| k.starts_with("allow")) {
        s.denied.insert(asked.tool.clone());
    }
    Some(outcome(&asked.rpc, choice))
}

#[cfg(test)]
#[path = "../tests/unit/acp.rs"]
mod tests;
