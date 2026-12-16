use clap::Parser;
use osd_bridge::{Bridge, BridgeConfig, default_token_path, random_token, write_token_file};
use std::path::PathBuf;
use tokio::net::TcpListener;

/// Serve your Claude subscription as a local OpenAI-compatible endpoint (official `claude` CLI, kept warm).
#[derive(Parser)]
#[command(name = "osd-bridge", version)]
struct Args {
    /// Address to listen on. Keep it 127.0.0.1 unless a container must reach it: see the README.
    #[arg(long, default_value = "127.0.0.1")]
    bind: String,
    #[arg(long, default_value_t = 8787)]
    port: u16,
    /// Default model: haiku (fastest), sonnet or opus.
    #[arg(long, default_value = "haiku")]
    model: String,
    /// Where the bearer token is written (mode 600). Default: ~/.config/openskydive/bridge-token
    #[arg(long)]
    token_file: Option<PathBuf>,
    /// The official CLI binary.
    #[arg(long, env = "OSD_CLAUDE_BIN", default_value = "claude")]
    claude: String,
    /// Skip warming the session for osd-app's own system prompt.
    #[arg(long)]
    no_prewarm: bool,
}

#[tokio::main]
async fn main() {
    if let Err(e) = run(Args::parse()).await {
        eprintln!("osd-bridge: {e}");
        std::process::exit(1);
    }
}

async fn run(args: Args) -> Result<(), String> {
    let path = args.token_file.or_else(default_token_path).ok_or("no home directory for the token file; pass --token-file")?;
    let token = random_token().map_err(|e| format!("cannot read random bytes: {e}"))?;
    write_token_file(&path, &token).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    let listener = TcpListener::bind((args.bind.as_str(), args.port))
        .await
        .map_err(|e| format!("cannot listen on {}:{}: {e}", args.bind, args.port))?;
    let bridge = Bridge::new(BridgeConfig {
        default_model: args.model.clone(),
        claude_binary: args.claude,
        token: token.clone(),
        prewarm_system: (!args.no_prewarm).then(osd_core::prompt::system_prompt),
    });
    println!("osd-bridge listening on http://{}:{}/v1 (default model {})", args.bind, args.port, args.model);
    println!("bearer token: {token}");
    println!("token file:   {} (mode 600)", path.display());
    if let Some(sys) = bridge.prewarm_system() {
        let t = std::time::Instant::now();
        match bridge.prewarm(sys).await {
            Ok(()) => println!("warm session ready in {} ms", t.elapsed().as_millis()),
            Err(e) => eprintln!("osd-bridge: warm-up failed, the first request will pay it: {e}"),
        }
    }
    tokio::select! {
        () = bridge.serve(listener) => {}
        _ = tokio::signal::ctrl_c() => {}
    }
    Ok(())
}
