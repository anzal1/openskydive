//! Adapter for `codex app-server`: JSON-RPC 2.0 over stdio, one JSON message per line, the
//! `"jsonrpc":"2.0"` header omitted on the wire (see the "Codex App Server" docs).
//!
//! One warm process, one thread, one actor task that owns the pipes. Turns queue behind each
//! other. Dropping a turn's [`DeltaStream`] interrupts it (`turn/interrupt`) and the actor drains
//! until `turn/completed` before it starts the next turn, so a stale generation cannot leak text
//! into the next reply. If the drain takes more than [`INTERRUPT_GRACE`] the process is treated as
//! dead and respawned on the next send.
//!
//! Flow, from the published protocol:
//! 1. `initialize` request, then the `initialized` notification.
//! 2. `thread/start` with the system prompt as `developerInstructions`, `approvalPolicy: never`,
//!    `sandbox: read-only`, `ephemeral: true`. These last fields come from the generated protocol
//!    schema, not the prose docs page.
//! 3. Per turn: `turn/start`, then `item/agentMessage/delta` notifications are the tokens and
//!    `turn/completed` ends the turn (`status` completed, interrupted or failed).
//!
//! This adapter never reads Codex credentials or config; the `codex` binary uses its own login.

use crate::{Brain, BrainError, Capabilities, DeltaStream, Session, Turn};
use serde_json::{Value, json};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// How long a cancelled turn may take to wind down before the process is given up on.
const INTERRUPT_GRACE: Duration = Duration::from_secs(3);
/// Handshake budget (spawn, initialize, thread/start).
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone)]
pub struct CodexConfig {
    /// Executable name or path.
    pub binary: String,
    pub model: Option<String>,
    /// Passed as `effort` on every turn, for example `low` or `medium`.
    pub reasoning_effort: Option<String>,
    /// Extra arguments after `app-server`, for example `--listen stdio://`.
    pub args: Vec<String>,
}

impl Default for CodexConfig {
    fn default() -> Self {
        Self { binary: "codex".into(), model: None, reasoning_effort: None, args: Vec::new() }
    }
}

pub struct CodexAppServer {
    cfg: CodexConfig,
}

impl CodexAppServer {
    pub fn new(cfg: CodexConfig) -> Self {
        Self { cfg }
    }
}

impl Brain for CodexAppServer {
    type Session = CodexSession;

    fn name(&self) -> String {
        format!("codex-app-server:{}", self.cfg.model.as_deref().unwrap_or("default"))
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities { persistent_session: true, streaming: true, ..Capabilities::default() }
    }

    /// Spawns `codex app-server` and completes the handshake, so the first turn is warm.
    async fn open(&self, system: &str) -> Result<CodexSession, BrainError> {
        let cfg = self.cfg.clone();
        let connector: Connector = Arc::new(move || spawn_process(&cfg));
        CodexSession::start(connector, self.cfg.clone(), system.to_owned()).await
    }
}

struct Link {
    reader: Box<dyn AsyncBufRead + Unpin + Send>,
    writer: Box<dyn AsyncWrite + Unpin + Send>,
    /// Kept so the process dies with the actor (`kill_on_drop`).
    child: Option<tokio::process::Child>,
}

type Connector = Arc<dyn Fn() -> Result<Link, BrainError> + Send + Sync>;

fn spawn_process(cfg: &CodexConfig) -> Result<Link, BrainError> {
    let mut child = tokio::process::Command::new(&cfg.binary)
        .arg("app-server")
        .args(&cfg.args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| BrainError::Process(format!("could not start `{}`: {e}", cfg.binary)))?;
    let stdin = child.stdin.take().ok_or_else(|| BrainError::Process("no stdin".into()))?;
    let stdout = child.stdout.take().ok_or_else(|| BrainError::Process("no stdout".into()))?;
    Ok(Link { reader: Box::new(BufReader::new(stdout)), writer: Box::new(stdin), child: Some(child) })
}

struct Cmd {
    text: String,
    out: mpsc::Sender<Result<String, BrainError>>,
}

pub struct CodexSession {
    tx: mpsc::Sender<Cmd>,
    /// Present for real processes: lets the session respawn after a crash.
    connector: Option<Connector>,
    cfg: CodexConfig,
    system: String,
}

