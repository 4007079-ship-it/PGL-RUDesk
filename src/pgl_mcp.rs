//! `--mcp`: a Model Context Protocol server on stdio. It lets an AI assistant
//! open terminal sessions on peers over the regular encrypted connection, with
//! the same login, permissions and accept prompt as a terminal opened by hand.

use crate::client::{
    handle_hash, handle_login_from_ui, handle_test_delay, hc_connection, Client, Data, Interface,
    LoginConfigHandler, LOGIN_MSG_PASSWORD_EMPTY, LOGIN_MSG_PASSWORD_WRONG,
};
use async_trait::async_trait;
use base::message_proto::*;
use hbb_common::{
    anyhow::anyhow,
    bail,
    config::{LocalConfig, PeerConfig},
    log,
    protobuf::Message as _,
    rendezvous_proto::ConnType,
    tokio::{
        self,
        sync::{mpsc, Mutex as AsyncMutex, Notify},
        time::{Duration, Instant},
    },
    ResultType, Stream,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::{BufRead, Write},
    sync::{Arc, Mutex, RwLock},
};

const PROTOCOL_VERSION: &str = "2025-06-18";
const ROWS: u32 = 50;
// Wide enough that the echoed command line does not wrap and split the marker.
const COLS: u32 = 300;
const MAX_BUFFER: usize = 1 << 20;
const MAX_REPLY: usize = 100 * 1024;
// Covers the remote user clicking "Accept" when no password is set.
const LOGIN_TIMEOUT: Duration = Duration::from_secs(90);
const OPEN_TIMEOUT: Duration = Duration::from_secs(20);
const MARKER: &str = "__PGL_DONE_";

pub fn run() {
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            log::error!("mcp: failed to start runtime: {e}");
            return;
        }
    };
    rt.block_on(serve());
}

async fn serve() {
    log::info!("mcp: server started");
    let (line_tx, mut line_rx) = mpsc::unbounded_channel::<String>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            match line {
                Ok(line) => {
                    if line_tx.send(line).is_err() {
                        break;
                    }
                }
                Err(e) => {
                    log::error!("mcp: stdin: {e}");
                    break;
                }
            }
        }
    });
    let state = Arc::new(State::default());
    while let Some(line) = line_rx.recv().await {
        if line.trim().is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                write_message(&json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": {"code": -32700, "message": e.to_string()},
                }));
                continue;
            }
        };
        let state = state.clone();
        tokio::spawn(async move {
            if let Some(resp) = handle_request(&state, req).await {
                write_message(&resp);
            }
        });
    }
    state.close_all().await;
    log::info!("mcp: stdin closed, server stopped");
}

fn write_message(v: &Value) {
    let mut out = std::io::stdout().lock();
    if let Err(e) = writeln!(out, "{v}").and_then(|_| out.flush()) {
        log::error!("mcp: stdout: {e}");
    }
}

async fn handle_request(state: &State, req: Value) -> Option<Value> {
    let method = req.get("method").and_then(Value::as_str)?;
    // Requests carry an id; notifications do not and get no reply.
    let id = req.get("id")?.clone();
    let params = req.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => Ok(initialize_result(&params)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => Ok(call_tool(state, &params).await),
        _ => Err((-32601, format!("Method not found: {method}"))),
    };
    Some(match result {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err((code, message)) => {
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
        }
    })
}

fn initialize_result(params: &Value) -> Value {
    let version = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .unwrap_or(PROTOCOL_VERSION);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": {} },
        "serverInfo": { "name": crate::get_app_name(), "version": crate::VERSION },
        "instructions": "Remote terminal access to devices through PGL-RUDesk. \
            Call list_devices, then terminal_open with a device id, then run_command. \
            Every command runs on a real remote computer: prefer read-only commands, \
            and ask the user before changing or deleting anything. \
            Close sessions with terminal_close when done.",
    })
}

