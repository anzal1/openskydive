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