impl CodexSession {
    /// Run the protocol over any pair of streams. No respawn. Tests use this with a fake server.
    pub async fn over<R, W>(reader: R, writer: W, cfg: CodexConfig, system: &str) -> Result<Self, BrainError>
    where
        R: AsyncBufRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let link = Link { reader: Box::new(reader), writer: Box::new(writer), child: None };
        let tx = start_actor(link, &cfg, system).await?;
        Ok(Self { tx, connector: None, cfg, system: system.to_owned() })
    }

    async fn start(connector: Connector, cfg: CodexConfig, system: String) -> Result<Self, BrainError> {
        let tx = start_actor(connector()?, &cfg, &system).await?;
        Ok(Self { tx, connector: Some(connector), cfg, system })
    }

    /// Bring the process back if the actor ended (crash, or a cancel that never drained).
    async fn ensure_alive(&mut self) -> Result<(), BrainError> {
        if !self.tx.is_closed() {
            return Ok(());
        }
        let connector = self.connector.clone().ok_or_else(|| BrainError::Process("codex session ended".into()))?;
        self.tx = start_actor(connector()?, &self.cfg, &self.system).await?;
        Ok(())
    }
}

impl Session for CodexSession {
    async fn send(&mut self, turn: Turn) -> Result<DeltaStream, BrainError> {
        self.ensure_alive().await?;
        let (out, rx) = mpsc::channel(64);
        self.tx.send(Cmd { text: turn.text, out }).await.map_err(|_| BrainError::Process("codex session ended".into()))?;
        Ok(DeltaStream::from_channel(rx))
    }

    /// Spawn and handshake only; no model call.
    fn warm_up(&mut self) -> impl Future<Output = Result<(), BrainError>> + Send {
        self.ensure_alive()
    }
}

/// Handshake, then hand the link to an actor task. Returns the actor's queue.
async fn start_actor(link: Link, cfg: &CodexConfig, system: &str) -> Result<mpsc::Sender<Cmd>, BrainError> {
    let mut conn = Conn::new(link, cfg.reasoning_effort.clone());
    tokio::time::timeout(HANDSHAKE_TIMEOUT, conn.handshake(cfg.model.as_deref(), system))
        .await
        .map_err(|_| BrainError::Process("codex app-server handshake timed out".into()))??;
    let (tx, rx) = mpsc::channel(8);
    tokio::spawn(conn.run(rx));
    Ok(tx)
}

/// What the actor owns. Dropping it stops the reader task and kills the process.
struct Conn {
    lines: mpsc::Receiver<String>,
    reader: JoinHandle<()>,
    writer: Box<dyn AsyncWrite + Unpin + Send>,
    _child: Option<tokio::process::Child>,
    next_id: u64,
    thread_id: String,
    effort: Option<String>,
}

