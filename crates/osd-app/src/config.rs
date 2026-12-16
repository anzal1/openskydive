//! `~/.config/openskydive/config.toml`: which brain, which hotkey, the policy defaults.
//!
//! API keys never live here. An OpenAI-compatible brain names the environment variable that
//! holds its key (`api_key_env`), and the key is read from the process environment at launch.

use osd_brain::{Auth, BrainConfig, ClaudeCliConfig};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const DEFAULT_HOTKEY: &str = "ctrl+space";

/// Written when the file is missing. Every value shown is the built-in default.
pub const DEFAULT_CONFIG: &str = r#"# openskydive config. Delete any line to get its default.

[brain]
# "claude-cli": your Claude subscription through the official `claude` CLI, kept warm.
# "openai-compatible": any chat-completions endpoint with your own key.
kind = "claude-cli"
model = "haiku"

# Only for kind = "openai-compatible":
# base_url = "https://api.openai.com/v1"
# api_key_env = "OPENAI_API_KEY"   # the NAME of the environment variable. Never paste a key here.

[input]
# Opens the typed command bar. Format: modifiers joined by +, then a key.
hotkey = "ctrl+space"

[voice]
# "off": the typed command bar only (no microphone is opened).
# "push-to-talk": hold the hotkey and speak, let go to send. A quick tap still opens the bar.
# "always-listening": a voice activity detector finds where each command starts and ends.
mode = "off"
# An interpreter that has `mlx-audio` installed (the speech engine runs in it).
python = "python3"
# Where the speech model is: a folder, or a Hugging Face repo that is ALREADY in your local cache.
# Nothing is ever downloaded.
model = "mlx-community/Qwen3-ASR-0.6B-bf16"

