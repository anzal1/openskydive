#!/usr/bin/env python3
"""openskydive STT engine: Qwen3-ASR (or Whisper) on MLX, behind a JSON line protocol.

Protocol (one JSON object per line, UTF-8, over stdin and stdout):
  engine -> host  {"ready": true, "model": "<path>"}            once, after the model is loaded
  host -> engine  {"id": N, "pcm": "<base64 of 16 kHz mono i16le>"}
  engine -> host  {"id": N, "text": "...", "ms": 123}           or {"id": N, "error": "..."}
Anything else on stdout would corrupt the stream, so library noise goes to stderr.

No network: HF_HUB_OFFLINE is forced on and only a local snapshot directory is loaded.
"""
import base64, json, os, sys, time

os.environ["HF_HUB_OFFLINE"] = "1"
os.environ["TRANSFORMERS_OFFLINE"] = "1"

def out(obj):
    sys.stdout.write(json.dumps(obj, ensure_ascii=False) + "\n")
    sys.stdout.flush()

def main():
    if len(sys.argv) < 2:
        print("usage: mlx_engine.py <local model dir>", file=sys.stderr)
        return 2
    real_stdout, sys.stdout = sys.stdout, sys.stderr  # keep library prints off the protocol stream
    import numpy as np
    from mlx_audio.stt.utils import load_model
    sys.stdout = real_stdout
    path = sys.argv[1]
    model = load_model(path)
    # Warm the graph once so the first real request does not pay for compilation.
    model.generate(np.zeros(8000, dtype=np.float32), max_tokens=8)
    out({"ready": True, "model": path})
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            req = json.loads(line)
            pcm = np.frombuffer(base64.b64decode(req["pcm"]), dtype="<i2").astype(np.float32) / 32768.0
            t0 = time.perf_counter()
            sys.stdout = sys.stderr
            res = model.generate(pcm, max_tokens=128, language="English")
            sys.stdout = real_stdout
            out({"id": req["id"], "text": res.text.strip(), "ms": int((time.perf_counter() - t0) * 1000)})
        except Exception as e:  # report and keep serving
            sys.stdout = real_stdout
            out({"id": req.get("id", -1) if isinstance(req, dict) else -1, "error": str(e)[:300]})
    return 0

if __name__ == "__main__":
    sys.exit(main())
