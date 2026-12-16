use clap::{Parser, ValueEnum};
use osd_app::config::{BrainKind, Config, ConfigError, VoiceMode};
use osd_app::demo_brain::DemoBrain;
use osd_app::fake::{parse_script, script_brain, script_host};
use osd_app::input::AppCommand;
use osd_app::runtime::{AppError, Outcome, drive, run_headless};
use osd_app::timeline;
use osd_brain::{ClaudeCli, FakeBrain, OpenAiCompatible};
use osd_core::testing::FakeHost;
use std::io::BufRead;
use std::path::PathBuf;
use tokio::sync::mpsc;

#[derive(Parser)]
#[command(name = "osd-app", version, about = "openskydive: a voice-driven computer-use agent with your own brain")]
struct Args {
    /// Use the offline fake desktop instead of the real host.
    #[arg(long)]
    fake_host: bool,
    /// Override brain.kind from the config. `fake` replays a scripted plan and needs --script.
    #[arg(long, value_enum)]
    brain: Option<BrainArg>,
    /// Run one command with no window, print the event timeline, and exit.
    #[arg(long, value_name = "TEXT")]
    script: Option<String>,
    /// No overlay: read one command per line from stdin and run it (a terminal, a headless box).
    #[arg(long)]
    stdin: bool,
    /// Config file. Default: ~/.config/openskydive/config.toml (written when missing).
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,
}

#[derive(Clone, Copy, ValueEnum)]
enum BrainArg {
    ClaudeCli,
    OpenaiCompatible,
    Fake,
}

enum BrainSel {
    Claude(ClaudeCli),
    OpenAi(OpenAiCompatible),
    Fake(FakeBrain),
    Demo(DemoBrain),
}

enum HostSel {
    Fake(FakeHost),
    #[cfg(feature = "mac")]
    Mac(osd_host_mac::MacHost),
    #[cfg(feature = "linux")]
    Linux(osd_host_linux::LinuxHost),
    #[cfg(feature = "windows")]
    Windows(osd_host_windows::WindowsHost),
}

macro_rules! with_brain {
    ($sel:expr, $b:ident => $body:expr) => {
        match $sel {
            BrainSel::Claude($b) => $body,
            BrainSel::OpenAi($b) => $body,
            BrainSel::Fake($b) => $body,
            BrainSel::Demo($b) => $body,
        }
    };
}

macro_rules! with_host {
    ($sel:expr, $h:ident => $body:expr) => {
        match $sel {
            HostSel::Fake($h) => $body,
            #[cfg(feature = "mac")]
            HostSel::Mac($h) => $body,
            #[cfg(feature = "linux")]
            HostSel::Linux($h) => $body,
            #[cfg(feature = "windows")]
            HostSel::Windows($h) => $body,
        }
    };
}

/// The one place the real macOS host plugs in. Build with `--features mac`.
#[cfg(feature = "mac")]
fn real_host() -> Result<HostSel, AppError> {
    Ok(HostSel::Mac(osd_host_mac::MacHost::new()))
}

/// The Linux host: AT-SPI2 for the scene and actions, XTest for input on X11. Build with `--features linux`.
#[cfg(all(feature = "linux", not(feature = "mac")))]
fn real_host() -> Result<HostSel, AppError> {
    Ok(HostSel::Linux(osd_host_linux::LinuxHost::new()))
}

/// The Windows host: UI Automation for the scene and actions, SendInput for input. Build with `--features windows`.
#[cfg(all(feature = "windows", not(any(feature = "mac", feature = "linux"))))]
fn real_host() -> Result<HostSel, AppError> {
    osd_host_windows::make_process_dpi_aware();
    Ok(HostSel::Windows(osd_host_windows::WindowsHost::new()))
}

#[cfg(not(any(feature = "mac", feature = "linux", feature = "windows")))]
fn real_host() -> Result<HostSel, AppError> {
    Err(AppError::Other(
        "no real host in this build: rebuild with `--features mac`, `--features linux` or `--features windows`, or pass --fake-host".into(),
    ))
}

fn load_config(path: Option<PathBuf>) -> Result<Config, ConfigError> {
    let path =
        path.or_else(Config::default_path).ok_or_else(|| ConfigError::Invalid("cannot find a home directory for the config".into()))?;
    Config::load_or_create(&path)
}

