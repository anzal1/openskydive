//! `osd-bridge`: your Claude subscription as a local OpenAI-compatible endpoint.
//!
//! ```text
//! client (osd-app in Docker, any OpenAI SDK)          this process                    official CLI
//!   POST /v1/chat/completions  ──bearer token──▶  one warm session per system prompt ──▶ claude -p
//!   ◀── SSE deltas ──────────────────────────────  (osd-brain's ClaudeCli adapter)    ◀── stream-json
//! ```
//!
//! The bridge only spawns the official `claude` binary. It never reads or copies Claude's
//! credentials; the CLI uses its own login.
//!
//! # How stateless requests map onto a warm session
//!
//! A chat-completions request carries the whole conversation, but a `claude` session remembers
//! its turns. So:
//!
//! * **Session key** = model + a hash of the system prompt (or the `X-Conversation-Id` header
//!   when a client sends one). The same system prompt always lands on the same warm process, and
//!   a changed system prompt opens a fresh one. At most [`MAX_SESSIONS`] stay alive; the least
//!   recently used is dropped.
//! * **What is sent**: only the last user message, when the request extends what the session
//!   already holds (or the client is one-shot, as osd-app is: one system + one user message per
//!   turn). A request with earlier turns the session has not seen resets the session and replays
//!   the transcript once.
//! * **Context is bounded**: after [`MAX_TURNS`] turns a session is recycled, so a long run never
//!   drags an ever-growing context.
//! * **One request at a time per session.** Others queue; more than [`MAX_QUEUE`] waiting gets
//!   HTTP 429 `busy`. A client that disconnects interrupts its turn.
//! * **Rate limits**: when the CLI reports a usage or rate limit, the reply is HTTP 429 with a
//!   plain message saying so.

use osd_brain::{Brain, BrainError, ClaudeCli, ClaudeCliConfig, ClaudeCliSession, DeltaStream, Session, Turn};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;

pub const MAX_SESSIONS: usize = 4;
pub const MAX_TURNS: usize = 40;
pub const MAX_QUEUE: usize = 2;
const MAX_BODY: usize = 4 * 1024 * 1024;
const MODELS: [&str; 3] = ["haiku", "sonnet", "opus"];

#[derive(Debug, Clone)]
pub struct BridgeConfig {
    /// Model used when a request names none, or names `claude` or something unknown.
    pub default_model: String,
    pub claude_binary: String,
    /// Required `Authorization: Bearer` value.
    pub token: String,
    /// Open this system prompt's session at startup so the first request is warm.
    pub prewarm_system: Option<String>,
}

pub struct Bridge {
    cfg: BridgeConfig,
    sessions: Mutex<HashMap<String, Arc<Slot>>>,
    clock: AtomicU64,
}

struct Slot {
    key: String,
    used: AtomicU64,
    waiting: AtomicUsize,
    state: Arc<Mutex<Option<Live>>>,
}

struct Live {
    session: ClaudeCliSession,
    /// Non-system messages the session has consumed (user and assistant).
    seen: usize,
    turns: usize,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ApiError {
    #[error("missing or wrong bearer token")]
    Unauthorized,
    #[error("{0}")]
    BadRequest(String),
    #[error("not found")]
    NotFound,
    #[error("the session is busy with other requests, retry shortly")]
    Busy,
    #[error("your Claude subscription is rate limited: {0}. Try again later, or switch the brain to another provider.")]
    RateLimited(String),
    #[error("claude failed: {0}")]
    Upstream(String),
}

impl ApiError {
    pub fn status(&self) -> u16 {
        match self {
            Self::Unauthorized => 401,
            Self::BadRequest(_) => 400,
            Self::NotFound => 404,
            Self::Busy | Self::RateLimited(_) => 429,
            Self::Upstream(_) => 502,
        }
    }

    fn kind(&self) -> &'static str {
        match self {
            Self::Unauthorized => "invalid_api_key",
            Self::BadRequest(_) => "invalid_request_error",
            Self::NotFound => "not_found",
            Self::Busy => "session_busy",
            Self::RateLimited(_) => "rate_limit_exceeded",
            Self::Upstream(_) => "upstream_error",
        }
    }

    fn body(&self) -> String {
        json!({ "error": { "message": self.to_string(), "type": self.kind() } }).to_string()
    }
}