impl Drop for Conn {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

impl Conn {
    fn new(link: Link, effort: Option<String>) -> Self {
        // A reader task keeps line reads out of `select!`, where a half-read line could be lost.
        let (tx, lines) = mpsc::channel(256);
        let mut reader = link.reader;
        let reader = tokio::spawn(async move {
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line).await {
                    Ok(0) | Err(_) => return,
                    Ok(_) => {
                        if tx.send(std::mem::take(&mut line)).await.is_err() {
                            return;
                        }
                    }
                }
            }
        });
        Self { lines, reader, writer: link.writer, _child: link.child, next_id: 0, thread_id: String::new(), effort }
    }

    async fn write(&mut self, msg: Value) -> Result<(), BrainError> {
        let mut line = msg.to_string();
        line.push('\n');
        let io = |e: std::io::Error| BrainError::Process(format!("write to codex: {e}"));
        self.writer.write_all(line.as_bytes()).await.map_err(io)?;
        self.writer.flush().await.map_err(io)
    }

    /// Send a request, return its id.
    async fn request(&mut self, method: &str, params: Value) -> Result<u64, BrainError> {
        let id = self.next_id;
        self.next_id += 1;
        self.write(json!({ "method": method, "id": id, "params": params })).await?;
        Ok(id)
    }

    async fn read(&mut self) -> Result<Value, BrainError> {
        loop {
            let line = self.lines.recv().await.ok_or_else(|| BrainError::Process("codex app-server closed its output".into()))?;
            if let Ok(v) = serde_json::from_str::<Value>(line.trim()) {
                return Ok(v);
            }
        }
    }

    /// Refuse a server-initiated request (approvals and the like). With `approvalPolicy: never`
    /// these should not arrive; answering keeps the server from waiting on us.
    async fn refuse(&mut self, msg: &Value) -> Result<(), BrainError> {
        let reply = json!({ "id": msg["id"], "error": { "code": -32601, "message": "openskydive does not handle server requests" } });
        self.write(reply).await
    }

    /// Wait for the response to `id`, ignoring notifications.
    async fn response(&mut self, id: u64) -> Result<Value, BrainError> {
        loop {
            let msg = self.read().await?;
            if msg.get("method").is_some() {
                if msg.get("id").is_some() {
                    self.refuse(&msg).await?;
                }
                continue;
            }
            if msg["id"].as_u64() != Some(id) {
                continue;
            }
            if let Some(err) = msg.get("error") {
                return Err(BrainError::Backend(err["message"].as_str().unwrap_or("codex error").to_owned()));
            }
            return Ok(msg["result"].clone());
        }
    }

    async fn handshake(&mut self, model: Option<&str>, system: &str) -> Result<(), BrainError> {
        let id = self
            .request(
                "initialize",
                json!({ "clientInfo": { "name": "openskydive", "title": "openskydive", "version": env!("CARGO_PKG_VERSION") } }),
            )
            .await?;
        self.response(id).await?;
        self.write(json!({ "method": "initialized", "params": {} })).await?;

        let mut params = json!({
            "approvalPolicy": "never",
            "sandbox": "read-only",
            "ephemeral": true,
            "developerInstructions": system,
            "serviceName": "openskydive",
        });
        if let Some(m) = model {
            params["model"] = json!(m);
        }
        let id = self.request("thread/start", params).await?;
        let result = self.response(id).await?;
        self.thread_id =
            result["thread"]["id"].as_str().ok_or_else(|| BrainError::Backend("thread/start returned no thread id".into()))?.to_owned();
        Ok(())
    }

    /// Serve queued turns until the session is dropped or the process dies.
    async fn run(mut self, mut rx: mpsc::Receiver<Cmd>) {
        while let Some(cmd) = rx.recv().await {
            if cmd.out.is_closed() {
                continue; // cancelled before it started
            }
            match self.turn(&cmd).await {
                Ok(()) => {}
                Err(Fatal::Turn(e)) => {
                    let _ = cmd.out.send(Err(e)).await;
                }
                Err(Fatal::Dead(e)) => {
                    let _ = cmd.out.send(Err(e)).await;
                    return; // dropping `rx` makes the session respawn on its next send
                }
            }
        }
    }

    async fn turn(&mut self, cmd: &Cmd) -> Result<(), Fatal> {
        let mut params = json!({ "threadId": self.thread_id, "input": [{ "type": "text", "text": cmd.text }] });
        if let Some(e) = &self.effort {
            params["effort"] = json!(e);
        }
        let start_id = self.request("turn/start", params).await.map_err(Fatal::Dead)?;

        let mut turn_id: Option<String> = None;
        let mut cancelled = false;
        let mut interrupted = false;
        let mut deadline: Option<tokio::time::Instant> = None;
        loop {
            // Cancel as soon as the consumer drops the stream; interrupt once the turn id is known.
            if cancelled && !interrupted {
                if let Some(tid) = &turn_id {
                    let params = json!({ "threadId": self.thread_id, "turnId": tid });
                    self.request("turn/interrupt", params).await.map_err(Fatal::Dead)?;
                    interrupted = true;
                    deadline = Some(tokio::time::Instant::now() + INTERRUPT_GRACE);
                }
            }
            let msg = tokio::select! {
                () = cmd.out.closed(), if !cancelled => { cancelled = true; continue; }
                () = async { tokio::time::sleep_until(deadline.unwrap()).await }, if deadline.is_some() => {
                    return Err(Fatal::Dead(BrainError::Process("codex did not stop after turn/interrupt".into())));
                }
                m = self.read() => m.map_err(Fatal::Dead)?,
            };

            if let Some(method) = msg["method"].as_str() {
                if msg.get("id").is_some() {
                    self.refuse(&msg).await.map_err(Fatal::Dead)?;
                    continue;
                }
                let p = &msg["params"];
                if p["threadId"].as_str().is_some_and(|t| t != self.thread_id) {
                    continue;
                }
                let ours = |p: &Value, key: &[&str]| {
                    let id = key.iter().fold(p, |v, k| &v[*k]).as_str();
                    id.is_none() || id == turn_id.as_deref() || turn_id.is_none()
                };
                match method {
                    "item/agentMessage/delta" if ours(p, &["turnId"]) && !cancelled => {
                        if let Some(d) = p["delta"].as_str().filter(|d| !d.is_empty()) {
                            if cmd.out.send(Ok(d.to_owned())).await.is_err() {
                                cancelled = true;
                            }
                        }
                    }
                    "turn/completed" if ours(p, &["turn", "id"]) => {
                        let turn = &p["turn"];
                        return match turn["status"].as_str() {
                            Some("failed") => {
                                let m = turn["error"]["message"].as_str().unwrap_or("turn failed");
                                Err(Fatal::Turn(BrainError::Backend(m.to_owned())))
                            }
                            _ => Ok(()),
                        };
                    }
                    _ => {}
                }
            } else if msg["id"].as_u64() == Some(start_id) {
                if let Some(err) = msg.get("error") {
                    return Err(Fatal::Turn(BrainError::Backend(err["message"].as_str().unwrap_or("turn/start failed").to_owned())));
                }
                turn_id = msg["result"]["turn"]["id"].as_str().map(str::to_owned);
            }
        }
    }
}

