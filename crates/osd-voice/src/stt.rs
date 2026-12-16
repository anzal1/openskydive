//! Speech to text behind one trait, so a local model, a subprocess engine or a cloud service
//! are interchangeable.
//!
//! Which engines were on this machine, checked before anything was written:
//!
//! | Model on disk | Format | Loads in Rust as it is? |
//! |---|---|---|
//! | `mlx-community/whisper-large-v3-turbo` | MLX safetensors, `blocks.N.attn.query` names | No. candle's whisper expects the Hugging Face layout, so it needs a tensor rename pass and a mel filter file; whisper-rs needs ggml, which is not on disk. |
//! | `Qwen/Qwen3-ASR-0.6B-hf` | Hugging Face safetensors | No Rust runtime implements the Qwen3-ASR architecture, and ort needs an ONNX export, which is not on disk. |
//! | `mlx-community/Qwen3-ASR-0.6B-bf16` | MLX safetensors | Same: nothing in Rust runs it, MLX itself does. |
//!
//! So the engine is a process. [`SubprocessStt`] speaks a line protocol to it and
//! `engines/mlx_engine.py` is one such engine, running Qwen3-ASR on MLX through the `mlx-audio`
//! package that is already installed in `personal/tools/daai-voice/.venv-mlx`.
//!
//! Line protocol (UTF-8 JSON, one object per line):
//! ```text
//! engine -> host  {"ready": true}
//! host -> engine  {"id": 7, "pcm": "<base64 of 16 kHz mono i16 little endian>"}
//! engine -> host  {"id": 7, "text": "open notes"}        or   {"id": 7, "error": "why"}
//! ```

use base64::Engine as _;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Duration;

#[derive(Debug, thiserror::Error)]
pub enum SttError {
    #[error("cannot start the engine: {0}")]
    Start(String),
    #[error("the engine did not become ready: {0}")]
    NotReady(String),
    #[error("the engine closed")]
    Closed,
    #[error("the engine took longer than {0:?}")]
    Timeout(Duration),
    #[error("the engine said: {0}")]
    Engine(String),
}

/// Anything that turns 16 kHz mono speech into text. Blocking: the lane calls it from its own
/// worker thread, so an implementation may block on a model or a network request.
pub trait SpeechToText: Send + 'static {
    fn transcribe(&mut self, pcm: &[i16]) -> Result<String, SttError>;
    fn name(&self) -> String {
        "stt".into()
    }
}

/// The MLX engine source. It reads its model directory from `argv[1]`.
pub const MLX_ENGINE_SCRIPT: &str = include_str!("../engines/mlx_engine.py");

/// An engine in another process, spoken to over stdin and stdout.
pub struct SubprocessStt {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    next_id: u64,
    label: String,
    timeout: Duration,
}

impl SubprocessStt {
    /// Start `cmd` and wait for its `{"ready": true}` line (model loading takes a few seconds).
    pub fn spawn(mut cmd: Command, ready_timeout: Duration) -> Result<Self, SttError> {
        let label = format!("{:?}", cmd.get_program());
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| SttError::Start(format!("{label}: {e}")))?;
        let stdin = child.stdin.take().ok_or_else(|| SttError::Start("no stdin".into()))?;
        let stdout = child.stdout.take().ok_or_else(|| SttError::Start("no stdout".into()))?;
        let (tx, lines) = mpsc::channel();
        std::thread::Builder::new()
            .name("osd-stt-reader".into())
            .spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if tx.send(line).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| SttError::Start(e.to_string()))?;
        let me = Self { child, stdin, lines, next_id: 1, label, timeout: Duration::from_secs(30) };
        match me.lines.recv_timeout(ready_timeout) {
            Ok(l) if serde_json::from_str::<Value>(&l).is_ok_and(|v| v["ready"] == true) => Ok(me),
            Ok(l) => Err(SttError::NotReady(format!("first line was {l:?}"))),
            Err(RecvTimeoutError::Timeout) => Err(SttError::NotReady(format!("no ready line in {ready_timeout:?}"))),
            Err(RecvTimeoutError::Disconnected) => Err(SttError::NotReady("it exited before it was ready".into())),
        }
    }

    /// The bundled MLX engine (`engines/mlx_engine.py`, compiled into this crate): `python` runs it
    /// against a local model directory. `python` must have `mlx-audio` installed.
    pub fn mlx(python: &std::path::Path, model_dir: &std::path::Path, ready_timeout: Duration) -> Result<Self, SttError> {
        let mut cmd = Command::new(python);
        // -I: ignore PYTHON* variables and the user site, so only the interpreter's own packages load.
        cmd.arg("-I").arg("-c").arg(MLX_ENGINE_SCRIPT).arg(model_dir);
        Self::spawn(cmd, ready_timeout)
    }

    pub fn set_timeout(&mut self, t: Duration) {
        self.timeout = t;
    }
}

