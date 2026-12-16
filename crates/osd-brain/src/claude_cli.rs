//! Drives the official `claude` CLI as one warm, persistent process:
//!
//! ```text
//! claude -p --model <m> --input-format stream-json --output-format stream-json --verbose \
//!        --include-partial-messages --tools "" --system-prompt <system> ...
//! ```
//!
//! One JSON user message per line goes in on stdin. Tokens come out as `content_block_delta`
//! events and `result` ends the turn. The CLI uses the user's own login; this crate never reads
//! or copies its credentials. Cold first token is about 4 s and warm turns about 1 s, so the
//! session is opened at startup ([`Session::warm_up`]) and kept alive.

use crate::{Brain, BrainError, Capabilities, DeltaStream, Session, Turn};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;

#[derive(Debug, Clone)]
pub struct ClaudeCliConfig {
    pub binary: String,
    pub model: String,
    /// Where the CLI runs. Default: the temp dir, so no project `CLAUDE.md` leaks into the prompt.
    pub cwd: PathBuf,
    pub extra_args: Vec<String>,
    /// How long a cancelled turn may take to wind down before the process is replaced.
    pub interrupt_timeout: Duration,
}

impl Default for ClaudeCliConfig {
    fn default() -> Self {
        Self {
            binary: "claude".into(),
            model: "haiku".into(),
            cwd: std::env::temp_dir(),
            extra_args: Vec::new(),
            interrupt_timeout: Duration::from_secs(3),
        }
    }
}

impl ClaudeCliConfig {
    /// `OSD_CLAUDE_BIN` and `OSD_MODEL` override the defaults.
    pub fn from_env() -> Self {
        let mut c = Self::default();
        if let Ok(b) = std::env::var("OSD_CLAUDE_BIN") {
            c.binary = b;
        }
        if let Ok(m) = std::env::var("OSD_MODEL") {
            c.model = m;
        }
        c
    }

    pub fn args(&self, system: &str) -> Vec<String> {
        let mut a: Vec<String> = [
            "-p",
            "--model",
            &self.model,
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--tools",
            "",
            "--system-prompt",
            system,
            "--no-session-persistence",
            "--disable-slash-commands",
            "--strict-mcp-config",
            "--setting-sources",
            "",
        ]
        .map(str::to_owned)
        .to_vec();
        a.extend(self.extra_args.iter().cloned());
        a
    }
}

/// The few stream-json events the controller cares about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliEvent {
    Delta(String),
    /// A whole assistant message, used only if no deltas were streamed.
    Assistant(String),
    Result {
        is_error: bool,
        text: String,
    },
    Other,
}

/// Parse one stdout line of `--output-format stream-json`.
pub fn parse_cli_line(line: &str) -> CliEvent {
    let Ok(v) = serde_json::from_str::<Value>(line) else { return CliEvent::Other };
    match v["type"].as_str() {
        Some("stream_event") => match (v["event"]["type"].as_str(), v["event"]["delta"]["type"].as_str()) {
            (Some("content_block_delta"), Some("text_delta")) => {
                CliEvent::Delta(v["event"]["delta"]["text"].as_str().unwrap_or_default().to_owned())
            }
            _ => CliEvent::Other,
        },
        Some("assistant") => {
            let text: String = v["message"]["content"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|b| b["type"] == "text")
                .filter_map(|b| b["text"].as_str())
                .collect();
            CliEvent::Assistant(text)
        }
        Some("result") => CliEvent::Result {
            is_error: v["is_error"].as_bool().unwrap_or(false),
            text: v["result"].as_str().unwrap_or_default().to_owned(),
        },
        _ => CliEvent::Other,
    }
}

/// The priming turn: the shape of a real turn with an empty scene, and nothing to do.
pub const WARM_UP_TURN: &str = "Screen (rev 0):\n#e1 window \"Warm-up\" app=warmup\nDone so far: nothing\nMode: FINAL\nUser said: \"\" (this is a warm-up, nothing to do, reply with the single line: done)";

type Reply = mpsc::Sender<Result<String, BrainError>>;

struct Job {
    text: String,
    reply: Reply,
}

