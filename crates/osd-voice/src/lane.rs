//! The lane's threads. One thread segments audio and one runs the speech-to-text engine, so a slow
//! transcription never stalls the microphone and the audio callback never allocates or waits.
//!
//! Partials are best effort: when the engine is busy, an older partial is dropped for a newer one
//! of the same utterance. A final is never dropped.

use crate::segment::{Gate, Request, SegmentConfig, Segmenter};
use crate::stt::SpeechToText;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Instant;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

#[derive(Debug, Clone, Copy)]
pub struct LaneConfig {
    pub gate: Gate,
    pub segment: SegmentConfig,
}

impl Default for LaneConfig {
    fn default() -> Self {
        Self { gate: Gate::PushToTalk, segment: SegmentConfig::default() }
    }
}

/// One revision of what the user said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transcript {
    pub utterance: u64,
    pub text: String,
    pub is_final: bool,
    /// How long the engine took for this one.
    pub stt_ms: u64,
}

enum Msg {
    Audio(Vec<f32>),
    Ptt(bool),
    Gate(Gate),
}

/// Where audio and the push-to-talk key go in. Cheap to clone; safe to call from any thread.
#[derive(Clone)]
pub struct LaneInput {
    tx: Sender<Msg>,
}

impl LaneInput {
    /// 16 kHz mono samples in [-1, 1], any chunk size. `false` once the lane has shut down.
    pub fn push(&self, samples: &[f32]) -> bool {
        self.tx.send(Msg::Audio(samples.to_vec())).is_ok()
    }

    /// The push-to-talk key went down or up. Ignored while the gate is the VAD.
    pub fn ptt(&self, down: bool) {
        let _ = self.tx.send(Msg::Ptt(down));
    }

    pub fn set_gate(&self, gate: Gate) {
        let _ = self.tx.send(Msg::Gate(gate));
    }
}

/// What the key handler holds: it only ever needs the controls.
pub type VoiceHandle = LaneInput;

/// The transcripts coming out of a running lane.
pub struct Voice {
    rx: UnboundedReceiver<Transcript>,
}

impl Voice {
    pub async fn next(&mut self) -> Option<Transcript> {
        self.rx.recv().await
    }

    pub fn blocking_next(&mut self) -> Option<Transcript> {
        self.rx.blocking_recv()
    }
}

pub struct Lane;

struct Job {
    req: Request,
}

impl Lane {
    /// Start the segmenter and the engine thread. Drop every [`LaneInput`] (and the [`Voice`]'s own
    /// handle) to stop them; an utterance still in flight is finished first.
    pub fn spawn(stt: impl SpeechToText, cfg: LaneConfig) -> (LaneInput, Voice) {
        let (tx, rx) = mpsc::channel::<Msg>();
        let (job_tx, job_rx) = mpsc::channel::<Job>();
        let (out_tx, out_rx) = unbounded_channel::<Transcript>();

        std::thread::Builder::new()
            .name("osd-voice-segment".into())
            .spawn(move || segment_loop(rx, job_tx, cfg))
            .expect("spawn segment thread");
        std::thread::Builder::new().name("osd-voice-stt".into()).spawn(move || stt_loop(stt, job_rx, out_tx)).expect("spawn stt thread");

        (LaneInput { tx }, Voice { rx: out_rx })
    }
}

fn segment_loop(rx: Receiver<Msg>, jobs: Sender<Job>, cfg: LaneConfig) {
    let mut seg = Segmenter::new(cfg.gate, cfg.segment);
    let send = |reqs: Vec<Request>| reqs.into_iter().all(|req| jobs.send(Job { req }).is_ok());
    while let Ok(msg) = rx.recv() {
        let reqs = match msg {
            Msg::Audio(a) => seg.push(&a),
            Msg::Ptt(down) => seg.ptt(down),
            Msg::Gate(g) => seg.set_gate(g),
        };
        if !send(reqs) {
            return;
        }
    }
    send(seg.flush());
}