impl SpeechToText for SubprocessStt {
    fn transcribe(&mut self, pcm: &[i16]) -> Result<String, SttError> {
        let id = self.next_id;
        self.next_id += 1;
        let bytes: Vec<u8> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
        let req = json!({"id": id, "pcm": base64::engine::general_purpose::STANDARD.encode(bytes)});
        writeln!(self.stdin, "{req}").and_then(|()| self.stdin.flush()).map_err(|_| SttError::Closed)?;
        loop {
            let line = match self.lines.recv_timeout(self.timeout) {
                Ok(l) => l,
                Err(RecvTimeoutError::Timeout) => return Err(SttError::Timeout(self.timeout)),
                Err(RecvTimeoutError::Disconnected) => return Err(SttError::Closed),
            };
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            if v["id"] != id {
                continue; // a late answer to a request that already timed out
            }
            if let Some(e) = v["error"].as_str() {
                return Err(SttError::Engine(e.to_owned()));
            }
            return Ok(v["text"].as_str().unwrap_or_default().trim().to_owned());
        }
    }

    fn name(&self) -> String {
        format!("subprocess {}", self.label)
    }
}

impl Drop for SubprocessStt {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The newest snapshot of a Hugging Face repo in the local cache, like `Qwen/Qwen3-ASR-0.6B-hf`.
/// Never downloads: `None` when the model is not already on disk.
pub fn find_hf_snapshot(repo: &str) -> Option<std::path::PathBuf> {
    let hub = std::env::var_os("HF_HUB_CACHE").map(std::path::PathBuf::from).or_else(|| {
        std::env::var_os("HF_HOME")
            .map(|h| std::path::PathBuf::from(h).join("hub"))
            .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".cache/huggingface/hub")))
    })?;
    let snapshots = hub.join(format!("models--{}", repo.replace('/', "--"))).join("snapshots");
    std::fs::read_dir(snapshots)
        .ok()?
        .filter_map(Result::ok)
        .filter(|e| e.path().join("config.json").exists())
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
        .map(|e| e.path())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in engine: answers with the number of samples it was sent.
    const ECHO_ENGINE: &str = r#"
import sys, json, base64
print(json.dumps({"ready": True}), flush=True)
for line in sys.stdin:
    r = json.loads(line)
    n = len(base64.b64decode(r["pcm"])) // 2
    if n == 1:
        print(json.dumps({"id": r["id"], "error": "too short"}), flush=True)
    else:
        print(json.dumps({"id": r["id"], "text": " heard %d samples " % n}), flush=True)
"#;

    fn python() -> Option<Command> {
        let ok = Command::new("python3").arg("--version").output().is_ok_and(|o| o.status.success());
        ok.then(|| Command::new("python3"))
    }

    #[test]
    fn the_line_protocol_round_trips_text_and_errors() {
        let Some(mut cmd) = python() else { return };
        cmd.arg("-c").arg(ECHO_ENGINE);
        let mut stt = SubprocessStt::spawn(cmd, Duration::from_secs(10)).unwrap();
        assert_eq!(stt.transcribe(&[0; 1600]).unwrap(), "heard 1600 samples");
        assert!(matches!(stt.transcribe(&[0]), Err(SttError::Engine(e)) if e == "too short"));
        assert_eq!(stt.transcribe(&[0; 3]).unwrap(), "heard 3 samples", "an error does not break the session");
    }

    #[test]
    fn an_engine_that_never_says_ready_is_reported() {
        let Some(mut cmd) = python() else { return };
        cmd.arg("-c").arg("import time; time.sleep(30)");
        assert!(matches!(SubprocessStt::spawn(cmd, Duration::from_millis(300)), Err(SttError::NotReady(_))));
    }

    #[test]
    fn a_repo_that_is_not_cached_is_none() {
        assert_eq!(find_hf_snapshot("nobody/not-a-model-xyz"), None);
    }

    #[test]
    fn a_missing_engine_is_a_start_error() {
        let cmd = Command::new("/nonexistent/engine");
        assert!(matches!(SubprocessStt::spawn(cmd, Duration::from_secs(1)), Err(SttError::Start(_))));
    }
}
