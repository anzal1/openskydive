use crate::{Brain, BrainError, Capabilities, DeltaStream, Session, Turn};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const DEFAULT_MODEL: &str = "deepseek-ai/deepseek-v4.1-flash-maas";
const TOKEN_TTL: Duration = Duration::from_secs(45 * 60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Auth {
    None,
    Bearer(String),
    /// `gcloud auth print-access-token`, with the project sent as `x-goog-user-project`.
    Gcloud {
        project: String,
    },
}

/// Resolved settings. Built from `OSD_*` variables like the JS proof of concept:
/// `OSD_BRAIN=vertex` (+ `OSD_GCP_PROJECT`, `OSD_GCP_REGION`) or `OSD_BRAIN=openai-compatible`
/// (+ `OSD_BASE_URL`, `OSD_API_KEY`), and `OSD_MODEL`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrainConfig {
    pub url: String,
    pub auth: Auth,
    pub model: String,
}

impl BrainConfig {
    pub fn from_env() -> Result<Self, BrainError> {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, BrainError> {
        let model = get("OSD_MODEL").unwrap_or_else(|| DEFAULT_MODEL.to_owned());
        match get("OSD_BRAIN").as_deref().unwrap_or("vertex") {
            "vertex" => {
                let project =
                    get("OSD_GCP_PROJECT").ok_or_else(|| BrainError::Config("set OSD_GCP_PROJECT for the vertex brain".into()))?;
                let region = get("OSD_GCP_REGION").unwrap_or_else(|| "global".into());
                let host =
                    if region == "global" { "aiplatform.googleapis.com".to_owned() } else { format!("{region}-aiplatform.googleapis.com") };
                let url = format!("https://{host}/v1/projects/{project}/locations/{region}/endpoints/openapi/chat/completions");
                Ok(Self { url, auth: Auth::Gcloud { project }, model })
            }
            "openai-compatible" => {
                let base =
                    get("OSD_BASE_URL").ok_or_else(|| BrainError::Config("set OSD_BASE_URL for the openai-compatible brain".into()))?;
                let url = format!("{}/chat/completions", base.trim_end_matches('/'));
                let auth = get("OSD_API_KEY").filter(|k| !k.is_empty()).map_or(Auth::None, Auth::Bearer);
                Ok(Self { url, auth, model })
            }
            other => Err(BrainError::Config(format!("unknown OSD_BRAIN '{other}' (use vertex or openai-compatible)"))),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SseItem {
    Delta(String),
    Usage(Usage),
    Done,
}

/// Incremental parser for an OpenAI-style server-sent-events body. Feed raw bytes as they
/// arrive; chunk boundaries may fall anywhere, including inside a UTF-8 character.
#[derive(Default)]
pub struct SseParser {
    buf: Vec<u8>,
}

impl SseParser {
    pub fn push(&mut self, bytes: &[u8]) -> Vec<SseItem> {
        self.buf.extend_from_slice(bytes);
        let mut out = Vec::new();
        while let Some(i) = self.buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=i).collect();
            let line = String::from_utf8_lossy(&line);
            let Some(payload) = line.trim().strip_prefix("data:") else { continue };
            let payload = payload.trim();
            if payload == "[DONE]" {
                out.push(SseItem::Done);
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(payload) else { continue };
            if let Some(u) = v.get("usage").filter(|u| !u.is_null()) {
                out.push(SseItem::Usage(Usage {
                    prompt_tokens: u["prompt_tokens"].as_u64().unwrap_or(0),
                    completion_tokens: u["completion_tokens"].as_u64().unwrap_or(0),
                }));
            }
            if let Some(d) = v["choices"][0]["delta"]["content"].as_str().filter(|d| !d.is_empty()) {
                out.push(SseItem::Delta(d.to_owned()));
            }
        }
        out
    }
}

/// Any OpenAI-compatible chat endpoint with streaming: Vertex partner models, OpenAI, Groq,
/// Together, vLLM, Ollama, LM Studio.
#[derive(Clone)]
pub struct OpenAiCompatible {
    inner: Arc<Inner>,
}

struct Inner {
    client: reqwest::Client,
    cfg: BrainConfig,
    token: Mutex<Option<(String, Instant)>>,
    stats: Stats,
}

/// One open session. The endpoint is stateless, so every turn resends system + turn; the fixed
/// system prompt comes first so provider prefix caches hit.
pub struct OpenAiSession {
    inner: Arc<Inner>,
    system: String,
}

/// Running totals, for cost reporting.
#[derive(Default)]
pub struct Stats {
    pub calls: AtomicU64,
    pub tokens_in: AtomicU64,
    pub tokens_out: AtomicU64,
}

impl OpenAiCompatible {
    pub fn new(cfg: BrainConfig) -> Self {
        Self { inner: Arc::new(Inner { client: reqwest::Client::new(), cfg, token: Mutex::new(None), stats: Stats::default() }) }
    }

    pub fn from_env() -> Result<Self, BrainError> {
        Ok(Self::new(BrainConfig::from_env()?))
    }

    pub fn stats(&self) -> &Stats {
        &self.inner.stats
    }

    pub fn model(&self) -> &str {
        &self.inner.cfg.model
    }
}

impl Inner {
    async fn bearer(&self) -> Result<Option<(String, Option<String>)>, BrainError> {
        match &self.cfg.auth {
            Auth::None => Ok(None),
            Auth::Bearer(k) => Ok(Some((k.clone(), None))),
            Auth::Gcloud { project } => {
                if let Some((t, at)) = self.token.lock().unwrap().as_ref() {
                    if at.elapsed() < TOKEN_TTL {
                        return Ok(Some((t.clone(), Some(project.clone()))));
                    }
                }
                let out = tokio::process::Command::new("gcloud")
                    .args(["auth", "print-access-token"])
                    .output()
                    .await
                    .map_err(|e| BrainError::Auth(format!("could not run gcloud: {e}")))?;
                if !out.status.success() {
                    return Err(BrainError::Auth(String::from_utf8_lossy(&out.stderr).trim().to_owned()));
                }
                let token = String::from_utf8_lossy(&out.stdout).trim().to_owned();
                *self.token.lock().unwrap() = Some((token.clone(), Instant::now()));
                Ok(Some((token, Some(project.clone()))))
            }
        }
    }
}

impl Brain for OpenAiCompatible {
    type Session = OpenAiSession;

    fn name(&self) -> String {
        format!("openai-compatible:{}", self.inner.cfg.model)
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities { streaming: true, ..Capabilities::default() }
    }

    async fn open(&self, system: &str) -> Result<OpenAiSession, BrainError> {
        Ok(OpenAiSession { inner: self.inner.clone(), system: system.to_owned() })
    }
}

impl Session for OpenAiSession {
    async fn send(&mut self, turn: Turn) -> Result<DeltaStream, BrainError> {
        let inner = self.inner.clone();
        inner.stats.calls.fetch_add(1, Ordering::Relaxed);
        let auth = inner.bearer().await?;
        let body = json!({
            "model": inner.cfg.model, "stream": true, "max_tokens": 300, "temperature": 0,
            "stream_options": { "include_usage": true },
            "messages": [
                { "role": "system", "content": self.system },
                { "role": "user", "content": turn.text },
            ],
        });
        let mut req = inner.client.post(&inner.cfg.url).json(&body);
        if let Some((token, project)) = auth {
            req = req.bearer_auth(token);
            if let Some(p) = project {
                req = req.header("x-goog-user-project", p);
            }
        }
        Ok(DeltaStream::spawn(|tx| async move {
            let mut res = match req.send().await {
                Ok(r) => r,
                Err(e) => return drop(tx.send(Err(BrainError::Transport(e.to_string()))).await),
            };
            if !res.status().is_success() {
                let status = res.status().as_u16();
                let body = res.text().await.unwrap_or_default();
                let body = body.chars().take(200).collect();
                return drop(tx.send(Err(BrainError::Http { status, body })).await);
            }
            let mut sse = SseParser::default();
            loop {
                match res.chunk().await {
                    Ok(Some(chunk)) => {
                        for item in sse.push(&chunk) {
                            match item {
                                SseItem::Delta(d) => {
                                    if tx.send(Ok(d)).await.is_err() {
                                        return;
                                    }
                                }
                                SseItem::Usage(u) => {
                                    inner.stats.tokens_in.fetch_add(u.prompt_tokens, Ordering::Relaxed);
                                    inner.stats.tokens_out.fetch_add(u.completion_tokens, Ordering::Relaxed);
                                }
                                SseItem::Done => {}
                            }
                        }
                    }
                    Ok(None) => return,
                    Err(e) => return drop(tx.send(Err(BrainError::Transport(e.to_string()))).await),
                }
            }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sse_survives_chunks_split_anywhere_including_inside_a_character() {
        let body = "data: {\"choices\":[{\"delta\":{\"content\":\"press \"}}]}\n\n\
                    data: {\"choices\":[{\"delta\":{\"content\":\"#e1é\"}}]}\n\n\
                    data: {\"choices\":[],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":3}}\n\ndata: [DONE]\n\n";
        let bytes = body.as_bytes();
        for split in 1..bytes.len() {
            let mut p = SseParser::default();
            let mut items = p.push(&bytes[..split]);
            items.extend(p.push(&bytes[split..]));
            let text: String = items.iter().filter_map(|i| if let SseItem::Delta(d) = i { Some(d.as_str()) } else { None }).collect();
            assert_eq!(text, "press #e1é", "split at {split}");
            assert!(items.contains(&SseItem::Usage(Usage { prompt_tokens: 10, completion_tokens: 3 })));
            assert_eq!(items.last(), Some(&SseItem::Done));
        }
    }

    #[test]
    fn config_follows_the_js_environment_contract() {
        let env = |pairs: &'static [(&str, &str)]| move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string());
        let v = BrainConfig::from_lookup(env(&[("OSD_BRAIN", "vertex"), ("OSD_GCP_PROJECT", "p1")])).unwrap();
        assert_eq!(v.url, "https://aiplatform.googleapis.com/v1/projects/p1/locations/global/endpoints/openapi/chat/completions");
        assert_eq!(v.auth, Auth::Gcloud { project: "p1".into() });
        assert_eq!(v.model, DEFAULT_MODEL);
        let r = BrainConfig::from_lookup(env(&[("OSD_GCP_PROJECT", "p1"), ("OSD_GCP_REGION", "us-east5")])).unwrap();
        assert!(r.url.starts_with("https://us-east5-aiplatform.googleapis.com/"));
        let o = BrainConfig::from_lookup(env(&[
            ("OSD_BRAIN", "openai-compatible"),
            ("OSD_BASE_URL", "http://localhost:11434/v1/"),
            ("OSD_MODEL", "qwen3.5:9b"),
        ]))
        .unwrap();
        assert_eq!((o.url.as_str(), &o.auth, o.model.as_str()), ("http://localhost:11434/v1/chat/completions", &Auth::None, "qwen3.5:9b"));
        assert!(BrainConfig::from_lookup(env(&[("OSD_BRAIN", "vertex")])).is_err());
        assert!(BrainConfig::from_lookup(env(&[("OSD_BRAIN", "openai-compatible")])).is_err());
    }
}
