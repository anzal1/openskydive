//! The shape of a brain that listens. Realtime and omni models take audio directly and write
//! `think` and action lines as they go, interleaved. No adapter implements this yet.
//!
//! The controller keeps its own speech detection and reflexes either way; an audio brain adds
//! a second, richer ear, never the only one.

use crate::BrainError;
use std::future::Future;

/// PCM audio, mono, little-endian i16.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioFrame {
    pub sample_rate: u32,
    /// Milliseconds since the session began, monotonic.
    pub t_ms: u64,
    pub samples: Vec<i16>,
}

pub trait AudioSession: Send + 'static {
    /// Feed the next frame (10 to 20 ms). Never blocks on the model.
    fn push_audio(&mut self, frame: AudioFrame) -> impl Future<Output = Result<(), BrainError>> + Send;

    /// Next grammar line (`think ...`, `click #e1`, ...) as soon as the brain closes it.
    /// `None` when the session ends.
    fn next_line(&mut self) -> impl Future<Output = Option<Result<String, BrainError>>> + Send;

    /// The user spoke over the reply or took over: drop what is being produced.
    fn barge_in(&mut self) -> impl Future<Output = ()> + Send;
}
