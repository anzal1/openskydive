//! Voice activity detection with no model file.
//!
//! Silero VAD is the usual pick, but the only copy on this machine is a ggml build for
//! whisper.cpp, which no Rust runtime here can load, and the rule is to download nothing. So this
//! is the classic two-feature detector, which is enough to find the edges of a spoken command:
//!
//! 1. **Energy over an adaptive noise floor.** The floor follows the quietest recent frames, so a
//!    fan or a quiet room does not trigger it and a loud room does not blind it.
//! 2. **Spectral shape.** Speech keeps most of its energy between 300 and 3400 Hz and is far from
//!    flat there (harmonics). Steady noise, clicks and hiss are rejected on these two numbers.
//!
//! A frame is 20 ms (320 samples). Hysteresis lives in the segmenter, not here.

use crate::SAMPLE_RATE;

pub const FRAME: usize = (SAMPLE_RATE as usize) / 50;
const FFT: usize = 512;
const BIN_HZ: f32 = SAMPLE_RATE as f32 / FFT as f32;

#[derive(Debug, Clone, Copy)]
pub struct VadConfig {
    /// A frame must be this far above the noise floor, in dB.
    pub margin_db: f32,
    /// And at least this loud in absolute terms, in dBFS. Keeps digital silence quiet.
    pub min_db: f32,
    /// Share of energy that must sit in 300 to 3400 Hz.
    pub min_band_ratio: f32,
    /// Spectral flatness in that band must stay under this. A tone is near 0 and a voiced vowel
    /// 0.1 to 0.3; white noise is about 0.56 on a single frame's periodogram (not 1), so the line
    /// sits between the two.
    pub max_flatness: f32,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self { margin_db: 9.0, min_db: -52.0, min_band_ratio: 0.45, max_flatness: 0.42 }
    }
}

/// What one frame looked like. Public so the numbers can be logged when tuning.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameStats {
    pub db: f32,
    pub floor_db: f32,
    pub band_ratio: f32,
    pub flatness: f32,
    pub speech: bool,
}

pub struct Vad {
    cfg: VadConfig,
    floor_db: f32,
    window: [f32; FRAME],
}

impl Default for Vad {
    fn default() -> Self {
        Self::new(VadConfig::default())
    }
}

impl Vad {
    pub fn new(cfg: VadConfig) -> Self {
        let mut window = [0.0; FRAME];
        for (i, w) in window.iter_mut().enumerate() {
            *w = 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (FRAME as f32 - 1.0)).cos();
        }
        Self { cfg, floor_db: -60.0, window }
    }

    /// Classify one 20 ms frame of 16 kHz mono samples in [-1, 1].
    pub fn process(&mut self, frame: &[f32]) -> FrameStats {
        debug_assert_eq!(frame.len(), FRAME);
        let mean_sq = frame.iter().map(|s| s * s).sum::<f32>() / FRAME as f32;
        let db = 10.0 * (mean_sq + 1e-10).log10();

        let mut re = [0.0f32; FFT];
        let mut im = [0.0f32; FFT];
        for i in 0..FRAME {
            re[i] = frame[i] * self.window[i];
        }
        fft(&mut re, &mut im);
        let (mut total, mut band, mut log_sum, mut bins) = (0.0f32, 0.0f32, 0.0f32, 0u32);
        for k in 1..FFT / 2 {
            let p = re[k] * re[k] + im[k] * im[k];
            total += p;
            let hz = k as f32 * BIN_HZ;
            if (300.0..=3400.0).contains(&hz) {
                band += p;
                log_sum += (p + 1e-12).ln();
                bins += 1;
            }
        }
        let band_ratio = if total > 1e-9 { band / total } else { 0.0 };
        // Flatness: geometric mean over arithmetic mean of the band's power.
        let flatness = if band > 1e-9 && bins > 0 { ((log_sum / bins as f32).exp() / (band / bins as f32)).min(1.0) } else { 1.0 };

        let loud = db > self.floor_db + self.cfg.margin_db && db > self.cfg.min_db;
        let speech = loud && band_ratio >= self.cfg.min_band_ratio && flatness <= self.cfg.max_flatness;

        // The floor drops at once to a quieter frame and creeps up on steady non-speech, so a
        // noisy room raises it in a couple of seconds, and speech never drags it up.
        if !speech {
            if db < self.floor_db {
                self.floor_db = 0.7 * self.floor_db + 0.3 * db;
            } else {
                self.floor_db += 0.02 * (db - self.floor_db);
            }
        }
        FrameStats { db, floor_db: self.floor_db, band_ratio, flatness, speech }
    }
}