/// Owns the transport. Runs one turn at a time; a cancelled turn is interrupted and drained
/// before the next one starts, so replies never mix.
async fn run_actor(
    mut jobs: mpsc::Receiver<Job>,
    reader: impl AsyncBufRead + Unpin,
    mut writer: impl AsyncWrite + Unpin,
    interrupt_timeout: Duration,
    _child: Option<Child>,
) {
    let mut lines = reader.lines();
    let mut request = 0u64;
    while let Some(job) = jobs.recv().await {
        let user = json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "text", "text": job.text }] } });
        if write_line(&mut writer, &user).await.is_err() {
            let _ = job.reply.send(Err(BrainError::Process("claude stdin closed".into()))).await;
            return;
        }
        let mut cancelled = false;
        let mut saw_delta = false;
        loop {
            let next = async {
                if cancelled {
                    tokio::time::timeout(interrupt_timeout, lines.next_line()).await.ok()
                } else {
                    Some(lines.next_line().await)
                }
            };
            let line = tokio::select! {
                l = next => l,
                () = job.reply.closed(), if !cancelled => {
                    request += 1;
                    let interrupt = json!({ "type": "control_request", "request_id": format!("osd-{request}"), "request": { "subtype": "interrupt" } });
                    if write_line(&mut writer, &interrupt).await.is_err() {
                        return;
                    }
                    cancelled = true;
                    continue;
                }
            };
            let line = match line {
                None => return, // the cancelled turn never wound down: let the session respawn
                Some(Ok(Some(l))) => l,
                Some(Ok(None)) | Some(Err(_)) => {
                    let _ = job.reply.send(Err(BrainError::Process("claude exited".into()))).await;
                    return;
                }
            };
            match parse_cli_line(&line) {
                CliEvent::Delta(t) => {
                    saw_delta = true;
                    if !cancelled && job.reply.send(Ok(t)).await.is_err() {
                        continue; // closed() fires on the next loop and sends the interrupt
                    }
                }
                CliEvent::Assistant(t) if !saw_delta && !cancelled => {
                    let _ = job.reply.send(Ok(t)).await;
                }
                CliEvent::Result { is_error, text } => {
                    if is_error && !cancelled {
                        let _ = job.reply.send(Err(BrainError::Backend(text))).await;
                    }
                    break;
                }
                _ => {}
            }
        }
    }
}

async fn write_line(w: &mut (impl AsyncWrite + Unpin), v: &Value) -> std::io::Result<()> {
    let mut s = v.to_string();
    s.push('\n');
    w.write_all(s.as_bytes()).await?;
    w.flush().await
}

#[derive(Clone)]
pub struct ClaudeCli {
    cfg: ClaudeCliConfig,
}

impl ClaudeCli {
    pub fn new(cfg: ClaudeCliConfig) -> Self {
        Self { cfg }
    }
}

pub struct ClaudeCliSession {
    cfg: ClaudeCliConfig,
    system: String,
    jobs: Option<mpsc::Sender<Job>>,
}

impl ClaudeCliSession {
    fn ensure_alive(&mut self) -> Result<mpsc::Sender<Job>, BrainError> {
        if let Some(j) = self.jobs.as_ref().filter(|j| !j.is_closed()) {
            return Ok(j.clone());
        }
        let mut child = Command::new(&self.cfg.binary)
            .args(self.cfg.args(&self.system))
            .current_dir(&self.cfg.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| BrainError::Process(format!("could not start `{}`: {e}", self.cfg.binary)))?;
        let stdin = child.stdin.take().expect("piped");
        let stdout = child.stdout.take().expect("piped");
        let (tx, rx) = mpsc::channel(8);
        tokio::spawn(run_actor(rx, BufReader::new(stdout), stdin, self.cfg.interrupt_timeout, Some(child)));
        self.jobs = Some(tx.clone());
        Ok(tx)
    }
}

impl Brain for ClaudeCli {
    type Session = ClaudeCliSession;

    fn name(&self) -> String {
        format!("claude-cli:{}", self.cfg.model)
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities { persistent_session: true, streaming: true, ..Capabilities::default() }
    }

    async fn open(&self, system: &str) -> Result<ClaudeCliSession, BrainError> {
        let mut s = ClaudeCliSession { cfg: self.cfg.clone(), system: system.to_owned(), jobs: None };
        s.ensure_alive()?;
        Ok(s)
    }
}

impl Session for ClaudeCliSession {
    async fn send(&mut self, turn: Turn) -> Result<DeltaStream, BrainError> {
        let jobs = self.ensure_alive()?;
        let (reply, rx) = mpsc::channel(64);
        jobs.send(Job { text: turn.text, reply }).await.map_err(|_| BrainError::Process("claude session closed".into()))?;
        Ok(DeltaStream::from_channel(rx))
    }

