//! Starts the voice lane from the config and plugs it into the app.
//!
//! - [`LaneVoice`] adapts the lane's [`osd_voice::Voice`] to the [`VoiceInput`] seam, so
//!   [`pump`](crate::input::pump) feeds it to the app like any other source.
//! - [`start`] loads the speech engine and opens the microphone on a background thread (the model
//!   takes a couple of seconds to load, and the island must not wait for it) and hands back a
//!   [`VoiceSlot`] the hotkey can use at once. A key press before the engine is ready is ignored
//!   and says so.

use crate::config::{VoiceMode, VoiceSection};
use crate::input::{AppCommand, Speech, VoiceInput, pump};
use osd_voice::{Gate, Lane, LaneConfig, SubprocessStt, Transcript, Voice, VoiceHandle, find_hf_snapshot};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;

/// A lane's transcripts as the app's [`VoiceInput`].
pub struct LaneVoice(pub Voice);

impl VoiceInput for LaneVoice {
    async fn next(&mut self) -> Option<Speech> {
        let Transcript { text, is_final, .. } = self.0.next().await?;
        Some(if is_final { Speech::Final(text) } else { Speech::Partial(text) })
    }
}

/// The push-to-talk controls, once the lane is up.
#[derive(Clone, Default)]
pub struct VoiceSlot(Arc<OnceLock<VoiceHandle>>);

impl VoiceSlot {
    /// The key went down or up. `false` when the lane is not ready yet.
    pub fn ptt(&self, down: bool) -> bool {
        match self.0.get() {
            Some(h) => {
                h.ptt(down);
                true
            }
            None => false,
        }
    }
}

/// Resolve `voice.model`: an existing folder, or a Hugging Face repo already in the cache.
fn model_dir(model: &str) -> Result<PathBuf, String> {
    let as_path = PathBuf::from(model);
    if as_path.is_dir() {
        return Ok(as_path);
    }
    find_hf_snapshot(model)
        .ok_or_else(|| format!("voice.model \"{model}\" is not a folder and not in the local Hugging Face cache (nothing is downloaded)"))
}

/// Start the voice lane in the background. Errors are printed, never fatal: the typed bar still works.
pub fn start(cfg: &VoiceSection, to_app: UnboundedSender<AppCommand>) -> VoiceSlot {
    let slot = VoiceSlot::default();
    let gate = match cfg.mode {
        VoiceMode::Off => return slot,
        VoiceMode::PushToTalk => Gate::PushToTalk,
        VoiceMode::AlwaysListening => Gate::Vad,
    };
    let (cfg, out) = (cfg.clone(), slot.clone());
    let spawned = std::thread::Builder::new().name("osd-voice-start".into()).spawn(move || {
        let model = match model_dir(&cfg.model) {
            Ok(m) => m,
            Err(e) => return eprintln!("osd-app: voice off: {e}"),
        };
        let stt = match SubprocessStt::mlx(std::path::Path::new(&cfg.python), &model, Duration::from_secs(180)) {
            Ok(s) => s,
            Err(e) => return eprintln!("osd-app: voice off: {e} (is mlx-audio installed for \"{}\"?)", cfg.python),
        };
        let (input, voice) = Lane::spawn(stt, LaneConfig { gate, ..LaneConfig::default() });
        #[cfg(feature = "mic")]
        let _capture = match osd_voice::capture::Capture::start(input.clone()) {
            Ok(c) => c,
            Err(e) => return eprintln!("osd-app: voice off: {e}"),
        };
        #[cfg(not(feature = "mic"))]
        {
            let _ = &input;
            return eprintln!("osd-app: voice off: this build has no microphone support (rebuild with --features mic)");
        }
        #[cfg(feature = "mic")]
        {
            let _ = out.0.set(input);
            eprintln!("osd-app: voice ready ({gate:?}, mic \"{}\" at {} Hz)", _capture.device, _capture.input_rate);
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("voice runtime");
            // Held until the lane closes, which keeps the microphone open.
            rt.block_on(pump(LaneVoice(voice), move |s| {
                let _ = to_app.send(AppCommand::Heard(s));
            }));
        }
    });
    if let Err(e) = spawned {
        eprintln!("osd-app: voice off: {e}");
    }
    slot
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_model_is_a_clear_error_and_never_a_download() {
        let e = model_dir("nobody/not-a-model-xyz").unwrap_err();
        assert!(e.contains("nothing is downloaded"), "{e}");
    }

    #[test]
    fn a_slot_that_is_not_ready_says_so() {
        assert!(!VoiceSlot::default().ptt(true));
    }

    #[tokio::test]
    async fn lane_transcripts_become_app_speech() {
        let (input, voice) = Lane::spawn(
            {
                struct Fixed;
                impl osd_voice::SpeechToText for Fixed {
                    fn transcribe(&mut self, _: &[i16]) -> Result<String, osd_voice::SttError> {
                        Ok("open notes".into())
                    }
                }
                Fixed
            },
            LaneConfig::default(),
        );
        input.ptt(true);
        input.push(&vec![0.05; 16_000]);
        input.ptt(false);
        drop(input);
        let mut got = Vec::new();
        pump(LaneVoice(voice), |s| got.push(s)).await;
        assert_eq!(got.last(), Some(&Speech::Final("open notes".into())));
        assert!(got.iter().all(|s| matches!(s, Speech::Partial(t) | Speech::Final(t) if t == "open notes")));
    }
}