/// In-place radix-2 FFT. `re` and `im` must have the same power-of-two length.
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * std::f32::consts::PI / len as f32;
        let (wr, wi) = (ang.cos(), ang.sin());
        for start in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0f32, 0.0f32);
            for k in 0..len / 2 {
                let (a, b) = (start + k, start + k + len / 2);
                let (tr, ti) = (re[b] * cr - im[b] * ci, re[b] * ci + im[b] * cr);
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let next = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = next;
            }
        }
        len <<= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone_frames(freqs: &[f32], amp: f32, frames: usize) -> Vec<Vec<f32>> {
        (0..frames)
            .map(|f| {
                (0..FRAME)
                    .map(|i| {
                        let t = (f * FRAME + i) as f32 / SAMPLE_RATE as f32;
                        freqs.iter().map(|hz| amp * (2.0 * std::f32::consts::PI * hz * t).sin()).sum::<f32>() / freqs.len() as f32
                    })
                    .collect()
            })
            .collect()
    }

    fn noise_frames(amp: f32, frames: usize) -> Vec<Vec<f32>> {
        let mut x = 12345u32;
        (0..frames)
            .map(|_| {
                (0..FRAME)
                    .map(|_| {
                        x = x.wrapping_mul(1664525).wrapping_add(1013904223);
                        amp * ((x >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0)
                    })
                    .collect()
            })
            .collect()
    }

    fn speech_count(vad: &mut Vad, frames: &[Vec<f32>]) -> usize {
        frames.iter().filter(|f| vad.process(f).speech).count()
    }

    #[test]
    fn fft_finds_a_pure_tone_in_the_right_bin() {
        let mut re: Vec<f32> = (0..FFT).map(|i| (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / SAMPLE_RATE as f32).sin()).collect();
        let mut im = vec![0.0; FFT];
        fft(&mut re, &mut im);
        let peak = (1..FFT / 2).max_by(|&a, &b| (re[a].hypot(im[a])).total_cmp(&re[b].hypot(im[b]))).unwrap();
        assert_eq!(peak, (1000.0 / BIN_HZ).round() as usize);
    }

    #[test]
    fn digital_silence_is_not_speech() {
        let mut vad = Vad::default();
        assert_eq!(speech_count(&mut vad, &vec![vec![0.0; FRAME]; 50]), 0);
    }

    #[test]
    fn a_harmonic_voice_like_tone_is_speech() {
        let mut vad = Vad::default();
        assert_eq!(speech_count(&mut vad, &noise_frames(0.003, 30)), 0, "quiet room first");
        let voiced = tone_frames(&[140.0, 280.0, 420.0, 560.0, 700.0, 840.0, 980.0, 1120.0], 0.3, 30);
        assert!(speech_count(&mut vad, &voiced) >= 28);
    }

    #[test]
    fn steady_noise_is_rejected_even_when_loud() {
        let mut vad = Vad::default();
        let hiss = noise_frames(0.2, 150);
        assert!(speech_count(&mut vad, &hiss) <= 3, "white noise has no voice shape");
    }

    #[test]
    fn low_rumble_is_rejected_by_the_band_ratio() {
        let mut vad = Vad::default();
        assert_eq!(speech_count(&mut vad, &tone_frames(&[60.0], 0.5, 30)), 0);
    }

    #[test]
    fn the_noise_floor_rises_in_a_noisy_room_then_speech_still_stands_out() {
        let mut vad = Vad::default();
        speech_count(&mut vad, &noise_frames(0.05, 200));
        let voiced = tone_frames(&[150.0, 300.0, 450.0, 600.0, 750.0, 900.0], 0.8, 20);
        assert!(speech_count(&mut vad, &voiced) >= 18);
    }
}
