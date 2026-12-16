# Small computer-use models for a local grounding layer in openskydive

Research date: 2026-12-16. Time box: 15 minutes, so this is a first pass. Model cards and papers were read through the TinyFish search and fetch tools. No weights or datasets were downloaded.

## Bottom line

- No model I checked gives tens of milliseconds per screenshot on a Mac while staying under 1 GB. Every vision-language model here is reported in seconds per request on CPU or laptop GPU. The fast path has to be deterministic (accessibility tree lookup first), with a model only as fallback.
- The best small grounding numbers found so far are for SmolVLM2-500M-GUI-Grounding (about 0.5B, 80.0 on ScreenSpot-v2 with one pass). Its license is not yet confirmed from the card text I read.
- Holo-3.1-0.8B (H Company, Apache 2.0, released 2026-09-28) is the cleanest license match. Its grounding numbers were not in the text I could read, so they are unverified.
- Vocaela-2-500M is CC BY-NC-SA 4.0, which bars commercial use. Do not ship it unless the license is changed or it is cleared.
- Not yet covered: accessibility-tree-only small models, Android-specific small models beyond the notes below, and Rust runtime benchmarks. These need a second pass.

## Shortlist (ranked)

### 1. SmolVLM2-500M-GUI-Grounding (avinash2468)

- Size: 0.5B params, about 1 GB in BF16. A 4-bit build would be roughly 300 MB (estimate, not measured).
- Base: SmolVLM2-500M-Video-Instruct, which builds on SmolLM2-360M. Fine-tuned for screenshot plus instruction to click point.
- License: not confirmed in the card text I read. Check the license field before any use.
- Benchmarks (self-reported, from the model card):
  - ScreenSpot-v2: 80.0 (1 pass), 76.6 (12 passes)
  - ScreenSpot-Pro: 21.7 (1 pass), 40.5 (4 passes), 43.9 (12 passes)
  - OSWorld-G (510 items): 39.4 (1 pass), 49.2 (12 passes)
  - A 256M sibling scores 74.8 / 14.3 / 33.3 at one pass.
- Runtime: transformers in the card. A GGUF or MLX build is not confirmed. Rust options: candle or llama.cpp bindings, not verified for this architecture.
- Latency: not reported in the card. Multi-pass inference (4 or 12 passes) costs multiples of single-pass time. Single pass is the only reasonable setting for a fast layer.
- Last update: 2026-11-12.
- OS coverage: trained on web, desktop and mobile screenshots (OSWorld-G is Linux desktop; ScreenSpot-v2 covers mobile, web and desktop).

### 2. Holo-3.1-0.8B (H Company)

- Size: 1B params (safetensors), about 2 GB in BF16. Quantized builds exist; the card lists GGUF builds (8 quantized models on the Hub page). A Q4 build would be well under 1 GB (estimate).
- License: Apache 2.0, same as its base, Qwen3.5-0.8B.
- Scope: web, desktop and mobile computer use, with native function calling. The family is 0.8B, 4B, 9B and 35B-A3B.
- Benchmarks: the family card shows a results table, but the numbers did not come through in the text I could read. Unverified. Recheck the card or the H Company blog (hcompany.ai/holo3.1) before relying on it.
- Runtime: transformers, vLLM, SGLang, Docker model runner, and GGUF for llama.cpp, Ollama and LM Studio.
- Latency: not reported in the card text I read. H Company markets it as local-first. Measure before use.
- Last update: 2026-09-28. Around 15k downloads last month.
- Caveat: a generalist agent model, not a pure grounder. It may be slower per call than a grounder. Test its grounding-only output.

### 3. OmniParser v2 (Microsoft), as the screen-parser layer

- What it is: not a point predictor. It finds interactable regions with a YOLO detector and captions each one with a Florence-2 base captioner. It is a complement to the accessibility tree for apps where the tree is empty (games, canvases, Electron without labels).
- Size: icon_detect (YOLOv9-E class, about 100 MB, estimate) plus icon_caption (Florence-2 base, roughly 0.23B params, about 0.5 GB in fp16, estimate). Total under 1 GB, so it fits the budget. Measure on disk before use.
- License: weights are MIT as of the July 2026 retrain (icon_detect_v3 and the caption models). The older Ultralytics-based detector is AGPL, so do not use the old file. The repo code is CC-BY-4.0 per its About section.
- Benchmarks: the card reports 39.6 average on ScreenSpot-Pro for OmniParser v2 with its pipeline.
- Latency (reported): 0.6 s per frame on an A100 and 0.8 s on a single RTX 4090. Far above tens of milliseconds. Run it only when the screen changes, and cache the parse.
- Runtime: PyTorch in the repo. ONNX or CoreML export is not verified. A Rust port would need candle or ort.
- Last update: retrain July 2026 (repo news), HF model card updated 2026-09-23.
- OS coverage: screenshots from any OS. The demo uses Windows 11 VM control; the parser itself is OS-agnostic.

