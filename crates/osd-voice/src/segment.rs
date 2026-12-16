//! Turns a stream of 16 kHz samples into utterances, and says when to ask the speech-to-text
//! engine for a partial or a final. Pure and synchronous, so it is tested without threads or time.
//!
//! Two gates decide where an utterance starts and ends:
//! - [`Gate::Vad`]: the voice activity detector. Speech starts after a short run of voiced frames
//!   and ends after a hangover of silence. A little audio from before the onset is kept so the
//!   first syllable is not clipped.
//! - [`Gate::PushToTalk`]: the held hotkey. The key is the boundary; the detector is not consulted.

use crate::SAMPLE_RATE;
use crate::vad::{FRAME, Vad};
use std::collections::VecDeque;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    Vad,
    PushToTalk,
}

#[derive(Debug, Clone, Copy)]
pub struct SegmentConfig {
    /// Ask for a partial this often while speech continues.
    pub partial_interval_ms: u32,
    /// Voiced run needed before an utterance starts.
    pub onset_ms: u32,
    /// Silence that ends an utterance (VAD gate).
    pub hangover_ms: u32,
    /// Audio kept from before the onset, or before the key went down.
    pub preroll_ms: u32,
    /// Shorter than this much speech is a click or a cough: dropped.
    pub min_speech_ms: u32,
    /// An utterance this long is cut and sent.
    pub max_utterance_ms: u32,
}

impl Default for SegmentConfig {
    fn default() -> Self {
        Self { partial_interval_ms: 300, onset_ms: 60, hangover_ms: 450, preroll_ms: 300, min_speech_ms: 200, max_utterance_ms: 30_000 }
    }
}

/// Work for the speech-to-text engine. `audio` is the whole utterance so far.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    Partial { utterance: u64, audio: Vec<f32> },
    Final { utterance: u64, audio: Vec<f32> },
}

fn frames(ms: u32) -> usize {
    (ms as usize * SAMPLE_RATE as usize / 1000).div_ceil(FRAME)
}

struct Utterance {
    id: u64,
    audio: Vec<f32>,
    voiced_frames: usize,
    /// Samples heard since the utterance began, not counting the pre-roll.
    live: usize,
    silent_run: usize,
    since_partial: usize,
    partials_sent: usize,
}

pub struct Segmenter {
    cfg: SegmentConfig,
    gate: Gate,
    vad: Vad,
    carry: Vec<f32>,
    preroll: VecDeque<Vec<f32>>,
    onset_run: usize,
    current: Option<Utterance>,
    next_id: u64,
}

impl Segmenter {
    pub fn new(gate: Gate, cfg: SegmentConfig) -> Self {
        Self { cfg, gate, vad: Vad::default(), carry: Vec::new(), preroll: VecDeque::new(), onset_run: 0, current: None, next_id: 1 }
    }

    pub fn gate(&self) -> Gate {
        self.gate
    }

    /// Switch gate. An utterance in progress is sent first, so nothing is lost.
    pub fn set_gate(&mut self, gate: Gate) -> Vec<Request> {
        let out = self.finish();
        self.gate = gate;
        self.onset_run = 0;
        out
    }

    /// Feed samples of any length. Complete 20 ms frames are processed; the rest waits.
    pub fn push(&mut self, samples: &[f32]) -> Vec<Request> {
        self.carry.extend_from_slice(samples);
        let mut out = Vec::new();
        let mut at = 0;
        while self.carry.len() - at >= FRAME {
            let frame = self.carry[at..at + FRAME].to_vec();
            at += FRAME;
            self.frame(frame, &mut out);
        }
        self.carry.drain(..at);
        out
    }

    /// The push-to-talk key went down (`true`) or up (`false`). Ignored under the VAD gate.
    pub fn ptt(&mut self, down: bool) -> Vec<Request> {
        if self.gate != Gate::PushToTalk {
            return Vec::new();
        }
        if down {
            if self.current.is_none() {
                self.start(false);
            }
            Vec::new()
        } else {
            self.finish()
        }
    }

    /// The audio source closed: send what is in flight.
    pub fn flush(&mut self) -> Vec<Request> {
        self.finish()
    }

    fn start(&mut self, vad_started: bool) {
        let mut audio = Vec::new();
        // Under the VAD gate the preroll already holds the onset frames. Under push-to-talk it
        // holds the last moments before the key, which is when people have often begun speaking.
        let keep = if vad_started { self.preroll.len() } else { frames(self.cfg.preroll_ms).min(self.preroll.len()) };
        for f in self.preroll.iter().skip(self.preroll.len() - keep) {
            audio.extend_from_slice(f);
        }
        let voiced = if vad_started { self.onset_run } else { 0 };
        self.current =
            Some(Utterance { id: self.next_id, audio, voiced_frames: voiced, live: 0, silent_run: 0, since_partial: 0, partials_sent: 0 });
        self.next_id += 1;
        self.onset_run = 0;
    }

