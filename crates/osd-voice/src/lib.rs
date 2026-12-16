//! The voice lane: microphone to transcripts, with the speech-to-text engine pluggable.
//!
//! ```text
//! mic (cpal, any rate) -> mono 16 kHz -> ring buffer -> Lane thread
//!                                                         |  VAD or push-to-talk gate (Segmenter)
//!                                                         v
//!                                  partial every ~300 ms, final when speech ends
//!                                                         v
//!                              worker thread: SpeechToText::transcribe -> Transcript
//! ```
//!
//! - [`vad`]: a pure-Rust energy plus spectral voice activity detector. No model file.
//! - [`segment`]: turns frames into utterances and decides when to ask for a partial or a final.
//! - [`stt`]: the [`SpeechToText`] trait and the [`SubprocessStt`] adapter for an engine process.
//! - [`lane`]: the threads, and [`Voice`], the handle the app reads transcripts from.
//! - [`capture`] (feature `mic`): the microphone.
//! - [`wav`]: read a 16-bit WAV, so tests and demos use the same path the microphone does.

pub mod lane;
pub mod resample;
pub mod segment;
pub mod stt;
pub mod vad;
pub mod wav;

#[cfg(feature = "mic")]
pub mod capture;

pub use lane::{Lane, LaneConfig, LaneInput, Transcript, Voice, VoiceHandle};
pub use segment::{Gate, SegmentConfig};
pub use stt::{MLX_ENGINE_SCRIPT, SpeechToText, SttError, SubprocessStt, find_hf_snapshot};

/// Every stage works on 16 kHz mono, the rate speech models expect.
pub const SAMPLE_RATE: u32 = 16_000;