[policy]
# Risky actions (send, delete, pay) show this countdown before they fire. You can still cancel.
stage_countdown_ms = 2000
# Start safe, reversible steps while you are still typing or talking, after this much quiet
# and at least this many words.
speculate_debounce_ms = 250
speculate_min_words = 3
# Brain passes per command (an app opening needs a second look at the screen).
max_passes = 3
# How long the target ring shows before the action fires.
intent_dwell_ms = 120
"#;

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("cannot read {path}: {source}")]
    Read { path: PathBuf, source: std::io::Error },
    #[error("cannot write default config to {path}: {source}")]
    Write { path: PathBuf, source: std::io::Error },
    #[error("config is not valid: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("{0}")]
    Invalid(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BrainKind {
    ClaudeCli,
    OpenaiCompatible,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BrainSection {
    pub kind: BrainKind,
    pub model: String,
    pub base_url: Option<String>,
    pub api_key_env: Option<String>,
}

impl Default for BrainSection {
    fn default() -> Self {
        Self { kind: BrainKind::ClaudeCli, model: "haiku".into(), base_url: None, api_key_env: None }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct InputSection {
    pub hotkey: String,
}

impl Default for InputSection {
    fn default() -> Self {
        Self { hotkey: DEFAULT_HOTKEY.into() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VoiceMode {
    Off,
    PushToTalk,
    AlwaysListening,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VoiceSection {
    pub mode: VoiceMode,
    pub python: String,
    pub model: String,
}

impl Default for VoiceSection {
    fn default() -> Self {
        Self { mode: VoiceMode::Off, python: "python3".into(), model: "mlx-community/Qwen3-ASR-0.6B-bf16".into() }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PolicySection {
    pub stage_countdown_ms: u64,
    pub speculate_debounce_ms: u64,
    pub speculate_min_words: usize,
    pub max_passes: usize,
    pub intent_dwell_ms: u64,
}

impl Default for PolicySection {
    fn default() -> Self {
        let d = osd_core::Config::default();
        Self {
            stage_countdown_ms: d.stage_countdown.as_millis() as u64,
            speculate_debounce_ms: d.spec_debounce.as_millis() as u64,
            speculate_min_words: d.spec_min_words,
            max_passes: d.max_passes,
            intent_dwell_ms: d.intent_dwell.as_millis() as u64,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub brain: BrainSection,
    pub input: InputSection,
    pub voice: VoiceSection,
    pub policy: PolicySection,
}

impl Config {
    pub fn parse(text: &str) -> Result<Self, ConfigError> {
        let cfg: Config = toml::from_str(text)?;
        cfg.validate()?;
        Ok(cfg)
    }

    fn validate(&self) -> Result<(), ConfigError> {
        let bad = |m: &str| Err(ConfigError::Invalid(m.to_owned()));
        if self.brain.model.trim().is_empty() {
            return bad("brain.model is empty");
        }
        if self.brain.kind == BrainKind::OpenaiCompatible && self.brain.base_url.as_deref().is_none_or(|u| u.trim().is_empty()) {
            return bad("brain.kind = \"openai-compatible\" needs brain.base_url");
        }
        if self.policy.max_passes == 0 {
            return bad("policy.max_passes must be at least 1");
        }
        if self.voice.mode != VoiceMode::Off && (self.voice.python.trim().is_empty() || self.voice.model.trim().is_empty()) {
            return bad("voice.python and voice.model must not be empty when voice is on");
        }
        if let Err(e) = self.input.hotkey.parse::<global_hotkey::hotkey::HotKey>() {
            return Err(ConfigError::Invalid(format!("input.hotkey \"{}\": {e}", self.input.hotkey)));
        }
        Ok(())
    }

    /// Where the file lives: `$XDG_CONFIG_HOME/openskydive/config.toml`, else `~/.config/...`.
    pub fn default_path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(base.join("openskydive").join("config.toml"))
    }

    /// Read the file. When it is missing, write the commented default there and use it.
    pub fn load_or_create(path: &Path) -> Result<Self, ConfigError> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir).map_err(|source| ConfigError::Write { path: path.to_owned(), source })?;
                }
                std::fs::write(path, DEFAULT_CONFIG).map_err(|source| ConfigError::Write { path: path.to_owned(), source })?;
                Self::parse(DEFAULT_CONFIG)
            }
            Err(source) => Err(ConfigError::Read { path: path.to_owned(), source }),
        }
    }

    pub fn controller(&self) -> osd_core::Config {
        let p = &self.policy;
        osd_core::Config {
            spec_debounce: Duration::from_millis(p.speculate_debounce_ms),
            spec_min_words: p.speculate_min_words,
            stage_countdown: Duration::from_millis(p.stage_countdown_ms),
            max_passes: p.max_passes,
            intent_dwell: Duration::from_millis(p.intent_dwell_ms),
            ..osd_core::Config::default()
        }
    }

    pub fn claude_cli(&self) -> ClaudeCliConfig {
        ClaudeCliConfig { model: self.brain.model.clone(), ..ClaudeCliConfig::default() }
    }

    /// Settings for the OpenAI-compatible brain. `env` looks up an environment variable; the key
    /// is read from there and nowhere else.
    pub fn openai(&self, env: impl Fn(&str) -> Option<String>) -> Result<BrainConfig, ConfigError> {
        let base = self.brain.base_url.as_deref().ok_or_else(|| ConfigError::Invalid("brain.base_url is not set".into()))?;
        let auth = match self.brain.api_key_env.as_deref().filter(|n| !n.is_empty()) {
            None => Auth::None,
            Some(name) => match env(name).filter(|k| !k.is_empty()) {
                Some(key) => Auth::Bearer(key),
                None => return Err(ConfigError::Invalid(format!("environment variable {name} (brain.api_key_env) is not set"))),
            },
        };
        Ok(BrainConfig { url: format!("{}/chat/completions", base.trim_end_matches('/')), auth, model: self.brain.model.clone() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_written_default_parses_and_equals_the_built_in_defaults() {
        assert_eq!(Config::parse(DEFAULT_CONFIG).unwrap(), Config::default());
    }

    #[test]
    fn empty_file_is_all_defaults() {
        let c = Config::parse("").unwrap();
        assert_eq!(c.brain.kind, BrainKind::ClaudeCli);
        assert_eq!(c.input.hotkey, DEFAULT_HOTKEY);
        assert_eq!(c.controller().stage_countdown, Duration::from_millis(2000));
    }

    #[test]
    fn partial_file_overrides_only_what_it_names() {
        let c = Config::parse("[policy]\nstage_countdown_ms = 5000\n[input]\nhotkey = \"cmd+shift+k\"").unwrap();
        assert_eq!(c.controller().stage_countdown, Duration::from_secs(5));
        assert_eq!(c.controller().max_passes, 3);
        assert_eq!(c.input.hotkey, "cmd+shift+k");
    }

    #[test]
    fn voice_is_off_by_default_and_the_mode_names_parse() {
        assert_eq!(Config::parse("").unwrap().voice.mode, VoiceMode::Off);
        assert_eq!(Config::parse("[voice]\nmode = \"push-to-talk\"").unwrap().voice.mode, VoiceMode::PushToTalk);
        assert_eq!(Config::parse("[voice]\nmode = \"always-listening\"").unwrap().voice.mode, VoiceMode::AlwaysListening);
        assert!(Config::parse("[voice]\nmode = \"shouting\"").is_err());
        assert!(Config::parse("[voice]\nmode = \"push-to-talk\"\nmodel = \"\"").is_err());
    }

    #[test]
    fn openai_needs_a_base_url() {
        let e = Config::parse("[brain]\nkind = \"openai-compatible\"\nmodel = \"gpt\"").unwrap_err();
        assert!(e.to_string().contains("base_url"), "{e}");
    }

    #[test]
    fn typos_and_bad_values_are_rejected() {
        assert!(Config::parse("[brian]\nkind = \"claude-cli\"").is_err());
        assert!(Config::parse("[brain]\nkind = \"gemini\"").is_err());
        assert!(Config::parse("[input]\nhotkey = \"not a hotkey\"").is_err());
        assert!(Config::parse("[policy]\nmax_passes = 0").is_err());
    }

    #[test]
    fn a_key_field_is_not_accepted() {
        // keys come from the environment only
        assert!(Config::parse("[brain]\napi_key = \"sk-123\"").is_err());
    }

    #[test]
    fn openai_key_comes_from_the_named_variable_only() {
        let c =
            Config::parse("[brain]\nkind = \"openai-compatible\"\nmodel = \"m\"\nbase_url = \"http://x/v1/\"\napi_key_env = \"MY_KEY\"")
                .unwrap();
        let ok = c.openai(|n| (n == "MY_KEY").then(|| "sk-test".to_owned())).unwrap();
        assert_eq!(ok.url, "http://x/v1/chat/completions");
        assert_eq!(ok.auth, Auth::Bearer("sk-test".into()));
        let err = c.openai(|_| None).unwrap_err().to_string();
        assert!(err.contains("MY_KEY"), "{err}");
    }

    #[test]
    fn missing_file_gets_the_commented_default() {
        let dir = std::env::temp_dir().join(format!("osd-app-cfg-{}", std::process::id()));
        let path = dir.join("nested").join("config.toml");
        let c = Config::load_or_create(&path).unwrap();
        assert_eq!(c, Config::default());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), DEFAULT_CONFIG);
        // a second load reads the file back
        assert_eq!(Config::load_or_create(&path).unwrap(), c);
        let _ = std::fs::remove_dir_all(&dir); // best effort cleanup of our own temp dir
    }
}
