//! The microphone, through cpal: any device rate and channel count in, 16 kHz mono out.
//!
//! The audio callback runs on a real-time thread, so it only converts and pushes into a lock-free
//! ring buffer; a reader thread drains the ring, resamples, and hands the samples to the lane.
//! If the reader falls behind the ring overwrites nothing and drops the newest samples, and the
//! count of dropped samples is kept for the log.

use crate::lane::LaneInput;
use crate::resample::{Resampler, to_mono};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use ringbuf::HeapRb;
use ringbuf::traits::{Consumer, Producer, Split};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("no microphone found")]
    NoDevice,
    #[error("microphone: {0}")]
    Device(String),
}

/// A running capture. Dropping it stops the stream and the reader thread.
pub struct Capture {
    _stream: cpal::Stream,
    stop: Arc<AtomicBool>,
    dropped: Arc<AtomicU64>,
    pub device: String,
    pub input_rate: u32,
}

impl Capture {
    /// Open the default input device and feed `lane`. The first call asks macOS for microphone
    /// permission, so call it only when voice is switched on.
    pub fn start(lane: LaneInput) -> Result<Self, CaptureError> {
        let host = cpal::default_host();
        let device = host.default_input_device().ok_or(CaptureError::NoDevice)?;
        let name = device.description().map(|d| d.name().to_owned()).unwrap_or_else(|_| "default input".into());
        let config = device.default_input_config().map_err(|e| CaptureError::Device(e.to_string()))?;
        let (rate, channels) = (config.sample_rate(), config.channels() as usize);
        let sample_format = config.sample_format();

        // Two seconds of headroom at the device rate, all channels.
        let ring = HeapRb::<f32>::new(rate as usize * channels * 2);
        let (mut prod, mut cons) = ring.split();
        let dropped = Arc::new(AtomicU64::new(0));
        let stop = Arc::new(AtomicBool::new(false));

        let on_err = |e| eprintln!("osd-voice: microphone stream error: {e}");
        let stream_config: cpal::StreamConfig = config.clone().into();
        let drop_count = dropped.clone();
        let stream = match sample_format {
            cpal::SampleFormat::F32 => device.build_input_stream(
                stream_config.clone(),
                move |data: &[f32], _| {
                    let n = prod.push_slice(data);
                    if n < data.len() {
                        drop_count.fetch_add((data.len() - n) as u64, Ordering::Relaxed);
                    }
                },
                on_err,
                None,
            ),
            cpal::SampleFormat::I16 => device.build_input_stream(
                stream_config.clone(),
                move |data: &[i16], _| {
                    for s in data {
                        if prod.try_push(*s as f32 / 32768.0).is_err() {
                            drop_count.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                },
                on_err,
                None,
            ),
            other => return Err(CaptureError::Device(format!("unsupported sample format {other:?}"))),
        }
        .map_err(|e| CaptureError::Device(e.to_string()))?;
        stream.play().map_err(|e| CaptureError::Device(e.to_string()))?;

        let reader_stop = stop.clone();
        std::thread::Builder::new()
            .name("osd-voice-capture".into())
            .spawn(move || {
                let mut resampler = Resampler::new(rate);
                let mut buf = vec![0.0f32; 4096 * channels];
                while !reader_stop.load(Ordering::Relaxed) {
                    let n = cons.pop_slice(&mut buf);
                    if n == 0 {
                        std::thread::sleep(Duration::from_millis(8));
                        continue;
                    }
                    let usable = n - n % channels;
                    let mono = to_mono(&buf[..usable], channels);
                    let out = resampler.process(&mono);
                    if !out.is_empty() && !lane.push(&out) {
                        break;
                    }
                }
            })
            .map_err(|e| CaptureError::Device(e.to_string()))?;
        Ok(Self { _stream: stream, stop, dropped, device: name, input_rate: rate })
    }

    /// Samples lost because the reader fell behind. Zero in normal running.
    pub fn dropped_samples(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
