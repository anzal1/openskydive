#!/usr/bin/env python3
"""End-to-end smoke test: start container, drive mousepad through the agent API, check, screenshot.

  python3 smoke.py            run, then stop and remove the container it started
  python3 smoke.py --keep     leave it running (watch at http://localhost:6080/vnc.html?autoconnect=1&resize=scale)
"""
import json
import os
import statistics
import subprocess
import sys
import time
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "out")
BASE = "http://127.0.0.1:7700"
IMAGE = os.environ.get("IMAGE", "openskydive-sandbox")
TEXT = "hello from the sandbox"


def call(path, body=None, raw=False):
    req = urllib.request.Request(BASE + path, data=None if body is None else json.dumps(body).encode(),
                                 headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=30) as r:
        data = r.read()
    return data if raw else json.loads(data)


def timed(fn, n=10):
    xs = []
    for _ in range(n):
        t = time.perf_counter()
        fn()
        xs.append((time.perf_counter() - t) * 1000)
    return statistics.median(xs)


def sh(*a):
    return subprocess.run(a, check=True, capture_output=True, text=True).stdout.strip()


def main():
    keep = "--keep" in sys.argv
    os.makedirs(OUT, exist_ok=True)
    cid = sh("docker", "run", "-d", "--cpus", "2", "--memory", "2g",
             "-p", "127.0.0.1:6080:6080", "-p", "127.0.0.1:7700:7700",
             "-v", OUT + ":/out", IMAGE)
    print("container", cid[:12])
    ok = False
    try:
        for _ in range(100):
            try:
                if call("/health").get("ok"):
                    break
            except Exception:
                time.sleep(0.2)
        else:
            raise SystemExit("agent never came up")
        time.sleep(3)
        mem = sh("docker", "stats", "--no-stream", "--format", "{{.MemUsage}}", cid)
        print("idle RAM (bare desktop, no apps):", mem)

        r = call("/act", {"op": "launch", "app": "mousepad"})
        print("launch:", r)
        assert r["ok"], r
        scene = call("/scene")
        area = next(e for e in scene if e["app"] == "mousepad" and e["role"] == "text")
        print("text area:", area)

        r = call("/act", {"op": "type", "ref": area["ref"], "text": TEXT})
        print("type:", r)
        assert r["ok"], r
        after = call("/scene")
        got = next(e for e in after if e["ref"] == area["ref"]).get("value")
        print("value now:", repr(got))
        assert got == TEXT, "text area value %r != %r" % (got, TEXT)

        shot = os.path.join(OUT, "smoke.png")
        with open(shot, "wb") as f:
            f.write(call("/screenshot", raw=True))
        print("screenshot:", shot)

        # recording sanity: 2s clip
        print("record:", call("/record/start", {}))
        time.sleep(2)
        print("record:", call("/record/stop", {}))

        # extra: galculator, 7 + 3 = through AT-SPI actions only
        print("launch:", call("/act", {"op": "launch", "app": "galculator"}))
        btn = {e["name"]: e["ref"] for e in call("/scene") if e["app"] == "galculator" and e["role"] == "toggle button"}
        for k in ("7", "+", "3", "="):
            assert call("/act", {"op": "click", "ref": btn[k]})["ok"]
        disp = next(e for e in call("/scene") if e["app"] == "galculator" and e["role"] == "text")
        print("galculator display:", disp.get("value"))
        assert disp.get("value") == "10", disp
        print("launch:", call("/act", {"op": "launch", "app": "form"}))

        ms_scene = timed(lambda: call("/scene"))
        ms_act = timed(lambda: call("/act", {"op": "type", "ref": area["ref"], "text": TEXT}))
        ms_act_x = timed(lambda: call("/act", {"op": "key", "keys": "ctrl+End"}))
        print("median /scene  (10 calls): %.1f ms" % ms_scene)
        print("median /act type via AT-SPI (10 calls): %.1f ms" % ms_act)
        print("median /act key via xdotool (10 calls): %.1f ms" % ms_act_x)
        print("elements in scene:", len(after))
        ok = True
        print("SMOKE PASS")
    finally:
        if keep and ok:
            print("left running:", cid[:12], "- watch: http://localhost:6080/vnc.html?autoconnect=1&resize=scale")
        else:
            subprocess.run(["docker", "rm", "-f", cid], capture_output=True)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