    async fn warm_up(&mut self) -> Result<(), BrainError> {
        // A turn shaped like a real one (screen, history, mode, utterance) so the first real
        // command lands on a hot session: process up, prompt cache written, the same reply path
        // already used once. The reply is discarded.
        let s = self.send(Turn::text(WARM_UP_TURN)).await?;
        s.collect().await.map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{duplex, split};

    const FIXTURE: &str = include_str!("../tests/fixtures/claude-stream-haiku.jsonl");

    #[test]
    fn recorded_transcript_yields_tokens_then_end_of_turn() {
        let events: Vec<CliEvent> = FIXTURE.lines().map(parse_cli_line).collect();
        let text: String = events.iter().filter_map(|e| if let CliEvent::Delta(t) = e { Some(t.as_str()) } else { None }).collect();
        assert_eq!(text, "click #e1");
        assert_eq!(events.last(), Some(&CliEvent::Result { is_error: false, text: "click #e1".into() }));
        assert!(events.contains(&CliEvent::Assistant("click #e1".into())));
        assert_eq!(parse_cli_line("not json"), CliEvent::Other);
    }

    #[test]
    fn command_line_matches_the_documented_invocation() {
        let a = ClaudeCliConfig { model: "sonnet".into(), ..Default::default() }.args("SYS");
        let joined = a.join(" ");
        assert!(joined.starts_with(
            "-p --model sonnet --input-format stream-json --output-format stream-json --verbose --include-partial-messages --tools "
        ));
        assert!(joined.contains("--system-prompt SYS"));
    }

    /// A fake CLI on the other end of a pipe: replays the recorded transcript for each user line.
    /// On a control_request it answers with a result, the way an interrupted turn ends.
    async fn fake_cli(stream: tokio::io::DuplexStream, slow_first_turn: bool) {
        let (r, mut w) = split(stream);
        let mut lines = BufReader::new(r).lines();
        let mut turn = 0;
        while let Ok(Some(line)) = lines.next_line().await {
            let v: Value = serde_json::from_str(&line).unwrap();
            if v["type"] != "user" {
                continue;
            }
            turn += 1;
            if slow_first_turn && turn == 1 {
                let delta = json!({"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"type #e1 \"Sam"}}});
                w.write_all(format!("{delta}\n").as_bytes()).await.unwrap();
                // the controller moves on: expect an interrupt, then end the turn
                let next = lines.next_line().await.unwrap().unwrap();
                assert!(next.contains("\"interrupt\""), "got {next}");
                w.write_all(b"{\"type\":\"result\",\"subtype\":\"error_during_execution\",\"is_error\":true,\"result\":\"interrupted\"}\n")
                    .await
                    .unwrap();
            } else {
                for l in FIXTURE.lines() {
                    w.write_all(format!("{l}\n").as_bytes()).await.unwrap();
                }
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn warm_session_streams_a_turn_and_recovers_after_a_cancelled_one() {
        let (ours, theirs) = duplex(64 * 1024);
        tokio::spawn(fake_cli(theirs, true));
        let (r, w) = split(ours);
        let (jobs, rx) = mpsc::channel(8);
        tokio::spawn(run_actor(rx, BufReader::new(r), w, Duration::from_secs(3), None));
        let send = |text: &str| {
            let (reply, rx) = mpsc::channel(64);
            let jobs = jobs.clone();
            let text = text.to_owned();
            async move {
                jobs.send(Job { text, reply }).await.unwrap();
                DeltaStream::from_channel(rx)
            }
        };
        // Turn 1 starts streaming, then the controller drops it (a newer generation).
        let mut first = send("scene + utterance 1").await;
        assert_eq!(first.next().await.unwrap().unwrap(), "type #e1 \"Sam");
        drop(first);
        // Turn 2 queues behind the interrupt cleanup and still gets a clean reply.
        let second = send("scene + utterance 2").await;
        assert_eq!(second.collect().await.unwrap(), "click #e1");
    }

    /// Opt-in: needs the real `claude` CLI logged in. `cargo test -p osd-brain -- --ignored real_claude`
    #[tokio::test]
    #[ignore = "calls the real claude CLI (haiku)"]
    async fn real_claude_haiku_warm_turns() {
        let brain = ClaudeCli::new(ClaudeCliConfig::default());
        let mut s = brain.open("Reply ONLY with command lines, one per line. Verbs: click #ref, think text, done.").await.unwrap();
        s.warm_up().await.unwrap();
        let t = std::time::Instant::now();
        let out = s.send(Turn::text("Screen: #e1 button \"Mail\"\nUser said: open mail")).await.unwrap().collect().await.unwrap();
        eprintln!("warm turn {:?}: {out:?}", t.elapsed());
        assert!(out.contains("click"), "{out}");
    }
}