fn tools() -> Value {
    json!([
        {
            "name": "list_devices",
            "description": "List devices this PGL-RUDesk client has connected to before: id, alias, hostname, OS and whether a password is saved.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "terminal_open",
            "description": "Open a terminal on a remote device. Uses the password saved in PGL-RUDesk if `password` is omitted; without any password the remote user must click Accept. Returns a terminal id, the remote platform and the shell (posix, powershell or cmd).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "device_id": { "type": "string", "description": "Device ID, as shown in PGL-RUDesk" },
                    "password": { "type": "string", "description": "Optional permanent or one-time password of the device" }
                },
                "required": ["device_id"]
            }
        },
        {
            "name": "run_command",
            "description": "Run one shell command line in an open terminal and wait for it to finish. Returns the exit code and output. Use the syntax of the session's shell. The command must be a single line; chain with ';'. Interactive programs (editors, pagers, password prompts) will not finish: use terminal_write/terminal_read for those.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "terminal": { "type": "string", "description": "Terminal id from terminal_open; may be omitted when only one terminal is open" },
                    "command": { "type": "string" },
                    "timeout_sec": { "type": "integer", "minimum": 1, "maximum": 600, "default": 60 }
                },
                "required": ["command"]
            }
        },
        {
            "name": "terminal_write",
            "description": "Send raw input to the terminal, e.g. an answer to a prompt. Include \"\\r\" for Enter; \"\\u0003\" is Ctrl+C.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "terminal": { "type": "string", "description": "Terminal id from terminal_open; may be omitted when only one terminal is open" },
                    "text": { "type": "string" }
                },
                "required": ["text"]
            }
        },
        {
            "name": "terminal_read",
            "description": "Return terminal output received since the last read or command, after waiting `wait_sec` seconds for more.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "terminal": { "type": "string", "description": "Terminal id from terminal_open; may be omitted when only one terminal is open" },
                    "wait_sec": { "type": "number", "minimum": 0, "maximum": 60, "default": 1 }
                },
                "required": []
            }
        },
        {
            "name": "terminal_close",
            "description": "Close a terminal session.",
            "inputSchema": {
                "type": "object",
                "properties": { "terminal": { "type": "string", "description": "Terminal id from terminal_open; may be omitted when only one terminal is open" } },
                "required": []
            }
        }
    ])
}

async fn call_tool(state: &State, params: &Value) -> Value {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let res = match name {
        "list_devices" => list_devices(),
        "terminal_open" => state.open(&args).await,
        "run_command" => state.run(&args).await,
        "terminal_write" => state.write(&args).await,
        "terminal_read" => state.read(&args).await,
        "terminal_close" => state.close(&args).await,
        _ => Err(anyhow!("Unknown tool: {name}")),
    };
    match res {
        Ok(text) => json!({"content": [{"type": "text", "text": text}], "isError": false}),
        Err(e) => json!({"content": [{"type": "text", "text": e.to_string()}], "isError": true}),
    }
}

fn arg_str<'a>(args: &'a Value, key: &str) -> ResultType<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("Missing argument: {key}"))
}

fn list_devices() -> ResultType<String> {
    let peers: Vec<Value> = PeerConfig::peers(None)
        .into_iter()
        .map(|(id, _, p)| {
            json!({
                "id": id,
                "alias": p.options.get("alias").cloned().unwrap_or_default(),
                "hostname": p.info.hostname,
                "username": p.info.username,
                "platform": p.info.platform,
                "password_saved": !p.password.is_empty(),
            })
        })
        .collect();
    Ok(serde_json::to_string_pretty(&peers)?)
}

#[derive(Default)]
struct State {
    sessions: AsyncMutex<HashMap<String, Arc<Term>>>,
}

impl State {
    async fn get(&self, args: &Value) -> ResultType<Arc<Term>> {
        let sid = self.resolve(args).await?;
        self.sessions
            .lock()
            .await
            .get(&sid)
            .cloned()
            .ok_or_else(|| anyhow!("Unknown terminal: {sid}. Open one with terminal_open."))
    }

    async fn resolve(&self, args: &Value) -> ResultType<String> {
        if let Ok(sid) = arg_str(args, "terminal") {
            return Ok(sid.to_owned());
        }
        let sessions = self.sessions.lock().await;
        let mut ids = sessions.keys();
        match (ids.next(), ids.next()) {
            (Some(sid), None) => Ok(sid.clone()),
            (None, _) => bail!("No terminal is open. Open one with terminal_open."),
            _ => bail!("Several terminals are open: pass `terminal`."),
        }
    }

