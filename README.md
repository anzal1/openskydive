# openskydive

Talk to your computer and watch it work, with any model as the brain.

OpenAI's Skydive (December 2026) showed what a desktop agent feels like when it acts while you are still talking. It is locked to one vendor, one model, one paid plan and one OS. openskydive is the open version: every layer is a socket. Plug in any brain (DeepSeek, Claude, Gemini, GPT, a local model), any speech engine, any desktop host. Better parts in, better experience out.

**Status: early proof of concept.** The controller and the browser sandbox work end to end with a real remote brain. Real desktops come next.

[Watch the 37 second demo](media/browser-sim-demo.mp4)

## What the demo shows

Measured with DeepSeek V4.1 Flash on Google Vertex as the brain, from a laptop in India to the global endpoint.

| Scene | What happens | Measured |
|---|---|---|
| "open notes and make a shopping list" | "open notes" is a local reflex, no model call. The rest goes to the brain. | reflex 1 ms, last word to first action about 1.2 s |
| "email Sam saying the demo works ... actually send it to Priya instead" | Mail opens and fills Sam while you talk. The correction swaps in Priya. The send is staged with a countdown. It never sends to Sam. | last word to first action 1.2 to 1.6 s |
| You grab the mouse mid task | Real input always wins. The agent stops and hands control back. | halted in 4 to 35 ms |

A full demo run costs well under a tenth of a cent in brain tokens.

### Real apps in a Linux sandbox

The same controller and brain also drive real GTK apps in a light Docker desktop (Xvfb, openbox, AT-SPI), so tests never touch your own machine. [Recording](media/linux-sandbox-demo.mp4), [frames](media/linux-sandbox-frames.png).

| Scene | Result |
|---|---|
| "open the text editor and write a short packing list for a skydiving weekend" | Pass. Reflex opens Mousepad (about 200 ms), the brain writes the list. |
| "open the calculator and work out 12 times 8" | Pass. The brain presses the real buttons; the display reads 96. |
| "fill the contact form for Priya Sharma ... and submit it" | Fails today. The form's text fields expose no names in the accessibility tree, so the brain guesses which field is which. Fix in progress: infer field labels from nearby text. |

Sandbox numbers: image 1.12 GB, idle RAM about 130 MB, reading the screen 12 to 31 ms, typing through accessibility 3 ms. Brain: last word to first token 0.8 to 1.9 s.

## How it works

The brain is the only heavy part, so it can live anywhere. Everything that decides what is safe and when to act runs locally in a small controller.

```
 mic ─┐                                 ┌─> hands (click, type)
 screen ─┼─> local controller ─> policy ─┼─> overlay (outline, captions, orb)
 you ─┘      ▲            │             └─> voice
             │  streamed actions
             └── brain socket: any OpenAI-compatible model, realtime models, local models
```

The controller does the things a model should never be trusted with:

- **Reflexes.** Commands like "stop", "open notes" or "scroll down" run locally with no model call.
- **Early start.** The brain is called on stable partial speech, so safe steps start before you finish.
- **Streamed actions.** Each action fires as soon as its line of JSON closes, not when the reply ends.
- **Generations.** Every new utterance or correction cancels older brain calls, and late replies are dropped.
- **Pre-fire check.** The target is rechecked right before every action. Stale targets are skipped.
- **Intent first.** A highlight lands on the target just before the click, so you see what is about to happen.
- **Staged risk.** Sends, deletes and payments wait with a visible countdown and only run once you have finished talking.
- **Takeover.** Only real input counts as yours; the agent's own input is synthetic. Any real input stops the agent at once.

The full design, written from two independent drafts and a review, is in [docs/architecture.md](docs/architecture.md).

## Run it

Needs Node 24.

```sh
npm install
npx playwright install chromium-headless-shell
```

Pick a brain with environment variables:

