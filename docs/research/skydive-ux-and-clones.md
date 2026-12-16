# OpenAI Skydive: UI and UX, and the open-source clones

Research date: 16 Dec 2026. Scope: how OpenAI Skydive looks and behaves, and whether each open clone can use a Claude or ChatGPT subscription through the official CLIs.

Sources are linked after each fact. Anything I worked out rather than read is marked **(inferred)**. Anything I could not check is listed under "Gaps" at the end.

---

## Part 1: Skydive UI and UX

### Quick summary

Skydive shipped on 14 Dec 2026 in the ChatGPT desktop app for macOS. It is a floating bar at the top of the screen. It watches a live video feed of the desktop, takes voice or typed instructions, and moves the real mouse and keyboard. It draws overlays (pointers, drawings, text) on top of apps. The user can take over by moving the mouse, or stop with a button or a double Esc.

### How it is invoked

- **Keyboard shortcut.** Default is Control + Space. "Select Skydive in the ChatGPT app or press your keyboard shortcut (Control + Space by default)." ([OpenAI Help: Using Skydive on your Mac](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac))
- **Button.** A Skydive icon at the bottom of the ChatGPT sidebar, next to the profile. "Click on the new icon in the bottom-left corner of the ChatGPT desktop app, to the right of your profile." ([OpenAI, Meet Skydive](https://openai.com/index/meet-skydive))
- **Dock icon.** "you can start a session any time by clicking the Skydive icon in ChatGPT, the same icon in your dock, or by using a keyboard shortcut." ([OpenAI, Meet Skydive](https://openai.com/index/meet-skydive))
- **Wake word.** None documented. Voice starts on the mic, and the shortcut or button starts a session. Not found in any source.
- **Hover to open, notch.** Not a Skydive feature. This is a clone pattern (see Part 2).

### Where the UI sits and its states

- **Position.** "Skydive opens at the top center of your screen. You can drag it to either top corner. To minimize it, press your shortcut again or move your pointer over Skydive and select X." ([Help](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac))
- **Text field and mic.** The text field expands. The mic icon mutes or unmutes listening. "To stop Skydive from listening, expand the text field and select the microphone icon to mute it." ([Help](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac))
- **Waveform.** Developer docs: "Select the **waveform** to stop listening." ([OpenAI Learn: Skydive](https://developers.openai.com/codex/features/skydive))
- **Overlay layer.** Pointers, drawings and notes sit on top of the screen. "When you no longer need a pointer, drawing, or note on your screen, you can ask Skydive to clear it. You can also remove a drawing yourself by hovering over it and selecting the X that appears in its upper-left corner." ([Help](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac))
- **States.** Listening (waveform/mic), acting (its own cursor moves), asking to confirm (pauses on consequential actions), done, error. OpenAI documents the behaviour but does not name these states or show a visual for each. Specific states such as "thinking" are **(inferred)** from the behaviour, not from a UI spec.
- **Error and out-of-usage states.** "If you see Out of usage, your session has ended." ([Help](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac))
- **Usage pause.** "The first time Skydive sees you've used 50% or more of your 5-hour or weekly allowance, it pauses your task, stops listening, and asks if you want to continue." ([Help](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac))

### How it shows what it is about to click

- **Own cursor.** "Skydive can point to the switch on your screen ... If you follow up with 'Can you turn it on for me?' Skydive can use its own cursor to make the change." ([Help](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac))
- **Circles and drawings.** "it can circle where on the screen you should click." ([OpenAI, Meet Skydive](https://openai.com/index/meet-skydive)). "Skydive can show text, add annotations, and draw directly on your screen." ([OpenAI Learn](https://developers.openai.com/codex/features/skydive))
- **Labels.** Text overlays and on-screen text replies. "It can also respond to you via on-screen text, for faster iteration than turn-by-turn voice." ([OpenAI, Meet Skydive](https://openai.com/index/meet-skydive))
- **Cursor speed.** Users can slow the cursor to follow along. "You will also be able to customize Skydive's mouse speed." ([OpenAI, Meet Skydive](https://openai.com/index/meet-skydive))
- **Highlight or pre-click preview.** Not documented beyond the circle and pointer above. Whether it highlights the target before clicking is **(inferred)**: the sources say "circle where you should click" for teaching, and do not say it previews every click.

### Confirmations for risky actions

- "It will also ask for your review and pause for a few seconds before taking certain actions, like sending a message or permanently deleting files." ([OpenAI, Meet Skydive](https://openai.com/index/meet-skydive))
- "Skydive will ask for your permission before taking certain actions, like sending a message or permanently deleting files." ([The Verge, Emma Roth](https://www.theverge.com/ai-artificial-intelligence/1055846/openai-skydive-chatgpt-computer-use))
- "Watch what Skydive does, especially before it sends a message or shares sensitive information." ([Help](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac))
- **Exception.** "If you run out of included usage and have no credits, Skydive skips the confirmation prompt." ([Help](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac)). This is about the usage prompt, not the action prompt, but it is a confirmation that goes away.
- **Limits.** The confirmation list is not published. Which actions count as "certain actions" is not documented.

### Interruption and takeover

- **Mouse takeover.** "Skydive will always prioritize user inputs over agent inputs, so you can take control at any time by moving your mouse." ([OpenAI, Meet Skydive](https://openai.com/index/meet-skydive))
- **Resume.** "Move your mouse or start typing in another app to take over. Skydive can resume when you pause." ([OpenAI Learn](https://developers.openai.com/codex/features/skydive))
- **Caveat.** "Moving your mouse or typing can pause Skydive, but some actions may continue. When you stop moving your mouse, Skydive may take control of the pointer again." ([Help](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac))
- **Stop button.** "Select Stop to end the current task without closing Skydive." ([Help](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac))
- **Double Esc.** "press Esc twice within 1 second to stop a task. If you see a blinking cursor in the text field, use Stop instead, since pressing Esc there can clear your draft." ([Help](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac))
- **Voice stop.** No voice stop command is documented. "Say stop" is not in any source I read. Treat voice-stop as **not documented**.
- **Mid-action change.** "You can give Skydive new instructions while it works." ([Help](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac)). "Interrupt and steer ... during any action." ([OpenAI Learn](https://developers.openai.com/codex/features/skydive))

### Voice output

- The sources stress on-screen text over spoken replies: "respond to you via on-screen text, for faster iteration than turn-by-turn voice." ([OpenAI, Meet Skydive](https://openai.com/index/meet-skydive))
- Whether Skydive speaks back is **not documented** in what I read. Treat it as unknown. The launch material suggests voice is input-first.

### Typed input

- Text field on the bar. "Type your request in the text field." ([Help](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac))
- Switch voice and typing with **Command + D** (documented in Help).
- "You can type follow-up instructions while Skydive works in other apps, even if you started with voice. If you switch focus to another app, select the Skydive text box again to continue typing instructions." ([OpenAI Learn](https://developers.openai.com/codex/features/skydive))
- "Keep focus in Skydive: Type to Skydive while it controls your apps" is a setting, default Automatic. ([OpenAI Learn](https://developers.openai.com/codex/features/skydive))

### Permissions onboarding

1. Open the ChatGPT app and select Skydive. "During setup, you'll be asked to give Skydive permission to see your screen and interact with your apps." ([Help](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac))
2. Allow **Screen Recording**.
3. Allow **Accessibility** (called "Device Control and Data Access" in some macOS versions). "If Skydive isn't listed, drag its icon from the setup window into the list before turning on the switch." ([Help](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac))
4. Allow **Microphone** if you want voice. "You can skip this step if you plan to type your requests." ([Help](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac))
5. Pick a shortcut that you do not use elsewhere.

Permissions are separate in macOS. "Your Mac asks for separate permission before Skydive can click and type for you." ([Help](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac)). The change path is System Settings > Privacy & Security.

Note: macOS asks for two separate permissions (see-screen and control), so setup is two rounds of system prompts. That is **(inferred)** friction, not a reported complaint.

### Settings

From Help and the Learn page (menu names differ between the two):

- **Keyboard shortcut.** Settings > Keyboard shortcuts > Skydive > Open Skydive. ([Help](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac)); Learn names it "Settings → Integrations → Skydive".
- **Custom instructions.** "Use Apple Mail for email." Edit button. ([Help](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac))
- **Action speed.** Deliberate, Balanced (default), Fast. Separate from model speed. ([Help](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac))
- **Model speed.** Default, or Fastest on Pro 500 only. "Applies next time you stop Skydive." ([OpenAI Learn](https://developers.openai.com/codex/features/skydive))
- **Mouse speed.** Slow, Fast, and similar options. ([OpenAI Learn](https://developers.openai.com/codex/features/skydive))
- **Memory.** "Reset Skydive's memory." ([OpenAI Learn](https://developers.openai.com/codex/features/skydive))
- **Mute, quit.** Mute from the text field. Quit from the Dock icon's right-click menu.

### Supported platforms and apps

- **OS.** macOS 26 or later only. "Skydive requires macOS 26 or later." ([Help](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac)). Windows is "soon" ([OpenAI, Meet Skydive](https://openai.com/index/meet-skydive)).
- **App.** ChatGPT desktop app for Mac only.
- **Plans.** Pro 100, 200, 500, and Business Premium. Not Plus or Business Standard. "Pro 100, Pro 200, and Pro 500 include Skydive except in the European Economic Area (EEA), the United Kingdom, and Switzerland." ([Help](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac))
- **Apps.** Any app on the desktop. The examples include Gmail, Adobe Premiere, a photo editor for layer masks, a browser game, and a local video file. ([VentureBeat](https://venturebeat.com/orchestration/openai-unveils-skydive-a-persistent-audio-visual-agent-that-controls-your-entire-computer-by-voice-in-near-realtime))
- **Model.** GPT-6.1 Terra only. "there are no plans to allow a model choice" ([VentureBeat, quoting Sottiaux](https://venturebeat.com/orchestration/openai-unveils-skydive-a-persistent-audio-visual-agent-that-controls-your-entire-computer-by-voice-in-near-realtime)).

### Usage and cost

- Usage counts from the shared ChatGPT and Codex allowance. "Listening in the background counts even when you're not speaking." ([Help](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac))
- Hours per week if the whole allowance goes to Skydive: Pro 100 5h, Pro 200 10h, Pro 500 25h (Default), Pro 500 2.7h (Fastest), Business Premium 5h. ([OpenAI, Meet Skydive](https://openai.com/index/meet-skydive))
- Credits: "At Default speed, you use 50 credits per minute." ([Help](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac))

### Privacy

- "We do not retain any video or audio data from the Skydive app, and we do not train on any data from the Skydive app." ([Help](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac))
- Flagged sessions keep a transcript, a text summary of the screen, and an action record. "we may retain a transcript of what was prompted or said to Skydive, a text-based summary of what was on screen, and a record of Skydive's actions if our safety checks flag a concern." ([OpenAI, Meet Skydive](https://openai.com/index/meet-skydive))
- Retention: 30 days for flagged records. Human review: "all flags are reviewed by a human before referring accounts to law enforcement" ([VentureBeat](https://venturebeat.com/orchestration/openai-unveils-skydive-a-persistent-audio-visual-agent-that-controls-your-entire-computer-by-voice-in-near-realtime)).
- No per-app blackout. OpenAI "do[es] not offer" on-device blackout zones for sensitive windows ([VentureBeat](https://venturebeat.com/orchestration/openai-unveils-skydive-a-persistent-audio-visual-agent-that-controls-your-entire-computer-by-voice-in-near-realtime)).

### What users praise and complain about

Praise:
- Speed. "17× faster" response time and "over 5× faster" on OSWorld 2.1, about 2 minutes per task against 11 ([OpenAI, Meet Skydive](https://openai.com/index/meet-skydive)). Independent press repeats the numbers; I did not measure them.
- Feel of the interface. "it feels really magical to use because it's extremely fast." (quoting Weinstein, [VentureBeat](https://venturebeat.com/orchestration/openai-unveils-skydive-a-persistent-audio-visual-agent-that-controls-your-entire-computer-by-voice-in-near-realtime))
- Accessibility. A Reddit commenter: "for the ones with disabilities it's a game changer." ([Reddit r/OpenAI, snippet](https://reddit.com/r/OpenAI/comments/1ykvcc8/meet_skydive_use_your_computer_at_the_speed_of)). OpenAI's launch video shows a user editing video by voice ([VentureBeat](https://venturebeat.com/orchestration/openai-unveils-skydive-a-persistent-audio-visual-agent-that-controls-your-entire-computer-by-voice-in-near-realtime)).
- Overlays. CNET: "Skydive can also draw on your screen on the fly, adding text or highlighting things it's doing." ([CNET](https://cnet.com/tech/services-and-software/openai-chatgpt-skydive-mac-tool-voice-control))

Complaints and concerns:
- Constant screen streaming. "handing any cloud provider continuous, real-time video access to my desktop crosses a threshold that still makes me deeply uneasy." ([VentureBeat](https://venturebeat.com/orchestration/openai-unveils-skydive-a-persistent-audio-visual-agent-that-controls-your-entire-computer-by-voice-in-near-realtime))
- Background windows are scanned. OpenAI confirmed that Skydive can see, and its safety monitors will scan and flag, potentially harmful content in other open windows on connected monitors ([VentureBeat](https://venturebeat.com/orchestration/openai-unveils-skydive-a-persistent-audio-visual-agent-that-controls-your-entire-computer-by-voice-in-near-realtime)).
- Usage caps. A quoted commenter: "5hr/week is fundamentally incompatible with the kind of interface they're trying to be" ([OpenAI Agents blog, quoting user posts](https://openagents.org/blog/posts/2026-12-15-openai-skydive-explained)). Secondary source, quoting; I did not open the original post.
- Keyboard beats voice for precision. Quoted: "much more precise with a keyboard than I am with my voice" ([same source](https://openagents.org/blog/posts/2026-12-15-openai-skydive-explained)).
- Trust. Hacker News thread on retained summaries ([HN item 50895017](https://news.ycombinator.com/item?id=50895017)); r/LocalLLaMA: "no way in hell I am going to give OpenAI full lightning speed read/write access to my entire OS" ([Reddit r/LocalLLaMA](https://www.reddit.com/r/LocalLLaMA/comments/1yl3npa/skydive_is_amazing_enough_to_convince_me_once_and/)).
- Speed limits on the app side. "Skydive still has to wait for apps and websites to respond" ([OpenAI, Meet Skydive](https://openai.com/index/meet-skydive)). CNET: some actions "were completed awfully quickly in a flurry of clicks and browsing", so confirmations feel necessary.
- Not on Plus, not on Windows, not in the EU, UK or Switzerland at launch ([Help](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac)).

### Gaps in Part 1

- **YouTube launch livestream and video transcripts.** Not fetched. I did not get a transcript, so the spoken-output, wake-word and state-visual questions rely on written docs only.
- **X and Reddit threads.** Only search snippets. I did not open full threads, and I did not search X.
- **Hands-on reviews.** Press reviews (The Verge, CNET, VentureBeat) and one aggregator are read. Hands-on posts beyond those are not read in full.

---

## Part 2: Open-source clones

Stars, language and dates are from `gh repo view`, checked 16 Dec 2026. Brains and subscription support come from each README (quoted or cited with line numbers in the local copy).

### Summary table

| Project | Stars | Language | Created | License | Platforms | Brains | Subscription (Claude / ChatGPT) via CLI? |
|---|---|---|---|---|---|---|---|
| [Anil-matcha/open-skydive](https://github.com/Anil-matcha/open-skydive) | 3,666 | Python | 2023-11-10 (repo predates Skydive) | MIT | macOS 14+ (Apple silicon) | OpenAI, Anthropic, Google, OpenRouter, DeepSeek keys; Ollama, LM Studio, vLLM; ChatGPT plan via Codex CLI; Claude plan via Claude Code CLI | **Yes**, both, no key |
| [Nexting-ai/open-skydive](https://github.com/Nexting-ai/open-skydive) | 22 | Swift | 2026-12-15 | MIT | macOS 14+ (quick actions need 26) | Codex and Claude Code chat sessions; any MCP or ACP agent | **Yes**, through the local Codex app-server and Claude Code CLI |
| [Open-Dev-Society/OpenSkydive](https://github.com/Open-Dev-Society/OpenSkydive) | 1 | Swift (+ Node) | 2026-12-14 | AGPL-3.0 | macOS 26+ | On Device (Apple Intelligence), ChatGPT·Codex CLI, Claude Code CLI, Antigravity CLI, OpenCode CLI, Ollama, Custom API | **Yes**, Codex and Claude via their CLIs |
| [caoxing9/openskydive](https://github.com/caoxing9/openskydive) | 0 | Swift | 2026-12-15 | MIT | macOS 14+ | Gemini Live, OpenAI Realtime (keys), Ollama/LM Studio (local). MCP server for Claude Code, Codex, Gemini CLI, Cursor | **No** for its own engine (keys or local). Claude Code and Codex act as the *client* via MCP, using whatever login they have |
| [Valen-Team/open-skydive](https://github.com/Valen-Team/open-skydive) | 99 | JavaScript | 2026-12-15 | Apache-2.0 | macOS, Windows, Linux (desktop control experimental on macOS and Windows) | DeepSeek API key (default); "Dual" mode also sends to Valen; local ASR and OCR. MCP docs for Claude Code, Codex, Cursor | **No** from the README. The brain is an API key. Claude Code and Codex connect over MCP |
| [wr-web/openskydive](https://github.com/wr-web/openskydive) | 9 | Python | 2026-12-15 | Apache-2.0 | Windows first-class; macOS and Linux best effort | OpenAI, Anthropic, Gemini keys; OpenAI-compatible servers; SGLang, vLLM (local); own LoRA model | **No** (API keys and self-hosted only) |
| [Envious-Labs-LLC/skydive-skill](https://github.com/Envious-Labs-LLC/skydive-skill) | 23 | Python | 2026-12-15 | MIT | macOS (needs OpenAI Skydive) | Not a clone. A Claude Code skill that hands a task to the real OpenAI Skydive and reads the report back | Not applicable. It uses your own ChatGPT Skydive access |

Notes on each one follow.

### 1. Anil-matcha/open-skydive (3,666 stars)

- The repo was created on 10 Nov 2023, so it predates OpenAI Skydive. The current README (rewritten for this product, last push 16 Dec 2026) is the Skydive clone. The star count is probably from the earlier life of the repo, so treat it as **(inferred)** not a measure of Skydive-clone interest.
- Subscription support is explicit: "your existing **ChatGPT** or **Claude** subscription through the Codex and Claude Code command-line tools, with no API key at all." (README line 11)
- Provider table: "A ChatGPT plan: `chatgpt:` (runs your signed-in Codex CLI, `codex login`)", "A Claude plan: `claudecode:` (runs your signed-in Claude Code CLI, `claude auth login`)". (README lines 37-38)
- Safety detail: "runs it with every tool switched off so the model can only write commands." (README line 43)
- Its commit log has "Claude plan provider: plan through the user's Claude Code CLI, no API key" (16 Dec 2026, commit message).

### 2. Nexting-ai/open-skydive (22 stars)

- Design: a floating bar on the Mac that attaches to a Codex or Claude Code chat. "Pick a Codex or Claude Code conversation, speak, and change direction while it works." (README line 7)
- Subscription path: "Codex app-server" for resuming a Codex chat, and "Claude Code" run as `claude` with stream-json. (docs/agent.md, Chinese original, table rows for Codex app-server and Claude Code)
- The app does not hold or pass credentials: "The app does not distribute models or login credentials, and does not turn a subscription into a general API key." (docs/agent.md, my translation from the Chinese). This is the clearest statement of the subscription model in any clone I read.
- Other agents over ACP and MCP: Gemini CLI, Cursor Agent, OpenCode, custom ACP programs.
- It is the only clone I found that treats the agent's UI as the chat surface, not a separate brain.

### 3. Open-Dev-Society/OpenSkydive (1 star)

- Clearest provider table of the set. "Profile | What you need": On Device (Apple Intelligence), ChatGPT · Codex (signed-in `codex` CLI), Claude (signed-in Claude Code CLI), Antigravity (`agy` CLI), OpenCode (configured `opencode` CLI), Ollama, Custom API. (README lines 119-131)
- "CLI profiles use the tool's active login." (README line 130)
- OpenCode is listed as a CLI profile. The README does not say whether it calls `opencode serve`, `opencode run`, or ACP. Treat the exact command as **not confirmed** from the README.
- Warning in the README: "**Actions run immediately by default**, including clicks that could send, publish or delete something. Enable **Review every step** to check planned actions first." (README line 147). Confirmations are opt-in, unlike OpenAI's default.
- Licence AGPL-3.0, which matters if your team copies code.

### 4. caoxing9/openskydive (0 stars)

- Brains are keys or local. "Bring your own model. Gemini Live or OpenAI Realtime with your own key, or fully local with Ollama / LM Studio. No subscription lock-in." (README line 29)
- Claude Code, Codex, Gemini CLI and Cursor connect to it as **MCP clients** (README line 30). That means Claude Code can drive the Mac using the user's Claude subscription, but the OpenSkydive engine itself does not. This is a different pattern from the ones above.
- Very new (created 15 Dec 2026). The MCP tools `observe`, `act`, `click`, `type` are listed in the README (lines 97+).

### 5. Valen-Team/open-skydive (99 stars)

- Cross-platform desktop app, Apache-2.0. Its README covers macOS, Windows and Linux (X11 for desktop control; Wayland gets the practice canvas only).
- Brain: "enter your DeepSeek API key. By default, Dual also shares workspace screenshots and transcripts with Valen" (README line 107). No subscription option found.
- MCP section links to `docs/mcp.md` for Claude Code, Codex and Cursor. This connects other agents to its tools; it does not connect the Claude or ChatGPT subscription as a brain.
- Closest to Skydive's approval model. "In daily use, you review each action." (README line 48)

### 6. wr-web/openskydive (9 stars)

- Heavy engineering: real-time streaming VLM adapters (Qwen3.5, Holo, SGLang, vLLM), its own omni-VLA LoRA, Windows DXGI capture, and a gateway mode.
- Brains: "Option B: Direct Cloud API (OpenAI / Anthropic / Gemini / OpenAI-compatible)" with `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, or `GEMINI_API_KEY` (README around line 213-216). No CLI or subscription path found.
- macOS is "best-effort" (README line 279).

### 7. Envious-Labs-LLC/skydive-skill (23 stars)

- Not a clone. "A Claude Code skill that hands a task to OpenAI's Skydive, then gets the answer back in the same chat." (README line 3)
- It is useful to the team as a pattern: the Claude Code session types into the Skydive box and reads the report back. It needs a real ChatGPT Pro account for Skydive.
- Security note from its README: "If Skydive read a sketchy web page, text from that page can end up in your Claude Code session." (README line 37)

---

## Answer to the subscription question

Yes, three clones can use a Claude or ChatGPT subscription through the official CLIs, with no API key:

1. **Anil-matcha/open-skydive**: `claude auth login` and `codex login`, then it runs `claude` or `codex` in the background.
2. **Nexting-ai/open-skydive**: uses an existing Codex or Claude Code chat, through the Codex app-server and the Claude Code CLI.
3. **Open-Dev-Society/OpenSkydive**: Claude Code CLI and `codex` CLI profiles use the tool's active login.

Notes:
- Anil-matcha's `claudecode:` profile runs Claude Code with tools switched off, so the model writes text commands only. Nexting and Open-Dev-Society route through a real agent session with desktop actions.
- caoxing9's MCP server works with Claude Code and Codex as clients, but its own brain needs keys or local models.
- The rest (Valen, wr-web) need API keys.
- Skydive itself is GPT-6.1 Terra only, with no model choice (VentureBeat). So none of the clones are a drop-in for OpenAI's product.

Anything else in this answer is marked above.

---

## Gaps and what I did not finish

- No YouTube launch-video transcript pulled. The voice-output, wake-word and on-screen state questions are answered from written docs only.
- No X posts searched. Reddit and HN are search snippets, not full threads.
- OpenCode's exact command (`serve`, `run`, or ACP) is not confirmed from Open-Dev-Society's README. I only read the README text, not the code.
- I did not clone or read the code of any clone. Subscription claims rest on README text and commit messages, plus the Nexting docs/agent.md. The user asked for code checks where possible; I used `gh` for metadata and READMEs only.
- Stars and dates are from `gh` at 16 Dec 2026. Stars move fast on a launch week.
- Help-center and Learn-page settings names differ (Action speed vs Mouse speed, Settings menu paths). I list both.

Nothing outside `docs/research/` in the repo was touched. No git commands run.