    async fn open(&self, args: &Value) -> ResultType<String> {
        let device = arg_str(args, "device_id")?.replace(' ', "");
        let password = args
            .get("password")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let term = connect(&device, password).await?;
        let sid = uuid::Uuid::new_v4().simple().to_string()[..8].to_owned();
        log::info!("mcp: terminal {sid} opened on {device}");
        let info = json!({
            "terminal": sid,
            "device_id": device,
            "platform": term.platform,
            "shell": term.shell.name(),
        });
        self.sessions.lock().await.insert(sid, term);
        Ok(info.to_string())
    }

    async fn run(&self, args: &Value) -> ResultType<String> {
        let term = self.get(args).await?;
        let cmd = arg_str(args, "command")?;
        if cmd.contains('\n') || cmd.contains('\r') {
            bail!("command must be a single line: chain with ';' or send a script with terminal_write");
        }
        let secs = args
            .get("timeout_sec")
            .and_then(Value::as_u64)
            .unwrap_or(60)
            .clamp(1, 600);
        let _turn = term.run_lock.lock().await;
        {
            let mut o = term.shared.lock();
            if let Some(reason) = &o.closed {
                bail!("Terminal session is closed: {reason}");
            }
            o.raw.clear();
            o.truncated = false;
        }
        let tok = uuid::Uuid::new_v4().simple().to_string()[..12].to_owned();
        log::info!("mcp: run on {}: {}", term.device, cmd);
        term.send_text(&term.shell.wrap(cmd, &tok))?;
        let deadline = Instant::now() + Duration::from_secs(secs);
        let res = term
            .shared
            .wait_for(deadline, |o| {
                if let Some(found) = extract(&clean(&o.raw), &tok) {
                    o.raw.clear();
                    return Some(Ok(found));
                }
                o.closed.clone().map(Err)
            })
            .await;
        match res {
            Some(Ok((out, code))) => Ok(format!("exit code: {code}\n{}", limit_reply(&out))),
            Some(Err(reason)) => bail!("Terminal session closed: {reason}"),
            None => {
                let partial = clean(&term.shared.lock().raw);
                Ok(format!(
                    "Still running after {secs}s. Output so far:\n{}\n\
                     Use terminal_read to collect more, or terminal_write with \"\\u0003\" to interrupt.",
                    limit_reply(&partial)
                ))
            }
        }
    }

