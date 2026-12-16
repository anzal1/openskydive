//! Offline end to end: macOS `say` makes the speech, the real engine (Qwen3-ASR on MLX) reads it.
//! The audio goes in through `LaneInput::push` in real time, 20 ms at a time, which is exactly
//! what the microphone reader does, so nothing here is special-cased for tests. No microphone is
//! opened, so there is no permission prompt.
//!
//! Needs `say`, the mlx-audio venv and the model already on disk, so it is `#[ignore]`d:
//!   cargo test -p osd-voice --test say_end_to_end -- --ignored --nocapture --test-threads=1
//! Point `OSD_VOICE_PYTHON` at another interpreter that has mlx-audio if the default is not yours.

use osd_voice::wav::read_16k_mono;
use osd_voice::{Gate, Lane, LaneConfig, SAMPLE_RATE, SubprocessStt, find_hf_snapshot};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

const PHRASE: &str = "Open notes and write buy milk";

fn python() -> PathBuf {
    std::env::var_os("OSD_VOICE_PYTHON")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap()).join("personal/tools/daai-voice/.venv-mlx/bin/python"))
}

fn speech_wav(dir: &std::path::Path) -> Vec<f32> {
    let wav = dir.join("say.wav");
    let ok = Command::new("say").args(["--data-format=LEI16@16000", "-o"]).arg(&wav).arg(PHRASE).status().expect("macOS `say`").success();
    assert!(ok, "say failed");
    read_16k_mono(&wav).expect("wav")
}

fn normal(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn run_case(gate: Gate) {
    let model = find_hf_snapshot("mlx-community/Qwen3-ASR-0.6B-bf16").expect("model not in the HF cache");
    let load = Instant::now();
    let stt = SubprocessStt::mlx(&python(), &model, Duration::from_secs(120)).expect("engine");
    let load = load.elapsed();

    let dir = std::env::temp_dir().join(format!("osd-voice-say-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let speech = speech_wav(&dir);
    let speech_secs = speech.len() as f32 / SAMPLE_RATE as f32;

    let (input, mut voice) = Lane::spawn(stt, LaneConfig { gate, ..LaneConfig::default() });
    // Stamp each transcript the moment it arrives, while the audio is still being fed.
    let (seen_tx, seen) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        while let Some(t) = voice.blocking_next() {
            let _ = seen_tx.send((Instant::now(), t));
        }
    });
    let feed = |samples: &[f32]| {
        for chunk in samples.chunks(320) {
            input.push(chunk);
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    // A quiet room first, as a real session has.
    feed(&vec![0.0; 12_800]);
    let speech_start = Instant::now();
    if gate == Gate::PushToTalk {
        input.ptt(true);
    }
    feed(&speech);
    let speech_end = Instant::now();
    if gate == Gate::PushToTalk {
        input.ptt(false);
    }
    // Trailing quiet: the VAD needs it to see the end. Under push-to-talk it is just the room.
    let tail = std::thread::spawn({
        let input = input.clone();
        move || {
            for _ in 0..100 {
                input.push(&[0.0; 320]);
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    });

    let (mut first_partial, mut partials, mut last_partial) = (None, 0, String::new());
    let (final_text, final_at, stt_ms) = loop {
        let (now, t) = seen.recv_timeout(Duration::from_secs(20)).expect("no final transcript");
        if t.is_final {
            break (t.text, now, t.stt_ms);
        }
        partials += 1;
        first_partial.get_or_insert(now);
        last_partial = t.text;
    };
    tail.join().unwrap();

    let to_first_partial = first_partial.map(|t| t.duration_since(speech_start));
    let after_speech = final_at.duration_since(speech_end);
    println!(
        "[{gate:?}] {PHRASE:?} ({speech_secs:.2} s of speech), engine load {load:.1?}\n  \
         first partial {to_first_partial:?} after speech began, {partials} partials, last partial {last_partial:?}\n  \
         final {final_text:?}: {after_speech:.0?} after the last spoken sample (engine {stt_ms} ms for the final)",
    );

    let heard = normal(&final_text);
    assert!(heard.contains("open notes and write"), "heard {final_text:?}");
    assert!(heard.contains("milk"), "heard {final_text:?}");
    assert!(first_partial.is_some(), "no partial before the final");
    assert!(after_speech < Duration::from_millis(2500), "final took {after_speech:?}");
}

#[test]
#[ignore = "needs say, the mlx-audio venv and Qwen3-ASR on disk"]
fn push_to_talk_transcribes_a_say_wav() {
    run_case(Gate::PushToTalk);
}

#[test]
#[ignore = "needs say, the mlx-audio venv and Qwen3-ASR on disk"]
fn the_vad_finds_the_speech_in_a_say_wav_and_transcribes_it() {
    run_case(Gate::Vad);
}