/// Map a CLI failure to an HTTP error. The CLI reports usage limits as plain result text.
pub fn classify(err: &BrainError) -> ApiError {
    let text = err.to_string();
    let lower = text.to_ascii_lowercase();
    if ["rate limit", "rate_limit", "usage limit", "limit reached", "429", "overloaded", "too many requests", "out of extra usage"]
        .iter()
        .any(|p| lower.contains(p))
    {
        return ApiError::RateLimited(text.chars().take(200).collect());
    }
    ApiError::Upstream(text.chars().take(300).collect())
}

#[derive(Debug, PartialEq, Eq)]
pub struct ChatRequest {
    pub model: String,
    pub system: String,
    /// Non-system messages as `(role, text)`.
    pub messages: Vec<(String, String)>,
    pub stream: bool,
    pub conversation: Option<String>,
}

fn content_text(c: &Value) -> String {
    match c {
        Value::String(s) => s.clone(),
        Value::Array(parts) => {
            parts.iter().filter(|p| p["type"] == "text").filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n")
        }
        _ => String::new(),
    }
}

pub fn parse_chat(body: &[u8], conversation: Option<String>) -> Result<ChatRequest, ApiError> {
    let v: Value = serde_json::from_slice(body).map_err(|e| ApiError::BadRequest(format!("body is not JSON: {e}")))?;
    let msgs = v["messages"]
        .as_array()
        .filter(|m| !m.is_empty())
        .ok_or_else(|| ApiError::BadRequest("messages must be a non-empty array".into()))?;
    let (mut system, mut messages) = (Vec::new(), Vec::new());
    for m in msgs {
        let role = m["role"].as_str().unwrap_or("user");
        let text = content_text(&m["content"]);
        match role {
            "system" | "developer" => system.push(text),
            "user" | "assistant" => messages.push((role.to_owned(), text)),
            other => return Err(ApiError::BadRequest(format!("unsupported role '{other}' (tools are not supported)"))),
        }
    }
    if messages.last().map(|m| m.0.as_str()) != Some("user") {
        return Err(ApiError::BadRequest("the last message must come from the user".into()));
    }
    Ok(ChatRequest {
        model: v["model"].as_str().unwrap_or("claude").to_owned(),
        system: system.join("\n\n"),
        messages,
        stream: v["stream"].as_bool().unwrap_or(false),
        conversation,
    })
}

/// The text to send to a session that already holds `seen` messages. `None` means the session
/// cannot be reused and must be reset (the transcript is replayed).
pub fn plan_turn(messages: &[(String, String)], seen: usize) -> (bool, String) {
    let last = messages.last().map(|m| m.1.clone()).unwrap_or_default();
    // One-shot clients (one user message) and clients extending the session by one turn.
    if messages.len() == 1 || (seen > 0 && messages.len() == seen + 1) {
        return (false, last);
    }
    let mut t = String::from("Conversation so far:\n");
    for (role, text) in &messages[..messages.len() - 1] {
        t.push_str(&format!("[{role}] {text}\n"));
    }
    t.push_str(&format!("\nReply to the last user message:\n{last}"));
    (true, t)
}

impl Bridge {
    pub fn new(cfg: BridgeConfig) -> Arc<Self> {
        Arc::new(Self { cfg, sessions: Mutex::default(), clock: AtomicU64::new(0) })
    }

    fn resolve_model(&self, requested: &str) -> String {
        let r = requested.to_ascii_lowercase();
        MODELS.iter().find(|m| r.contains(**m)).map_or_else(|| self.cfg.default_model.clone(), |m| (*m).to_owned())
    }

    fn brain(&self, model: &str) -> ClaudeCli {
        ClaudeCli::new(ClaudeCliConfig { binary: self.cfg.claude_binary.clone(), model: model.to_owned(), ..ClaudeCliConfig::default() })
    }

    fn key(model: &str, system: &str, conversation: Option<&str>) -> String {
        let mut h = DefaultHasher::new();
        system.hash(&mut h);
        match conversation {
            Some(c) => format!("{model}:conv:{c}:{:x}", h.finish()),
            None => format!("{model}:sys:{:x}", h.finish()),
        }
    }