```sh
# DeepSeek (or any partner model) on Google Vertex, using your gcloud login
export OSD_BRAIN=vertex OSD_GCP_PROJECT=your-project OSD_MODEL=deepseek-ai/deepseek-v4.1-flash-maas

# or any OpenAI-compatible endpoint: OpenAI, Groq, Together, vLLM, Ollama, LM Studio
export OSD_BRAIN=openai-compatible OSD_BASE_URL=http://localhost:11434/v1 OSD_MODEL=qwen3.5:9b
```

Then:

```sh
npm run demo:browser   # records a video to media/raw/
```

## Your Claude subscription as the brain

`osd-app` can drive the official `claude` CLI directly (`--brain claude-cli`), or reach it through `osd-bridge`, a small local server that speaks the OpenAI chat-completions protocol. The bridge is how a container (the Linux demo) uses the subscription of the Mac it runs on.

**Default model: `haiku`.** Measured here, a turn on a hot Haiku session takes about 1 s to the first token. Sonnet is about 1.4 s and smarter on hard screens; switch with `brain.model = "sonnet"` or `osd-bridge --model sonnet`. The session is primed at start-up with a turn shaped like a real one (system prompt, an empty screen, the reply discarded), so the first command lands on a hot session.

```sh
cargo run -p osd-bridge --release          # prints a bearer token, writes it to ~/.config/openskydive/bridge-token (mode 600)
```

- Listens on `127.0.0.1:8787`: `POST /v1/chat/completions` (SSE streaming or not) and `GET /v1/models`. Every request needs `Authorization: Bearer <token>`.
- A Docker container on Colima reaches it at `http://host.docker.internal:8787/v1`, even though the bridge listens on loopback only (checked: Colima forwards `host.docker.internal`, which is `192.168.5.2`, to the Mac's loopback). So there is no reason to bind wider, and `--bind` should stay `127.0.0.1`.
- Pass the token to a container with `OSD_API_KEY="$(cat ~/.config/openskydive/bridge-token)"`.
- Only the official CLI is spawned. The bridge never reads Claude's credential files.

How stateless requests map onto a warm session:

- One warm `claude` process per model plus system prompt (or per `X-Conversation-Id`). A changed system prompt opens a new one; at most 4 stay open, least recently used goes first.
- Only the last user message is sent when the session already holds the rest (osd-app sends one system and one user message per turn). A request with history the session has not seen resets it and replays the transcript once.
- A session is recycled after 40 turns, so context never grows without bound.
- One request at a time per session. Up to 2 more wait; beyond that the answer is HTTP 429 `session_busy`. A client that disconnects interrupts its turn.
- When the subscription hits a usage or rate limit, the answer is HTTP 429 `rate_limit_exceeded` with the CLI's own message.
- Not supported: tool calls, images, `temperature`, `max_tokens` (ignored).

## Layout

```
src/controller.mjs              the local controller: reflexes, generations, pre-fire checks, policy, takeover
src/brains/openai-compatible.mjs one adapter for every OpenAI-compatible streaming endpoint
src/hosts/browser-sim/          a small fake desktop in a browser, for fast and safe tests
src/hosts/linux-sandbox/        a light Docker desktop with real GTK apps, driven through AT-SPI
demos/                          recorded scenarios
docs/architecture.md            the full design
```

## Roadmap

1. Label inference for unnamed fields in the Linux sandbox, and an on-screen overlay there.
2. Live speech: streaming speech to text and end of turn detection instead of the scripted word timeline.
3. A 100 command test suite with corrections, interruptions, moving targets and network failures. The hard gate is zero unintended consequential actions.
4. A native macOS host (accessibility tree, screen capture, input, overlay), then Windows and Linux desktops.
5. The core moves to Rust behind a published protocol, so hosts and brains can be written in any language.

## Not affiliated

openskydive is an independent open source project. It is not made by, endorsed by or affiliated with OpenAI. Skydive is OpenAI's product.

## License

Apache-2.0