fn stt_loop(mut stt: impl SpeechToText, jobs: Receiver<Job>, out: UnboundedSender<Transcript>) {
    let mut last_partial: Option<(u64, String)> = None;
    while let Ok(first) = jobs.recv() {
        let mut pending = vec![first];
        pending.extend(jobs.try_iter());
        // Of the jobs waiting, a partial that a later job of the same utterance replaces is stale.
        let keep: Vec<Request> = pending
            .iter()
            .enumerate()
            .filter(|(i, j)| match &j.req {
                Request::Final { .. } => true,
                Request::Partial { utterance, .. } => !pending[i + 1..].iter().any(|later| utterance_of(&later.req) == *utterance),
            })
            .map(|(_, j)| j.req.clone())
            .collect();
        for req in keep {
            let (utterance, audio, is_final) = match req {
                Request::Partial { utterance, audio } => (utterance, audio, false),
                Request::Final { utterance, audio } => (utterance, audio, true),
            };
            let pcm: Vec<i16> = audio.iter().map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16).collect();
            let t0 = Instant::now();
            let text = match stt.transcribe(&pcm) {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("osd-voice: {}: {e}", stt.name());
                    String::new()
                }
            };
            let stt_ms = t0.elapsed().as_millis() as u64;
            if !is_final && (text.is_empty() || last_partial.as_ref().is_some_and(|(u, t)| *u == utterance && *t == text)) {
                continue;
            }
            if is_final && text.is_empty() {
                continue;
            }
            last_partial = if is_final { None } else { Some((utterance, text.clone())) };
            if out.send(Transcript { utterance, text, is_final, stt_ms }).is_err() {
                return;
            }
        }
    }
}

fn utterance_of(r: &Request) -> u64 {
    match r {
        Request::Partial { utterance, .. } | Request::Final { utterance, .. } => *utterance,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SAMPLE_RATE;
    use crate::segment::testing::{silence, voiced};
    use crate::stt::SttError;
    use std::time::Duration;

    /// "Transcribes" by reporting how many milliseconds of audio it was given.
    struct Counting(Duration);
    impl SpeechToText for Counting {
        fn transcribe(&mut self, pcm: &[i16]) -> Result<String, SttError> {
            std::thread::sleep(self.0);
            Ok(format!("{} ms", pcm.len() * 1000 / SAMPLE_RATE as usize))
        }
    }

    fn drain(mut voice: Voice) -> Vec<Transcript> {
        std::iter::from_fn(|| voice.blocking_next()).collect()
    }

    #[test]
    fn partials_then_one_final_through_the_same_path_the_mic_uses() {
        let (input, voice) = Lane::spawn(Counting(Duration::ZERO), LaneConfig { gate: Gate::Vad, ..LaneConfig::default() });
        let mut audio = silence(400);
        audio.extend(voiced(1500));
        audio.extend(silence(900));
        for chunk in audio.chunks(160) {
            assert!(input.push(chunk));
        }
        drop(input);
        let got = drain(voice);
        let finals = got.iter().filter(|t| t.is_final).count();
        assert_eq!(finals, 1);
        assert!(got.len() >= 4, "partials arrived: {got:?}");
        assert!(got.last().unwrap().is_final);
        assert!(got.iter().all(|t| t.utterance == 1));
    }

    #[test]
    fn a_busy_engine_drops_stale_partials_but_never_the_final() {
        let (input, voice) = Lane::spawn(Counting(Duration::from_millis(120)), LaneConfig { gate: Gate::Vad, ..LaneConfig::default() });
        let mut audio = silence(400);
        audio.extend(voiced(3000));
        audio.extend(silence(900));
        input.push(&audio); // all at once: far faster than real time, so partials pile up
        drop(input);
        let got = drain(voice);
        assert_eq!(got.iter().filter(|t| t.is_final).count(), 1, "{got:?}");
        assert!(got.last().unwrap().is_final);
        assert!(got.len() < 10, "stale partials were skipped, got {}", got.len());
    }

    #[test]
    fn push_to_talk_final_comes_when_the_key_is_released() {
        let (input, mut voice) = Lane::spawn(Counting(Duration::ZERO), LaneConfig::default());
        input.push(&silence(300));
        input.ptt(true);
        input.push(&voiced(900));
        let first = voice.blocking_next().unwrap();
        assert!(!first.is_final);
        input.ptt(false);
        drop(input);
        let rest = drain(voice);
        assert!(rest.last().unwrap().is_final);
    }

    #[test]
    fn an_engine_error_is_survived() {
        /// Fails on anything under 1.25 s, so the first utterance errors and the second does not.
        struct ShortFails;
        impl SpeechToText for ShortFails {
            fn transcribe(&mut self, pcm: &[i16]) -> Result<String, SttError> {
                if pcm.len() < 20_000 { Err(SttError::Closed) } else { Ok("ok".into()) }
            }
        }
        let (input, voice) = Lane::spawn(ShortFails, LaneConfig { gate: Gate::Vad, ..LaneConfig::default() });
        let mut audio = silence(300);
        audio.extend(voiced(700));
        audio.extend(silence(900));
        audio.extend(voiced(2000));
        audio.extend(silence(900));
        input.push(&audio);
        drop(input);
        let got = drain(voice);
        assert!(got.iter().all(|t| t.text == "ok"));
        assert!(got.iter().any(|t| t.is_final && t.utterance == 2), "{got:?}");
        assert!(!got.iter().any(|t| t.is_final && t.utterance == 1), "the failed one yields nothing");
    }
}