    async fn slot(&self, key: String) -> Arc<Slot> {
        let mut map = self.sessions.lock().await;
        let tick = self.clock.fetch_add(1, Ordering::Relaxed);
        if let Some(s) = map.get(&key) {
            s.used.store(tick, Ordering::Relaxed);
            return s.clone();
        }
        if map.len() >= MAX_SESSIONS
            && let Some(old) = map
                .values()
                .filter(|s| s.waiting.load(Ordering::Relaxed) == 0)
                .min_by_key(|s| s.used.load(Ordering::Relaxed))
                .map(|s| s.key.clone())
        {
            map.remove(&old);
        }
        let slot = Arc::new(Slot {
            key: key.clone(),
            used: AtomicU64::new(tick),
            waiting: AtomicUsize::new(0),
            state: Arc::new(Mutex::new(None)),
        });
        map.insert(key, slot.clone());
        slot
    }

    pub fn prewarm_system(&self) -> Option<&str> {
        self.cfg.prewarm_system.as_deref()
    }

    /// Open the exact session a known client will use, so its first request is hot.
    pub async fn prewarm(&self, system: &str) -> Result<(), BrainError> {
        let model = self.cfg.default_model.clone();
        let slot = self.slot(Self::key(&model, system, None)).await;
        let mut st = slot.state.lock().await;
        let mut session = self.brain(&model).open(system).await?;
        session.warm_up().await?;
        *st = Some(Live { session, seen: 0, turns: 0 });
        Ok(())
    }

    /// Run one request on its session. Returns the held lock with the reply stream, so the
    /// session stays reserved until the caller finishes streaming.
    async fn start(&self, req: &ChatRequest) -> Result<(tokio::sync::OwnedMutexGuard<Option<Live>>, DeltaStream, String), ApiError> {
        let model = self.resolve_model(&req.model);
        let slot = self.slot(Self::key(&model, &req.system, req.conversation.as_deref())).await;
        if slot.waiting.fetch_add(1, Ordering::SeqCst) > MAX_QUEUE {
            slot.waiting.fetch_sub(1, Ordering::SeqCst);
            return Err(ApiError::Busy);
        }
        let mut guard = slot.state.clone().lock_owned().await;
        slot.waiting.fetch_sub(1, Ordering::SeqCst);

        let recycle = guard.as_ref().is_some_and(|l| l.turns >= MAX_TURNS);
        let seen = if recycle { 0 } else { guard.as_ref().map_or(0, |l| l.seen) };
        let (reset, text) = plan_turn(&req.messages, seen);
        if reset || recycle || guard.is_none() {
            *guard = None;
            let mut session = self.brain(&model).open(&req.system).await.map_err(|e| classify(&e))?;
            session.warm_up().await.map_err(|e| classify(&e))?;
            *guard = Some(Live { session, seen: 0, turns: 0 });
        }
        let live = guard.as_mut().expect("session just opened");
        let stream = live.session.send(Turn::text(text)).await.map_err(|e| classify(&e))?;
        live.turns += 1;
        live.seen = if reset { req.messages.len() + 1 } else { live.seen + 2 };
        Ok((guard, stream, model))
    }
}

struct Http {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Http {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

async fn read_request(stream: &mut BufReader<TcpStream>) -> Result<Http, ApiError> {
    let bad = |m: &str| ApiError::BadRequest(m.to_owned());
    let mut line = String::new();
    stream.read_line(&mut line).await.map_err(|_| bad("could not read the request"))?;
    let mut parts = line.split_whitespace();
    let (method, path) =
        (parts.next().ok_or_else(|| bad("empty request"))?.to_owned(), parts.next().ok_or_else(|| bad("no path"))?.to_owned());
    let mut headers = Vec::new();
    loop {
        let mut h = String::new();
        let n = stream.read_line(&mut h).await.map_err(|_| bad("could not read headers"))?;
        if n == 0 || h.trim().is_empty() {
            break;
        }
        if headers.len() > 64 {
            return Err(bad("too many headers"));
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.push((k.trim().to_owned(), v.trim().to_owned()));
        }
    }
    let len: usize = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-length")).and_then(|(_, v)| v.parse().ok()).unwrap_or(0);
    if len > MAX_BODY {
        return Err(bad("request body too large"));
    }
    let mut body = vec![0u8; len];
    stream.read_exact(&mut body).await.map_err(|_| bad("body shorter than Content-Length"))?;
    Ok(Http { method, path, headers, body })
}

fn token_ok(given: &str, want: &str) -> bool {
    let (a, b) = (given.as_bytes(), want.as_bytes());
    // Constant time over the longer length, so the length difference leaks nothing useful.
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        diff |= usize::from(a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0));
    }
    diff == 0
}