    async fn write(&self, args: &Value) -> ResultType<String> {
        let term = self.get(args).await?;
        let text = args
            .get("text")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("Missing argument: text"))?;
        log::info!("mcp: write on {}: {:?}", term.device, text);
        term.send_text(text)?;
        Ok("sent".to_owned())
    }

    async fn read(&self, args: &Value) -> ResultType<String> {
        let term = self.get(args).await?;
        let wait = args
            .get("wait_sec")
            .and_then(Value::as_f64)
            .unwrap_or(1.0)
            .clamp(0.0, 60.0);
        tokio::time::sleep(Duration::from_secs_f64(wait)).await;
        let (text, closed, truncated) = {
            let mut o = term.shared.lock();
            let text = clean(&o.raw);
            o.raw.clear();
            (text, o.closed.clone(), std::mem::take(&mut o.truncated))
        };
        let mut reply = String::new();
        if truncated {
            reply.push_str("[earlier output was dropped]\n");
        }
        reply.push_str(&limit_reply(&text));
        if let Some(reason) = closed {
            reply.push_str(&format!("\n[session closed: {reason}]"));
        }
        Ok(reply)
    }

    async fn close(&self, args: &Value) -> ResultType<String> {
        let sid = self.resolve(args).await?;
        let term = self
            .sessions
            .lock()
            .await
            .remove(&sid)
            .ok_or_else(|| anyhow!("Unknown terminal: {sid}"))?;
        term.close();
        log::info!("mcp: terminal {sid} on {} closed", term.device);
        Ok("closed".to_owned())
    }

    async fn close_all(&self) {
        let terms: Vec<_> = self.sessions.lock().await.drain().map(|(_, t)| t).collect();
        if terms.is_empty() {
            return;
        }
        for term in &terms {
            term.close();
        }
        drop(terms);
        // Let the connection tasks flush the close messages before the process exits.
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

struct Term {
    device: String,
    platform: String,
    shell: Shell,
    tx: mpsc::UnboundedSender<Message>,
    shared: Arc<Shared>,
    run_lock: AsyncMutex<()>,
}

impl Term {
    fn send_text(&self, text: &str) -> ResultType<()> {
        let mut action = TerminalAction::new();
        action.set_data(TerminalData {
            terminal_id: 0,
            data: bytes::Bytes::from(text.as_bytes().to_vec()),
            ..Default::default()
        });
        let mut msg = Message::new();
        msg.set_terminal_action(action);
        self.tx
            .send(msg)
            .map_err(|_| anyhow!("Terminal session is closed"))
    }

    fn close(&self) {
        let mut action = TerminalAction::new();
        action.set_close(CloseTerminal {
            terminal_id: 0,
            ..Default::default()
        });
        let mut msg = Message::new();
        msg.set_terminal_action(action);
        self.tx.send(msg).ok();
    }
}

#[derive(Default)]
struct Output {
    raw: Vec<u8>,
    opened: bool,
    closed: Option<String>,
    truncated: bool,
}

#[derive(Default)]
struct Shared {
    out: Mutex<Output>,
    notify: Notify,
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, Output> {
        self.out.lock().unwrap()
    }

    fn push(&self, data: &[u8]) {
        {
            let mut o = self.lock();
            o.raw.extend_from_slice(data);
            if o.raw.len() > MAX_BUFFER {
                let cut = o.raw.len() - MAX_BUFFER;
                o.raw.drain(..cut);
                o.truncated = true;
            }
        }
        self.notify.notify_one();
    }

    fn set_opened(&self) {
        self.lock().opened = true;
        self.notify.notify_one();
    }

    fn set_closed(&self, reason: String) {
        {
            let mut o = self.lock();
            if o.closed.is_none() {
                o.closed = Some(reason);
            }
        }
        self.notify.notify_one();
    }

    async fn wait_for<T>(
        &self,
        deadline: Instant,
        mut check: impl FnMut(&mut Output) -> Option<T>,
    ) -> Option<T> {
        loop {
            let found = {
                let mut o = self.lock();
                check(&mut o)
            };
            if found.is_some() {
                return found;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            tokio::time::timeout(left, self.notify.notified())
                .await
                .ok();
        }
    }

    async fn on_message(&self, msg: Message, stream: &mut Stream) -> Option<String> {
        match msg.union {
            Some(message::Union::TerminalResponse(r)) => match r.union {
                Some(terminal_response::Union::Opened(o)) => {
                    if !o.success {
                        return Some(format!("Terminal failed to open: {}", o.message));
                    }
                    self.set_opened();
                }
                Some(terminal_response::Union::Data(d)) => {
                    if d.compressed {
                        self.push(&hbb_common::compress::decompress(&d.data));
                    } else {
                        self.push(&d.data);
                    }
                }
                Some(terminal_response::Union::Closed(c)) => {
                    return Some(format!("Shell exited with code {}", c.exit_code));
                }
                Some(terminal_response::Union::Error(e)) => {
                    self.push(format!("\n[terminal error] {}\n", e.message).as_bytes());
                }
                _ => {}
            },
            Some(message::Union::TestDelay(t)) => {
                if !t.from_client {
                    handle_test_delay(t, stream).await;
                }
            }
            Some(message::Union::Misc(m)) => {
                if let Some(misc::Union::CloseReason(reason)) = m.union {
                    return Some(format!("Closed by the remote side: {reason}"));
                }
            }
            _ => {}
        }
        None
    }
}

async fn connect(device: &str, password: &str) -> ResultType<Arc<Term>> {
    let lc = Arc::new(RwLock::new(LoginConfigHandler::default()));
    {
        let mut lc = lc.write().unwrap();
        lc.initialize(
            device.to_owned(),
            ConnType::TERMINAL,
            None,
            false,
            None,
            None,
            None,
        );
        lc.pgl_ai = true;
    }
    let iface = McpInterface { lc };
    let id = iface.get_id();
    let key = crate::get_key(false).await;
    let token = LocalConfig::get_option("access_token");
    let ((mut stream, _, _, _, _), (feedback, rendezvous_server)) =
        Client::start(&id, &key, &token, ConnType::TERMINAL, iface.clone()).await?;
    if !stream.is_secured() && !crate::common::is_direct_ip_access(&id) {
        bail!("Refusing an unencrypted connection to {id}");
    }
    let keep_alive = hc_connection(feedback, rendezvous_server, &token).await;
    let platform = login(&iface, password, &mut stream).await?;

    let shared = Arc::new(Shared::default());
    let (tx, rx) = mpsc::unbounded_channel::<Message>();
    tokio::spawn(pump(stream, rx, shared.clone(), keep_alive));

    let mut action = TerminalAction::new();
    action.set_open(OpenTerminal {
        terminal_id: 0,
        rows: ROWS,
        cols: COLS,
        ..Default::default()
    });
    let mut msg = Message::new();
    msg.set_terminal_action(action);
    tx.send(msg).map_err(|_| anyhow!("Connection closed"))?;

    let opened = shared
        .wait_for(Instant::now() + OPEN_TIMEOUT, |o| {
            if let Some(reason) = &o.closed {
                Some(Err(reason.clone()))
            } else if o.opened {
                Some(Ok(()))
            } else {
                None
            }
        })
        .await;
    match opened {
        Some(Ok(())) => {}
        Some(Err(reason)) => bail!(reason),
        None => bail!("Timed out opening the terminal on {id}"),
    }
    settle(&shared).await;
    let banner = {
        let mut o = shared.lock();
        let banner = clean(&o.raw);
        o.raw.clear();
        banner
    };
    Ok(Arc::new(Term {
        device: id,
        shell: Shell::detect(&platform, &banner),
        platform,
        tx,
        shared,
        run_lock: AsyncMutex::new(()),
    }))
}

async fn login(iface: &McpInterface, password: &str, stream: &mut Stream) -> ResultType<String> {
    let deadline = Instant::now() + LOGIN_TIMEOUT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let bytes = match tokio::time::timeout(left, stream.next()).await {
            Err(_) => bail!("Timed out waiting for login. If the device has no saved password, the remote user has to accept the connection."),
            Ok(Some(Ok(bytes))) => bytes,
            Ok(Some(Err(e))) => bail!("Connection closed: {e}"),
            Ok(None) => bail!("Reset by the peer"),
        };
        let msg = Message::parse_from_bytes(&bytes)?;
        match msg.union {
            Some(message::Union::Hash(hash)) => {
                if !iface.handle_hash(password, hash, stream).await {
                    bail!("Login was refused");
                }
            }
            Some(message::Union::LoginResponse(lr)) => match lr.union {
                Some(login_response::Union::Error(err)) => {
                    if err == LOGIN_MSG_PASSWORD_EMPTY || err == LOGIN_MSG_PASSWORD_WRONG {
                        bail!("{err}: pass `password`, or connect once from PGL-RUDesk with \"Remember password\"");
                    }
                    bail!("Login failed: {err}");
                }
                Some(login_response::Union::PeerInfo(pi)) => return Ok(pi.platform),
                _ => {}
            },
            Some(message::Union::TestDelay(t)) => iface.handle_test_delay(t, stream).await,
            _ => {}
        }
    }
}

async fn pump(
    mut stream: Stream,
    mut rx: mpsc::UnboundedReceiver<Message>,
    shared: Arc<Shared>,
    _keep_alive: Option<mpsc::UnboundedSender<()>>,
) {
    let reason = loop {
        tokio::select! {
            res = stream.next() => match res {
                Some(Ok(bytes)) => match Message::parse_from_bytes(&bytes) {
                    Ok(msg) => {
                        if let Some(reason) = shared.on_message(msg, &mut stream).await {
                            break reason;
                        }
                    }
                    Err(e) => log::trace!("mcp: bad message: {e}"),
                },
                Some(Err(e)) => break format!("Connection closed: {e}"),
                None => break "Connection closed by the remote side".to_owned(),
            },
            msg = rx.recv() => match msg {
                Some(msg) => {
                    if let Err(e) = stream.send(&msg).await {
                        break format!("Send failed: {e}");
                    }
                }
                None => break "Session closed".to_owned(),
            },
        }
    };
    log::info!("mcp: connection ended: {reason}");
    shared.set_closed(reason);
}

/// Waits for the shell's banner and first prompt to stop arriving.
async fn settle(shared: &Shared) {
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        let before = shared.lock().raw.len();
        tokio::time::sleep(Duration::from_millis(700)).await;
        if shared.lock().raw.len() == before || Instant::now() >= end {
            break;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Shell {
    Posix,
    PowerShell,
    Cmd,
}

impl Shell {
    fn detect(platform: &str, banner: &str) -> Shell {
        if !platform.eq_ignore_ascii_case("windows") {
            return Shell::Posix;
        }
        if banner.contains("PowerShell")
            || banner.lines().any(|l| l.trim_start().starts_with("PS "))
        {
            Shell::PowerShell
        } else if banner.contains("Microsoft Windows [") || banner.lines().any(is_cmd_prompt) {
            Shell::Cmd
        } else {
            Shell::PowerShell
        }
    }

    fn name(self) -> &'static str {
        match self {
            Shell::Posix => "posix",
            Shell::PowerShell => "powershell",
            Shell::Cmd => "cmd",
        }
    }

    /// Appends a command that prints `__PGL_DONE_<tok>_<exit code>`. The typed
    /// text never contains that string, so the terminal's echo of the command
    /// line cannot be mistaken for completion.
    fn wrap(self, cmd: &str, tok: &str) -> String {
        match self {
            Shell::Posix => format!("{cmd}; printf '__PGL_%s_%s\\n' 'DONE_{tok}' \"$?\"\r"),
            Shell::PowerShell => format!(
                "{cmd}; $__pgl_ok = $?; '__PGL_' + 'DONE_{tok}_' + $(if ($__pgl_ok) {{ 0 }} elseif ($LASTEXITCODE) {{ $LASTEXITCODE }} else {{ 1 }})\r"
            ),
            // `call` and `%^errorlevel%` delay the expansion until after `cmd` ran.
            Shell::Cmd => format!("{cmd} & call echo __PGL_^DONE_{tok}_%^errorlevel%\r"),
        }
    }
}

fn is_cmd_prompt(line: &str) -> bool {
    let line = line.trim();
    let b = line.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && line.ends_with('>')
}

/// Splits the output of a wrapped command: the lines between the echoed
/// command line and the completion marker, and the exit code.
fn extract(clean: &str, tok: &str) -> Option<(String, i32)> {
    let marker = format!("{MARKER}{tok}_");
    let lines: Vec<&str> = clean.lines().collect();
    let (mi, pos, code) = lines.iter().enumerate().find_map(|(i, l)| {
        let pos = l.find(&marker)?;
        let rest = &l[pos + marker.len()..];
        let end = rest
            .char_indices()
            .find(|&(j, c)| !(c.is_ascii_digit() || (j == 0 && c == '-')))
            .map_or(rest.len(), |(j, _)| j);
        rest[..end].parse::<i32>().ok().map(|code| (i, pos, code))
    })?;
    let start = lines[..mi]
        .iter()
        .rposition(|l| l.contains(tok))
        .map_or(0, |i| i + 1);
    let mut out: Vec<&str> = lines[start..mi].to_vec();
    let tail = &lines[mi][..pos];
    if !tail.is_empty() {
        out.push(tail);
    }
    Some((out.join("\n"), code))
}

/// Terminal bytes to plain text: escape sequences removed, `\r` overwrites
/// applied per line, trailing spaces trimmed.
fn clean(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    strip_ansi(&text)
        .split('\n')
        .map(|l| {
            let l = l.strip_suffix('\r').unwrap_or(l);
            l.rsplit('\r').next().unwrap_or(l).trim_end()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\x1b' => match it.next() {
                Some('[') => {
                    for c in it.by_ref() {
                        if ('\x40'..='\x7e').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') | Some('P') | Some('_') | Some('^') => {
                    while let Some(c) = it.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' {
                            if it.peek() == Some(&'\\') {
                                it.next();
                            }
                            break;
                        }
                    }
                }
                Some('(') | Some(')') | Some('#') => {
                    it.next();
                }
                _ => {}
            },
            '\n' | '\r' | '\t' => out.push(c),
            '\x08' => {
                out.pop();
            }
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

fn limit_reply(s: &str) -> String {
    if s.len() <= MAX_REPLY {
        return s.to_owned();
    }
    let mut cut = s.len() - MAX_REPLY;
    while !s.is_char_boundary(cut) {
        cut += 1;
    }
    format!("[{} bytes omitted]\n{}", cut, &s[cut..])
}

#[derive(Clone)]
struct McpInterface {
    lc: Arc<RwLock<LoginConfigHandler>>,
}

#[async_trait]
impl Interface for McpInterface {
    fn send(&self, _data: Data) {}

    fn msgbox(&self, msgtype: &str, title: &str, text: &str, _link: &str) {
        log::info!("mcp: {msgtype}: {title} {text}");
    }

    fn handle_login_error(&self, _err: &str) -> bool {
        false
    }

    fn handle_peer_info(&self, _pi: PeerInfo) {}

    fn set_multiple_windows_session(&self, _sessions: Vec<WindowsSession>) {}

    async fn handle_hash(&self, pass: &str, hash: Hash, peer: &mut Stream) -> bool {
        handle_hash(self.lc.clone(), pass, hash, self, peer).await
    }

    async fn handle_login_from_ui(
        &self,
        os_username: String,
        os_password: String,
        password: String,
        remember: bool,
        peer: &mut Stream,
    ) {
        handle_login_from_ui(
            self.lc.clone(),
            os_username,
            os_password,
            password,
            remember,
            peer,
        )
        .await
    }

    async fn handle_test_delay(&self, t: TestDelay, peer: &mut Stream) {
        if !t.from_client {
            handle_test_delay(t, peer).await;
        }
    }

    fn get_lch(&self) -> Arc<RwLock<LoginConfigHandler>> {
        self.lc.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_posix_output_between_echo_and_marker() {
        let tok = "abc123";
        let raw = format!(
            "user@host:~$ ls; printf '__PGL_%s_%s\\n' 'DONE_{tok}' \"$?\"\r\n\
             \x1b[01;34mDocuments\x1b[0m  notes.txt\r\n\
             __PGL_DONE_{tok}_0\r\nuser@host:~$ "
        );
        let (out, code) = extract(&clean(raw.as_bytes()), tok).unwrap();
        assert_eq!(out, "Documents  notes.txt");
        assert_eq!(code, 0);
    }

    #[test]
    fn waits_for_the_marker_and_reads_exit_codes() {
        let tok = "t1";
        let echo_only = format!("PS C:\\> dir; $__pgl_ok = $?; '__PGL_' + 'DONE_{tok}_' + 1\r\n");
        assert!(extract(&clean(echo_only.as_bytes()), tok).is_none());
        let done = format!("{echo_only}not found\r\n__PGL_DONE_{tok}_2\r\nPS C:\\> ");
        assert_eq!(
            extract(&clean(done.as_bytes()), tok),
            Some(("not found".to_owned(), 2))
        );
        let cmd = format!(
            "C:\\>x & call echo __PGL_^DONE_{tok}_%^errorlevel%\r\n__PGL_DONE_{tok}_-1\r\n"
        );
        assert_eq!(
            extract(&clean(cmd.as_bytes()), tok),
            Some((String::new(), -1))
        );
    }

    #[test]
    fn detects_windows_shells() {
        assert_eq!(Shell::detect("Linux", "PS whatever"), Shell::Posix);
        assert_eq!(
            Shell::detect("Windows", "PS C:\\Users\\me>"),
            Shell::PowerShell
        );
        assert_eq!(
            Shell::detect(
                "Windows",
                "Microsoft Windows [Version 10.0]\nC:\\Users\\me>"
            ),
            Shell::Cmd
        );
    }
}
