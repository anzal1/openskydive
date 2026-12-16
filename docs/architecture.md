# Architecture

This design came from two drafts written independently from the same problem statement, merged, then reviewed by a third pass. It describes the target system. The current proof of concept implements the controller ideas in JavaScript against a browser sandbox.

## The problem

A desktop agent that you talk to while it works. It should see the screen, hear you, start before you finish, show what it is about to do, and hand control back the instant you touch the mouse. Every layer must be pluggable: any brain, any speech engine, any desktop.

## The core decision

A local controller owns time, perception, permissions and execution. Models only propose. Perception never waits for reasoning: the latest desktop state is always available, even while a slow brain is thinking. A better model in any socket improves the product without rebuilding it.

## Layers and contracts

| Layer | What flows | Cadence target |
|---|---|---|
| Speech in | timestamped audio, speech boundaries, revisable transcript | 10 to 20 ms packets |
| Screen perception | accessibility tree deltas, changed regions, OCR | event driven |
| Scene state | stable element ids, bounds, role, focus, revision | under 30 ms |
| Brain | intent updates, proposed actions, speech, annotations | streamed |
| Grounding | semantic target to element handle, bounds, confidence | 5 to 30 ms |
| Policy | proposed effect to allow, hold or stage | under 5 ms |
| Execution | validated action to receipt, observed effect, inverse | 5 to 25 ms |
| Overlay | target outline, captions, state orb, staged actions | 60 fps |
| Voice out | cancellable speech with playback timestamps | 20 to 80 ms chunks |
| Memory | scoped facts and an action journal | async |

Every event carries a monotonic timestamp, session, intent revision, scene revision and cancellation generation.

## Brains

Adapters advertise modalities, streaming, tool calling and cancellation. Two shapes matter:

- **Realtime omni models** get audio and permitted visual updates directly and stream proposals.
- **Turn based models** get local partial transcripts and compact scene diffs. Requests are cancelled and resent as speech stabilises.

In both cases the controller keeps local speech detection, scene tracking, reflexes and policy running independently. Adapters run as separate processes behind a published protocol, so anyone can write one in any language.

## Control and safety

- **Real input wins.** Physical mouse or keyboard input revokes the agent's lease at once and releases any held keys.
- **Barge in.** Speech onset silences playback, suspends pending actions and bumps the generation. Late replies from older generations are discarded.
- **Speculate, commit late.** Locating, highlighting and reversible navigation may start on partial speech. Consequential actions wait for stable intent and confirmation.
- **Pre-fire check.** Generation, focus, target identity and policy are checked immediately before each injection.
- **Follow-up actions are proposals.** Each needs the previous action's observed effect and fresh grounding.
- **Undo.** A journal records before and after state. Only verified, unchanged state is restored. Never a blind global undo.
- **Unknown outcome.** After a timeout, inspect the screen before retrying, to avoid duplicate sends.
- **Disclosure before serialisation.** A local filter redacts sensitive content before anything leaves the machine. Apps on a never-capture list are excluded.
- **Policy errors hold.** Rule evaluation errors never fall through to allow.
- **Addressee detection.** "Stop" always works. Other reflexes need confidence that the user is talking to the agent.

## Latency

Measured from the last spoken word to the first correct, task advancing action.

| Path | Target |
|---|---|
| Local reflex | under 150 ms |
| User takeover | under 20 ms |
| Remote brain with about 1 s first token | 1.3 to 2.5 s without early start; most of it hidden with early start |
| Remote brain with about 300 ms first token | under 1 s |

Ways to cut perceived latency with a slow remote brain, in order: start on stable partial speech, keep a local index of likely targets, keep the first reply tiny, keep connections warm, show local feedback at once, keep stable instructions first for provider caching.

## Hardest problems

1. Acting before the user finishes without acting on what they are about to correct.
2. Keeping targets valid on a moving desktop.
3. Content on screen that tries to instruct the agent. User instructions and observed content stay separate end to end, and permissions are enforced outside the brain.

## Target stack

Rust core, native host per OS (macOS first: accessibility API, ScreenCaptureKit, CGEvent, non-activating overlay panels), Cedar for policy, SQLite for memory. Each pick is replaceable.

## The Rust core

Three crates under `crates/` port the controller from `src/controller.mjs`.

- **osd-protocol**: scene elements (ref, role, name, app, bounds, value, focused, disabled, risk), diffs, the one-line command grammar (`click`, `type`, `key`, `open`, `think`, `done`), the `Host` trait and a line-delimited JSON wire format for hosts in other languages.
- **osd-core**: generations, streamed grammar execution, pre-fire recheck, speculation limited to safe reversible steps, replan after an app opens, staged risky actions with countdown, reflexes, scene diffs and timing clocks.
- **osd-brain**: `Brain` and `Session` traits (open once, send turns, stream tokens) with capabilities. Adapters: any OpenAI-compatible endpoint (Vertex through `gcloud`), the official `claude` CLI as one warm process, `codex app-server` over stdio, and a scripted `FakeBrain`. `audio.rs` holds the shape of a future realtime audio brain.

Differences from the JavaScript proof of concept:

- A new transcript revision bumps the generation, not only a new utterance, and plan tasks are aborted so the brain stream and any in-flight host call are dropped at once.
- Speculation starts after the transcript has been quiet for 250 ms, not at hand-picked word indexes.
- Policy is a trait with `Allow`, `Stage` and `Hold`; an evaluation error holds. Risk lives on the element, set by the host, not in a host call.
- Persistent sessions (claude CLI, Codex) get a full scene once, then diffs. Stateless endpoints get the full scene every turn. The fixed system prompt and grammar go in when the session opens, so provider caches see a stable prefix.
- The staged-send summary is built from the filled fields next to the button, so hosts do not need a `sendSummary` call.
- Only a whole utterance of `stop`, `cancel`, `no` or `wait` cancels; "Sam, no, Priya" is a correction.

## The voice lane

`osd-voice` is the speech-in layer. Microphone audio (cpal, any device rate) is resampled to 16 kHz mono, passes through a lock-free ring buffer, and is cut into utterances by a gate: the held hotkey (push-to-talk) or a pure-Rust energy plus spectral voice activity detector (always-listening). A partial transcript is requested about every 300 ms while speech continues and a final when it ends. The app sends partials as revisable `SpeechPartial` events of one utterance and the final as `SpeechFinal`, so each revision bumps the generation.

Speech to text sits behind one `SpeechToText` trait. None of the models on this machine load in a Rust runtime as they are (MLX-format Whisper and Qwen3-ASR; candle's whisper needs the Hugging Face layout, whisper-rs needs ggml, ort needs ONNX), so the shipped engine is a subprocess speaking JSON lines, running Qwen3-ASR on MLX (`engines/mlx_engine.py`). A cloud service or a native model drops in by implementing the trait. Models are only read from the local cache; nothing is downloaded.

Turn it on in `~/.config/openskydive/config.toml` with `[voice] mode = "push-to-talk"` or `"always-listening"`. The microphone stays open while voice is on (the pre-roll needs it), so macOS shows its mic indicator.