    fn frame(&mut self, frame: Vec<f32>, out: &mut Vec<Request>) {
        match self.gate {
            Gate::Vad => self.frame_vad(frame, out),
            Gate::PushToTalk => self.frame_ptt(frame, out),
        }
    }

    fn remember(&mut self, frame: &[f32]) {
        self.preroll.push_back(frame.to_vec());
        let cap = frames(self.cfg.preroll_ms + self.cfg.onset_ms);
        while self.preroll.len() > cap {
            self.preroll.pop_front();
        }
    }

    fn frame_vad(&mut self, frame: Vec<f32>, out: &mut Vec<Request>) {
        let voiced = self.vad.process(&frame).speech;
        if self.current.is_none() {
            self.remember(&frame);
            self.onset_run = if voiced { self.onset_run + 1 } else { 0 };
            if self.onset_run >= frames(self.cfg.onset_ms) {
                self.start(true);
            }
            return;
        }
        let hang = frames(self.cfg.hangover_ms);
        let u = self.current.as_mut().expect("checked above");
        u.audio.extend_from_slice(&frame);
        u.since_partial += 1;
        if voiced {
            u.voiced_frames += 1;
            u.silent_run = 0;
        } else {
            u.silent_run += 1;
        }
        let too_long = u.audio.len() >= self.cfg.max_utterance_ms as usize * SAMPLE_RATE as usize / 1000;
        if u.silent_run >= hang || too_long {
            // Keep a short tail of the silence so the last word is not cut mid-breath.
            let tail = u.silent_run.saturating_sub(frames(150));
            let keep = u.audio.len().saturating_sub(tail * FRAME);
            u.audio.truncate(keep);
            out.extend(self.finish());
            self.preroll.clear();
        } else if u.since_partial >= frames(self.cfg.partial_interval_ms) && u.silent_run < frames(150) {
            // Not while the speaker has gone quiet: nothing new to hear, and the engine's time is
            // better spent on the final.
            u.since_partial = 0;
            u.partials_sent += 1;
            out.push(Request::Partial { utterance: u.id, audio: u.audio.clone() });
        }
    }

    fn frame_ptt(&mut self, frame: Vec<f32>, out: &mut Vec<Request>) {
        let Some(u) = self.current.as_mut() else {
            self.remember(&frame);
            return;
        };
        u.audio.extend_from_slice(&frame);
        u.live += frame.len();
        u.since_partial += 1;
        if u.audio.len() >= self.cfg.max_utterance_ms as usize * SAMPLE_RATE as usize / 1000 {
            out.extend(self.finish());
        } else if u.since_partial >= frames(self.cfg.partial_interval_ms) {
            u.since_partial = 0;
            u.partials_sent += 1;
            out.push(Request::Partial { utterance: u.id, audio: u.audio.clone() });
        }
    }

