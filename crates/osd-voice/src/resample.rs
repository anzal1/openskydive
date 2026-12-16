//! Streaming resampler to 16 kHz mono: a windowed-sinc low-pass, so 44.1 and 48 kHz microphones
//! do not alias into the speech band.

use crate::SAMPLE_RATE;

pub struct Resampler {
    /// Input samples advanced per output sample.
    step: f64,
    cutoff: f64,
    half: usize,
    hist: Vec<f32>,
    /// Position of the next output sample, in `hist` coordinates.
    pos: f64,
    passthrough: bool,
}

impl Resampler {
    pub fn new(input_rate: u32) -> Self {
        let step = input_rate as f64 / SAMPLE_RATE as f64;
        let half = 12;
        Self { step, cutoff: (1.0 / step).min(1.0) * 0.92, half, hist: Vec::new(), pos: 0.0, passthrough: input_rate == SAMPLE_RATE }
    }

    /// Feed mono samples at the input rate; get the 16 kHz samples that are ready.
    pub fn process(&mut self, input: &[f32]) -> Vec<f32> {
        if self.passthrough {
            return input.to_vec();
        }
        self.hist.extend_from_slice(input);
        let reach = self.half as f64 / self.cutoff;
        let mut out = Vec::with_capacity((input.len() as f64 / self.step) as usize + 1);
        while self.pos + reach < self.hist.len() as f64 {
            let lo = ((self.pos - reach).ceil().max(0.0)) as usize;
            let hi = ((self.pos + reach).floor() as usize).min(self.hist.len() - 1);
            let mut acc = 0.0f64;
            let mut norm = 0.0f64;
            for n in lo..=hi {
                let x = n as f64 - self.pos;
                let w = 0.5 + 0.5 * (std::f64::consts::PI * x / reach).cos(); // Hann taper
                let sinc = if x.abs() < 1e-9 {
                    1.0
                } else {
                    (std::f64::consts::PI * self.cutoff * x).sin() / (std::f64::consts::PI * self.cutoff * x)
                };
                let k = w * sinc * self.cutoff;
                acc += k * self.hist[n] as f64;
                norm += k;
            }
            out.push((acc / norm.max(1e-9)) as f32);
            self.pos += self.step;
        }
        // Drop history that no future output can reach.
        let keep_from = ((self.pos - reach).floor().max(0.0)) as usize;
        if keep_from > 0 {
            self.hist.drain(..keep_from);
            self.pos -= keep_from as f64;
        }
        out
    }
}

/// Average interleaved channels down to mono.
pub fn to_mono(interleaved: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return interleaved.to_vec();
    }
    interleaved.chunks_exact(channels).map(|c| c.iter().sum::<f32>() / channels as f32).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, hz: f32, secs: f32) -> Vec<f32> {
        (0..(rate as f32 * secs) as usize).map(|i| (2.0 * std::f32::consts::PI * hz * i as f32 / rate as f32).sin() * 0.5).collect()
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    fn forty_eight_khz_comes_out_at_sixteen_with_the_tone_intact() {
        let mut r = Resampler::new(48_000);
        let mut out = Vec::new();
        for chunk in tone(48_000, 1000.0, 1.0).chunks(480) {
            out.extend(r.process(chunk));
        }
        assert!((out.len() as i64 - 16_000).abs() < 40, "got {}", out.len());
        let mid = &out[2000..14000];
        assert!((rms(mid) - 0.5 / 2f32.sqrt()).abs() < 0.02, "rms {}", rms(mid));
    }

    #[test]
    fn a_tone_above_the_new_nyquist_is_removed_not_folded_down() {
        let mut r = Resampler::new(48_000);
        let out = r.process(&tone(48_000, 11_000.0, 1.0));
        assert!(rms(&out[2000..]) < 0.03, "aliased energy {}", rms(&out[2000..]));
    }

    #[test]
    fn forty_four_one_works_and_sixteen_passes_through() {
        let mut r = Resampler::new(44_100);
        let out = r.process(&tone(44_100, 500.0, 1.0));
        assert!((out.len() as i64 - 16_000).abs() < 40);
        assert_eq!(Resampler::new(16_000).process(&[0.1, 0.2]), vec![0.1, 0.2]);
    }

    #[test]
    fn stereo_averages_to_mono() {
        assert_eq!(to_mono(&[1.0, 0.0, 0.5, 0.5], 2), vec![0.5, 0.5]);
    }
}
