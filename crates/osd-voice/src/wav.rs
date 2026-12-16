//! Read a 16-bit PCM WAV into 16 kHz mono samples, so the tests and demos feed the lane the way
//! the microphone does. Hand-rolled: the format is small and a dependency would be larger.

use crate::resample::{Resampler, to_mono};

#[derive(Debug, thiserror::Error)]
pub enum WavError {
    #[error("not a RIFF/WAVE file")]
    NotWav,
    #[error("only 16-bit PCM is supported (this file is format {format}, {bits} bits)")]
    Unsupported { format: u16, bits: u16 },
    #[error("the file is cut short")]
    Truncated,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub fn read_16k_mono(path: &std::path::Path) -> Result<Vec<f32>, WavError> {
    parse(&std::fs::read(path)?)
}

pub fn parse(b: &[u8]) -> Result<Vec<f32>, WavError> {
    if b.len() < 12 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return Err(WavError::NotWav);
    }
    let (mut at, mut fmt, mut data) = (12, None, None);
    while at + 8 <= b.len() {
        let size = u32::from_le_bytes(b[at + 4..at + 8].try_into().unwrap()) as usize;
        let body = &b[at + 8..(at + 8 + size).min(b.len())];
        match &b[at..at + 4] {
            b"fmt " if body.len() >= 16 => {
                let u16_at = |i: usize| u16::from_le_bytes(body[i..i + 2].try_into().unwrap());
                fmt = Some((u16_at(0), u16_at(2) as usize, u32::from_le_bytes(body[4..8].try_into().unwrap()), u16_at(14)));
            }
            b"data" => data = Some(body),
            _ => {}
        }
        at += 8 + size + (size & 1);
    }
    let (format, channels, rate, bits) = fmt.ok_or(WavError::Truncated)?;
    let data = data.ok_or(WavError::Truncated)?;
    if format != 1 || bits != 16 || channels == 0 {
        return Err(WavError::Unsupported { format, bits });
    }
    let samples: Vec<f32> = data.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect();
    let mono = to_mono(&samples, channels);
    Ok(Resampler::new(rate).process(&mono))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(rate: u32, channels: u16, samples: &[i16]) -> Vec<u8> {
        let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut v = b"RIFF".to_vec();
        v.extend((36 + data.len() as u32).to_le_bytes());
        v.extend(b"WAVEfmt ");
        v.extend(16u32.to_le_bytes());
        v.extend(1u16.to_le_bytes());
        v.extend(channels.to_le_bytes());
        v.extend(rate.to_le_bytes());
        v.extend((rate * 2 * channels as u32).to_le_bytes());
        v.extend((2 * channels).to_le_bytes());
        v.extend(16u16.to_le_bytes());
        v.extend(b"data");
        v.extend((data.len() as u32).to_le_bytes());
        v.extend(data);
        v
    }

    #[test]
    fn reads_16k_mono_as_it_is() {
        let out = parse(&wav(16_000, 1, &[0, 16384, -16384])).unwrap();
        assert_eq!(out, vec![0.0, 0.5, -0.5]);
    }

    #[test]
    fn stereo_48k_comes_out_mono_16k() {
        let stereo: Vec<i16> = (0..9600).flat_map(|i| [(i % 100) as i16, (i % 100) as i16]).collect();
        let out = parse(&wav(48_000, 2, &stereo)).unwrap();
        assert!((out.len() as i64 - 3200).abs() < 30, "{}", out.len());
    }

    #[test]
    fn junk_and_unsupported_formats_are_errors() {
        assert!(matches!(parse(b"hello"), Err(WavError::NotWav)));
        let mut float = wav(16_000, 1, &[0]);
        float[20] = 3; // IEEE float
        assert!(matches!(parse(&float), Err(WavError::Unsupported { .. })));
    }
}
