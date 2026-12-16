//! End to end over a real socket, with a fake `claude` script standing in for the CLI.

use osd_bridge::{Bridge, BridgeConfig};
use std::os::unix::fs::PermissionsExt;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const FAKE_CLAUDE: &str = r#"#!/bin/bash
while IFS= read -r line; do
  case "$line" in
    *'"type":"user"'*)
      if [[ "$line" == *LIMIT* ]]; then
        echo '{"type":"result","is_error":true,"result":"Claude AI usage limit reached"}'
      else
        echo '{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"po"}}}'
        echo '{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"ng"}}}'
        echo '{"type":"result","is_error":false,"result":"pong"}'
      fi;;
  esac
done
"#;

async fn start() -> String {
    let dir = std::env::temp_dir().join(format!("osd-bridge-http-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bin = dir.join("claude");
    std::fs::write(&bin, FAKE_CLAUDE).unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let bridge = Bridge::new(BridgeConfig {
        default_model: "haiku".into(),
        claude_binary: bin.display().to_string(),
        token: "secret".into(),
        prewarm_system: None,
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    tokio::spawn(bridge.serve(listener));
    addr
}

async fn call(addr: &str, method: &str, path: &str, token: Option<&str>, body: &str) -> (u16, String) {
    let mut s = TcpStream::connect(addr).await.unwrap();
    let auth = token.map(|t| format!("Authorization: Bearer {t}\r\n")).unwrap_or_default();
    let req = format!("{method} {path} HTTP/1.1\r\nHost: x\r\n{auth}Content-Length: {}\r\n\r\n{body}", body.len());
    s.write_all(req.as_bytes()).await.unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).await.unwrap();
    let status = out[9..12].parse().unwrap();
    (status, out.split_once("\r\n\r\n").map(|x| x.1.to_owned()).unwrap_or_default())
}

fn chat(content: &str, stream: bool) -> String {
    serde_json::json!({ "model": "claude", "stream": stream, "messages": [
        { "role": "system", "content": "be brief" }, { "role": "user", "content": content }] })
    .to_string()
}

#[tokio::test]
async fn serves_models_streams_sse_reuses_the_session_and_guards_the_door() {
    let addr = start().await;
    assert_eq!(call(&addr, "GET", "/v1/models", None, "").await.0, 401);
    assert_eq!(call(&addr, "GET", "/v1/models", Some("wrong"), "").await.0, 401);
    let (s, body) = call(&addr, "GET", "/v1/models", Some("secret"), "").await;
    assert!((s, body.contains("\"haiku\"")) == (200, true), "{body}");
    assert_eq!(call(&addr, "GET", "/nope", Some("secret"), "").await.0, 404);
    assert_eq!(call(&addr, "POST", "/v1/chat/completions", Some("secret"), "{}").await.0, 400);

    // two streamed turns on the same system prompt (the second hits the warm session)
    for _ in 0..2 {
        let (s, body) = call(&addr, "POST", "/v1/chat/completions", Some("secret"), &chat("hi", true)).await;
        assert_eq!(s, 200);
        assert!(body.contains("\"content\":\"po\"") && body.contains("\"content\":\"ng\""), "{body}");
        assert!(body.contains("\"finish_reason\":\"stop\"") && body.trim_end().ends_with("data: [DONE]"), "{body}");
    }
    // non-streaming
    let (s, body) = call(&addr, "POST", "/v1/chat/completions", Some("secret"), &chat("hi", false)).await;
    assert_eq!(s, 200);
    assert!(body.contains("\"content\":\"pong\""), "{body}");
}

#[tokio::test]
async fn a_subscription_limit_is_a_clear_429() {
    let addr = start().await;
    let (s, body) = call(&addr, "POST", "/v1/chat/completions", Some("secret"), &chat("LIMIT", true)).await;
    assert_eq!(s, 429, "{body}");
    assert!(body.contains("rate limited") && body.contains("usage limit reached"), "{body}");
}