fn build(args: &Args, cfg: &Config) -> Result<(HostSel, BrainSel), AppError> {
    let steps = parse_script(args.script.as_deref().unwrap_or_default());
    let kind = match args.brain {
        Some(BrainArg::Fake) => None,
        Some(BrainArg::ClaudeCli) => Some(BrainKind::ClaudeCli),
        Some(BrainArg::OpenaiCompatible) => Some(BrainKind::OpenaiCompatible),
        None => Some(cfg.brain.kind.clone()),
    };
    let brain = match kind {
        None if args.script.is_some() => BrainSel::Fake(script_brain(&steps)),
        // No script: the rule brain, which reads the real screen and answers typed sentences.
        None => BrainSel::Demo(DemoBrain),
        // Starting the session at launch is what keeps the first turn warm: see runtime::drive.
        Some(BrainKind::ClaudeCli) => BrainSel::Claude(ClaudeCli::new(cfg.claude_cli())),
        Some(BrainKind::OpenaiCompatible) => BrainSel::OpenAi(OpenAiCompatible::new(cfg.openai(|n| std::env::var(n).ok())?)),
    };
    let host = if args.fake_host { HostSel::Fake(script_host(&steps)) } else { real_host()? };
    Ok((host, brain))
}

fn print_outcome(o: &Outcome, brain: &str) {
    println!("openskydive headless run (brain: {brain})");
    println!("warm-up: {:.0} ms (brain session open before the command)", o.warm.as_secs_f64() * 1000.0);
    println!("timeline:");
    print!("{}", timeline::render(&o.entries));
    let seq: Vec<String> = o.actions.iter().map(|c| c.to_line()).collect();
    println!("actions: {}", if seq.is_empty() { "none".to_owned() } else { seq.join("; ") });
}

fn main() {
    if let Err(e) = real_main() {
        eprintln!("osd-app: {e}");
        std::process::exit(1);
    }
}

fn real_main() -> Result<(), AppError> {
    let args = Args::parse();
    let cfg = load_config(args.config.clone())?;
    let (host, brain) = build(&args, &cfg)?;
    let controller_cfg = cfg.controller();
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(|e| AppError::Other(e.to_string()))?;

    if let Some(text) = args.script.clone() {
        let brain_name = match &brain {
            BrainSel::Claude(_) => "claude-cli",
            BrainSel::OpenAi(_) => "openai-compatible",
            BrainSel::Fake(_) => "fake",
            BrainSel::Demo(_) => "demo rules",
        };
        let outcome =
            rt.block_on(async { with_host!(host, h => with_brain!(&brain, b => run_headless(h, b, controller_cfg, &text).await)) })?;
        print_outcome(&outcome, brain_name);
        return Ok(());
    }

    if args.stdin {
        // Headless interactive: no window, no hotkey. Each line is a final transcript.
        let (tx, rx) = mpsc::unbounded_channel::<AppCommand>();
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                if tx.send(AppCommand::Type(line)).is_err() {
                    break;
                }
            }
            let _ = tx.send(AppCommand::Quit);
        });
        rt.block_on(async { with_host!(host, h => with_brain!(&brain, b => drive(h, b, controller_cfg, None, rx).await)) })?;
        return Ok(());
    }

    // Windowed: the overlay owns the main thread; the controller runs on its own runtime.
    let (tx, rx) = mpsc::unbounded_channel::<AppCommand>();
    let on_action = {
        let tx = tx.clone();
        move |a| {
            let _ = tx.send(AppCommand::from_island(a));
        }
    };
    let hotkey = cfg.input.hotkey.clone();
    // Voice loads its model in the background; the hotkey can hold the slot at once.
    let voice = osd_app::voice::start(&cfg.voice, tx.clone());
    let push_to_talk = (cfg.voice.mode == VoiceMode::PushToTalk).then_some(voice);
    osd_overlay::run(on_action, move |overlay| {
        // Hotkey registration must happen on the main thread, which is where `setup` runs.
        match osd_app::hotkey::register(&hotkey, tx.clone(), push_to_talk) {
            Ok(manager) => std::mem::forget(manager), // lives as long as the process
            Err(e) => eprintln!("osd-app: {e} (continuing without a hotkey)"),
        }
        std::thread::spawn(move || {
            let result = rt
                .block_on(async { with_host!(host, h => with_brain!(&brain, b => drive(h, b, controller_cfg, Some(overlay), rx).await)) });
            if let Err(e) = &result {
                eprintln!("osd-app: {e}");
            }
            std::process::exit(i32::from(result.is_err()));
        });
    });
    Ok(())
}