enum Fatal {
    /// This turn failed; the process is fine.
    Turn(BrainError),
    /// The process is gone or stuck.
    Dead(BrainError),
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use tokio::io::{duplex, split};

    /// A fake `codex app-server`. Turn text "slow" streams one delta and then waits for an
    /// interrupt; anything else streams `click ` and `#e1` as separate deltas and completes.
    fn fake_server(methods: Arc<Mutex<Vec<String>>>) -> (impl AsyncBufRead + Unpin + Send, impl AsyncWrite + Unpin + Send) {
        let (client, server) = duplex(16 * 1024);
        let (client_r, client_w) = split(client);
        let (server_r, mut server_w) = split(server);
        tokio::spawn(async move {
            let mut lines = BufReader::new(server_r).lines();
            let mut turns = 0;
            let send = |v: Value| {
                let mut s = v.to_string();
                s.push('\n');
                s
            };
            while let Ok(Some(line)) = lines.next_line().await {
                let m: Value = serde_json::from_str(&line).unwrap();
                let method = m["method"].as_str().unwrap().to_owned();
                methods.lock().unwrap().push(method.clone());
                let id = m["id"].clone();
                let mut out = String::new();
                match method.as_str() {
                    "initialize" => out += &send(json!({ "id": id, "result": { "userAgent": "fake" } })),
                    "thread/start" => {
                        assert_eq!(m["params"]["developerInstructions"], "SYSTEM");
                        assert_eq!(m["params"]["approvalPolicy"], "never");
                        out += &send(json!({ "id": id, "result": { "thread": { "id": "thr_1" } } }))
                    }
                    "turn/start" => {
                        turns += 1;
                        let tid = format!("turn_{turns}");
                        out += &send(json!({ "id": id, "result": { "turn": { "id": tid, "status": "inProgress" } } }));
                        let delta = |t: &str| {
                            send(
                                json!({ "method": "item/agentMessage/delta", "params": { "threadId": "thr_1", "turnId": tid, "itemId": "i", "delta": t } }),
                            )
                        };
                        // noise for another thread must be ignored
                        out += &send(
                            json!({ "method": "item/agentMessage/delta", "params": { "threadId": "other", "turnId": "x", "itemId": "i", "delta": "NOISE" } }),
                        );
                        if m["params"]["input"][0]["text"] == "slow" {
                            out += &delta("par");
                        } else {
                            out += &delta("click ");
                            out += &delta("#e1");
                            out += &send(
                                json!({ "method": "turn/completed", "params": { "threadId": "thr_1", "turn": { "id": tid, "status": "completed" } } }),
                            );
                        }
                    }
                    "turn/interrupt" => {
                        let tid = m["params"]["turnId"].clone();
                        out += &send(json!({ "id": id, "result": {} }));
                        out += &send(
                            json!({ "method": "turn/completed", "params": { "threadId": "thr_1", "turn": { "id": tid, "status": "interrupted" } } }),
                        );
                    }
                    _ => {}
                }
                use tokio::io::AsyncWriteExt;
                server_w.write_all(out.as_bytes()).await.unwrap();
            }
        });
        (BufReader::new(client_r), client_w)
    }

    #[tokio::test]
    async fn handshake_streams_split_deltas_and_interrupts_on_drop_before_the_next_turn() {
        let methods = Arc::new(Mutex::new(Vec::new()));
        let (r, w) = fake_server(methods.clone());
        let mut s = CodexSession::over(r, w, CodexConfig::default(), "SYSTEM").await.unwrap();
        assert_eq!(*methods.lock().unwrap(), ["initialize", "initialized", "thread/start"]);

        let reply = s.send(Turn::text("hello")).await.unwrap().collect().await.unwrap();
        assert_eq!(reply, "click #e1");

        let mut slow = s.send(Turn::text("slow")).await.unwrap();
        assert_eq!(slow.next().await.unwrap().unwrap(), "par");
        drop(slow); // stale generation: must be interrupted, not left running

        let reply = s.send(Turn::text("hello")).await.unwrap().collect().await.unwrap();
        assert_eq!(reply, "click #e1", "the cancelled turn's text must not leak into the next reply");
        assert_eq!(methods.lock().unwrap()[3..], ["turn/start", "turn/start", "turn/interrupt", "turn/start"]);
    }
}