    /// Close the current utterance. It is sent if it was long enough, or if the app already saw
    /// partials for it (so the island always gets a final to close on).
    fn finish(&mut self) -> Vec<Request> {
        let Some(mut u) = self.current.take() else { return Vec::new() };
        // Push-to-talk keeps the carry: the partial frame left over belongs to this utterance.
        if self.gate == Gate::PushToTalk {
            u.live += self.carry.len();
            u.audio.append(&mut self.carry);
        }
        let heard_ms = match self.gate {
            Gate::Vad => u.voiced_frames * FRAME * 1000 / SAMPLE_RATE as usize,
            Gate::PushToTalk => u.live * 1000 / SAMPLE_RATE as usize,
        };
        if heard_ms >= self.cfg.min_speech_ms as usize || u.partials_sent > 0 {
            vec![Request::Final { utterance: u.id, audio: u.audio }]
        } else {
            Vec::new()
        }
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use crate::SAMPLE_RATE;

    /// A voiced stand-in for speech: eight harmonics of 140 Hz, with a slow wobble in volume.
    pub fn voiced(ms: usize) -> Vec<f32> {
        (0..ms * SAMPLE_RATE as usize / 1000)
            .map(|i| {
                let t = i as f32 / SAMPLE_RATE as f32;
                let wobble = 0.7 + 0.3 * (2.0 * std::f32::consts::PI * 3.0 * t).sin();
                (1..=8).map(|h| 0.05 * wobble * (2.0 * std::f32::consts::PI * 140.0 * h as f32 * t).sin()).sum()
            })
            .collect()
    }

    pub fn silence(ms: usize) -> Vec<f32> {
        vec![0.0; ms * SAMPLE_RATE as usize / 1000]
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;

    fn run(seg: &mut Segmenter, audio: &[f32]) -> Vec<Request> {
        // Odd chunk sizes on purpose: frames must not depend on how the mic hands samples over.
        audio.chunks(777).flat_map(|c| seg.push(c)).collect()
    }

    #[test]
    fn speech_gives_partials_about_every_300_ms_then_one_final() {
        let mut seg = Segmenter::new(Gate::Vad, SegmentConfig::default());
        let mut audio = silence(400);
        audio.extend(voiced(1600));
        audio.extend(silence(1200));
        let reqs = run(&mut seg, &audio);
        let partials: Vec<_> = reqs.iter().filter(|r| matches!(r, Request::Partial { .. })).collect();
        let finals: Vec<_> = reqs.iter().filter(|r| matches!(r, Request::Final { .. })).collect();
        assert!((4..=6).contains(&partials.len()), "{} partials", partials.len());
        assert_eq!(finals.len(), 1);
        assert!(matches!(reqs.last(), Some(Request::Final { .. })), "the final comes last");
        // Each partial hears more than the one before it.
        let lens: Vec<usize> = partials.iter().map(|r| if let Request::Partial { audio, .. } = r { audio.len() } else { 0 }).collect();
        assert!(lens.windows(2).all(|w| w[1] > w[0]));
        // The final keeps the speech and only a short tail of the silence.
        let Request::Final { audio: fin, .. } = finals[0] else { unreachable!() };
        let ms = fin.len() * 1000 / SAMPLE_RATE as usize;
        assert!((1700..=2200).contains(&ms), "final holds {ms} ms");
    }

    #[test]
    fn a_blip_shorter_than_the_minimum_is_dropped() {
        let mut seg = Segmenter::new(Gate::Vad, SegmentConfig::default());
        let mut audio = silence(300);
        audio.extend(voiced(120));
        audio.extend(silence(1000));
        let r = run(&mut seg, &audio);
        assert!(
            r.is_empty(),
            "{:?}",
            r.iter()
                .map(|x| match x {
                    Request::Partial { audio, .. } | Request::Final { audio, .. } => audio.len(),
                })
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn two_utterances_get_two_ids() {
        let mut seg = Segmenter::new(Gate::Vad, SegmentConfig::default());
        let mut audio = silence(300);
        for _ in 0..2 {
            audio.extend(voiced(800));
            audio.extend(silence(900));
        }
        let ids: Vec<u64> = run(&mut seg, &audio)
            .iter()
            .filter_map(|r| if let Request::Final { utterance, .. } = r { Some(*utterance) } else { None })
            .collect();
        assert_eq!(ids, vec![1, 2]);
    }

    #[test]
    fn the_start_of_speech_is_not_clipped() {
        let mut seg = Segmenter::new(Gate::Vad, SegmentConfig::default());
        let mut audio = silence(500);
        audio.extend(voiced(600));
        audio.extend(silence(800));
        let reqs = run(&mut seg, &audio);
        let Some(Request::Final { audio: fin, .. }) = reqs.last() else { panic!("no final") };
        // 600 ms of voice plus preroll plus the tail: well over the voice alone.
        assert!(fin.len() * 1000 / SAMPLE_RATE as usize >= 750);
    }

    #[test]
    fn push_to_talk_is_bounded_by_the_key_not_the_detector() {
        let mut seg = Segmenter::new(Gate::PushToTalk, SegmentConfig::default());
        run(&mut seg, &silence(500));
        assert!(seg.ptt(true).is_empty());
        let mut reqs = run(&mut seg, &voiced(700));
        reqs.extend(run(&mut seg, &silence(1000))); // the VAD would have ended it: the key has not been released
        assert!(reqs.iter().all(|r| matches!(r, Request::Partial { .. })));
        assert!(reqs.len() >= 5, "partials keep coming while the key is held");
        let fin = seg.ptt(false);
        assert!(matches!(fin.as_slice(), [Request::Final { .. }]));
    }

    #[test]
    fn a_key_tap_is_dropped_but_a_real_hold_is_sent() {
        let mut seg = Segmenter::new(Gate::PushToTalk, SegmentConfig::default());
        run(&mut seg, &silence(500));
        seg.ptt(true);
        run(&mut seg, &silence(80));
        assert!(seg.ptt(false).is_empty(), "80 ms held is a tap, and the pre-roll does not count");
        seg.ptt(true);
        run(&mut seg, &voiced(400));
        assert!(matches!(seg.ptt(false).as_slice(), [Request::Final { .. }]));
    }

    #[test]
    fn the_vad_ignores_the_key_and_a_gate_switch_flushes() {
        let mut seg = Segmenter::new(Gate::Vad, SegmentConfig::default());
        assert!(seg.ptt(true).is_empty());
        run(&mut seg, &silence(300));
        run(&mut seg, &voiced(900));
        let flushed = seg.set_gate(Gate::PushToTalk);
        assert!(matches!(flushed.as_slice(), [Request::Final { .. }]));
        assert_eq!(seg.gate(), Gate::PushToTalk);
    }
}