## Other candidates checked (sized, mostly too big or blocked)

| Model | Params | License | Key numbers (self-reported) | Note |
|---|---|---|---|---|
| Vocaela-2-500M-1024R2 | 0.5B | CC BY-NC-SA 4.0 | AndroidControl-Low SR 72.74; GGUF Q8 on M1 Mac ~6.4 s per request | Non-commercial only. Share-alike on derivatives. Excluded from shortlist. |
| GUI-Actor-2B-Qwen2-VL (Microsoft) | 2B | MIT | ScreenSpot-Pro 36.7, ScreenSpot 86.5, ScreenSpot-v2 88.6 | Coordinate-free pointer head. About 4.4 GB in BF16. 4-bit is about 1.2 GB (estimate), at the edge of the budget. Strong candidate if the budget stretches to 1.2 GB. |
| GUI-Actor-3B-Qwen2.5-VL | 3B | MIT | ScreenSpot-Pro 42.2, ScreenSpot-v2 91.0 | Too big for the budget. |
| HuzzleWorld-1B / 2B / 3B (Huzzle Labs) | 1B to 3B | Proprietary (not confirmed open) | 1B: SS-Pro 55.6 single pass, 63.5 zoom; SS-v2 91.8. 2B: SS-Pro 61.7 single, 70.8 zoom | Leaderboard claims from vendor page. Weights availability not shown. Treat as unavailable until proven. |
| MAI-UI-2B (Tongyi-MAI) | 2B | not captured | SS-Pro 73.5 (with zoom), OSWorld-G 70.9, AndroidWorld 76.7 (family-level claim) | Too big (about 4 GB BF16). Mobile-focused. |
| DeskForge-Qwen3.5-4B (docling) | 4B | Apache 2.0 | MMBench-GUI 80.13 | Too big. |
| InnerZoom-4B (EMNLP 2026) | 4B | not captured | SS-Pro 66.2 average | Too big. |
| GroundGUI-8B (PrentisAI) | 8B (9B on Hub) | Apache 2.0 | SS-v2 95.2, SS-Pro 63.9, OSWorld-G 65.4 | Too big. |
| Sico-GUI-9B (Xylolabs) | 9B | not captured | Android agent, MLX 6-bit build | Too big. |

## Too big, for reference only

- GroundGUI-8B (PrentisAI, Apache 2.0): SS-v2 95.2, SS-Pro 63.9, OSWorld-G 65.4.
- MAI-UI-2B (Tongyi-MAI): SS-Pro 73.5, OSWorld-G 70.9. Strong 2B, but about 4 GB in BF16.
- UI-TARS-7B, Fara-7B, ShowUI-2B and similar: out of scope by size. Not checked in this pass.

## Runtime notes (Mac first)

- MLX: MLX-VLM runs many vision models on Apple silicon (guides from May and October 2026). Whether these small grounders have an MLX conversion is not confirmed. Check mlx-community on the Hub before assuming.
- llama.cpp: Vocaela and Holo3.1 both ship GGUF builds. Vocaela's card gives a CPU and laptop latency table for llama.cpp. Good route for a Rust host through llama.cpp bindings.
- CoreML and ONNX: nothing verified in this pass.
- Rust (candle, ort): not benchmarked. The YOLO part of OmniParser is the most portable piece for ort.

## Latency reality check

- Vocaela-2-500M, GGUF Q8, MacBook Air M1: about 6.4 s per request (its own table, end-to-end wall clock).
- OmniParser v2: 0.6 s per frame on A100, 0.8 s on RTX 4090 (card).
- None of these meets tens of milliseconds. A practical design: accessibility tree and label match first (microseconds); OmniParser-style parse only on screen change; a small grounder only for the leftover cases; one call per action.

## Proposed slot in openskydive

Input: accessibility tree plus screenshot. Output: element id or click point.

1. Tree match: search the accessibility tree by role, label and text. If one match is inside the frontmost window, return its center. No model call.
2. Parse: if the tree is empty or the match fails, run the OmniParser detector on the screenshot (cached by frame hash) to get candidate boxes and captions. Match the instruction to the captions.
3. Ground: if still ambiguous, run the grounder (SmolVLM2-500M-GUI-Grounding or Holo-3.1-0.8B, single pass) on the cropped region around the best candidate, and return the point.
4. Escalate: if confidence is low, send to the remote brain with the screenshot.

## Open items for the next pass

- Confirm the license field of SmolVLM2-500M-GUI-Grounding and of its base model.
- Get Holo-3.1-0.8B grounding numbers from the H Company blog or card.
- Measure on-disk sizes and real latency for two candidates on the Mac (the user's Mac, not the cloud), single pass, 1280x800 screenshot.
- Search accessibility-tree-based small models and Android-specific models (not covered here).
- Check whether an MLX or GGUF build exists for SmolVLM2-500M-GUI-Grounding.
- Recheck any Chinese or Korean-language vendor claims before use.