async fn respond(w: &mut (impl AsyncWrite + Unpin), status: u16, ctype: &str, body: &str) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        429 => "Too Many Requests",
        _ => "Bad Gateway",
    };
    let head =
        format!("HTTP/1.1 {status} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    w.write_all(head.as_bytes()).await?;
    w.write_all(body.as_bytes()).await?;
    w.flush().await
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn chunk(id: &str, model: &str, delta: Value, finish: Value) -> String {
    let v = json!({ "id": id, "object": "chat.completion.chunk", "created": now_secs(), "model": model,
        "choices": [{ "index": 0, "delta": delta, "finish_reason": finish }] });
    format!("data: {v}\n\n")
}

impl Bridge {
    pub async fn serve(self: Arc<Self>, listener: TcpListener) {
        loop {
            let Ok((sock, _)) = listener.accept().await else { continue };
            let me = self.clone();
            tokio::spawn(async move {
                let mut sock = BufReader::new(sock);
                let result = match read_request(&mut sock).await {
                    Ok(req) => me.handle(&mut sock, req).await,
                    Err(e) => Err(e),
                };
                if let Err(e) = result {
                    let _ = respond(sock.get_mut(), e.status(), "application/json", &e.body()).await;
                }
            });
        }
    }

    async fn handle(&self, sock: &mut BufReader<TcpStream>, req: Http) -> Result<(), ApiError> {
        let bearer =
            req.header("authorization").and_then(|h| h.strip_prefix("Bearer ").or_else(|| h.strip_prefix("bearer "))).unwrap_or("");
        if !token_ok(bearer, &self.cfg.token) {
            return Err(ApiError::Unauthorized);
        }
        let path = req.path.split('?').next().unwrap_or("");
        let w = sock.get_mut();
        match (req.method.as_str(), path) {
            ("GET", "/v1/models") => {
                let data: Vec<Value> = MODELS.iter().map(|m| json!({ "id": m, "object": "model", "owned_by": "anthropic" })).collect();
                let _ = respond(w, 200, "application/json", &json!({ "object": "list", "data": data }).to_string()).await;
                Ok(())
            }
            ("POST", "/v1/chat/completions") => {
                let chat = parse_chat(&req.body, req.header("x-conversation-id").map(str::to_owned))?;
                self.chat(w, chat).await
            }
            _ => Err(ApiError::NotFound),
        }
    }

    async fn chat(&self, w: &mut TcpStream, chat: ChatRequest) -> Result<(), ApiError> {
        let t0 = Instant::now();
        let (_guard, mut stream, model) = self.start(&chat).await?;
        let id = format!("chatcmpl-osd{}", now_secs());
        // Wait for the first token before writing headers, so a rate limit is a real 429.
        let first = match stream.next().await {
            Some(Ok(d)) => Some(d),
            Some(Err(e)) => return Err(classify(&e)),
            None => None,
        };
        eprintln!("osd-bridge: {model} first token in {} ms", t0.elapsed().as_millis());
        if !chat.stream {
            let mut text = first.unwrap_or_default();
            while let Some(d) = stream.next().await {
                text.push_str(&d.map_err(|e| classify(&e))?);
            }
            let v = json!({ "id": id, "object": "chat.completion", "created": now_secs(), "model": model,
                "choices": [{ "index": 0, "message": { "role": "assistant", "content": text }, "finish_reason": "stop" }],
                "usage": { "prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0 } });
            let _ = respond(w, 200, "application/json", &v.to_string()).await;
            return Ok(());
        }
        let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
        let io = async {
            w.write_all(head.as_bytes()).await?;
            w.write_all(chunk(&id, &model, json!({ "role": "assistant", "content": "" }), Value::Null).as_bytes()).await?;
            if let Some(d) = first {
                w.write_all(chunk(&id, &model, json!({ "content": d }), Value::Null).as_bytes()).await?;
            }
            while let Some(d) = stream.next().await {
                match d {
                    Ok(d) => w.write_all(chunk(&id, &model, json!({ "content": d }), Value::Null).as_bytes()).await?,
                    Err(e) => {
                        w.write_all(format!("data: {}\n\n", classify(&e).body()).as_bytes()).await?;
                        break;
                    }
                }
            }
            w.write_all(chunk(&id, &model, json!({}), json!("stop")).as_bytes()).await?;
            w.write_all(b"data: [DONE]\n\n").await?;
            w.flush().await
        };
        // A write error means the client left: dropping `stream` interrupts the turn.
        let _ = io.await;
        Ok(())
    }
}

/// Read 32 random bytes from the OS and hex them. No extra crate, no network.
pub fn random_token() -> std::io::Result<String> {
    let mut buf = [0u8; 32];
    std::io::Read::read_exact(&mut std::fs::File::open("/dev/urandom")?, &mut buf)?;
    Ok(buf.iter().map(|b| format!("{b:02x}")).collect())
}

/// Write the token to `path` with mode 600, creating its folder (mode 700) if needed.
pub fn write_token_file(path: &Path, token: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    if let Some(dir) = path.parent() {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    }
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
    // The file may have existed with looser permissions.
    std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    f.write_all(token.as_bytes())?;
    f.write_all(b"\n")
}

pub fn default_token_path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/openskydive/bridge-token"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect()
    }

    #[test]
    fn parses_openai_requests_with_text_parts_and_rejects_the_rest() {
        let body = br#"{"model":"claude-sonnet","stream":true,"messages":[{"role":"system","content":"S"},{"role":"user","content":[{"type":"text","text":"hi"}]}]}"#;
        let r = parse_chat(body, None).unwrap();
        assert_eq!((r.system.as_str(), r.stream, r.messages), ("S", true, m(&[("user", "hi")])));
        assert!(matches!(parse_chat(b"{}", None), Err(ApiError::BadRequest(_))));
        assert!(matches!(parse_chat(br#"{"messages":[{"role":"tool","content":"x"}]}"#, None), Err(ApiError::BadRequest(_))));
        assert!(matches!(parse_chat(br#"{"messages":[{"role":"assistant","content":"x"}]}"#, None), Err(ApiError::BadRequest(_))));
    }

    #[test]
    fn turn_planning_sends_only_the_new_message_when_the_session_has_the_rest() {
        // one-shot client: always just the one user message
        assert_eq!(plan_turn(&m(&[("user", "a")]), 0), (false, "a".into()));
        assert_eq!(plan_turn(&m(&[("user", "b")]), 2), (false, "b".into()));
        // a client that extends the session by one user turn
        assert_eq!(plan_turn(&m(&[("user", "a"), ("assistant", "x"), ("user", "b")]), 2), (false, "b".into()));
        // history the session has not seen: reset and replay
        let (reset, text) = plan_turn(&m(&[("user", "a"), ("assistant", "x"), ("user", "b")]), 0);
        assert!(reset && text.contains("[user] a") && text.contains("[assistant] x") && text.ends_with("b"));
    }

    #[test]
    fn limits_become_429_and_other_failures_502() {
        let limited = classify(&BrainError::Backend("Claude AI usage limit reached|1765900000".into()));
        assert_eq!(limited.status(), 429);
        assert!(limited.to_string().contains("rate limited"));
        assert_eq!(classify(&BrainError::Process("claude exited".into())).status(), 502);
    }

    #[test]
    fn token_compare_and_token_file_permissions() {
        assert!(token_ok("abc", "abc") && !token_ok("abd", "abc") && !token_ok("ab", "abc") && !token_ok("", "abc"));
        let dir = std::env::temp_dir().join(format!("osd-bridge-test-{}", now_secs() ^ std::process::id() as u64));
        let path = dir.join("bridge-token");
        let t = random_token().unwrap();
        assert_eq!(t.len(), 64);
        write_token_file(&path, &t).unwrap();
        let mode = std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&path).unwrap().permissions());
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(std::fs::read_to_string(&path).unwrap().trim(), t);
    }
}
