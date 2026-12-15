#!/usr/bin/env python3
"""Host agent: a tiny HTTP API over AT-SPI + xdotool so a desktop agent can see and drive the sandbox.

GET  /scene            flat list of visible interactive elements
POST /act              {op: launch|click|type|key, ref?, app?, text?, keys?}
GET  /screenshot       PNG of the display
POST /record/start     start ffmpeg x11grab to /out/rec-<ts>.mp4
POST /record/stop      stop it, returns the file
GET  /health
"""
import json
import os
import shutil
import signal
import subprocess
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import pyatspi

PORT = int(os.environ.get("AGENT_PORT", "7700"))
DISPLAY = os.environ.get("DISPLAY", ":99")
OUT = "/out"
GEOM = os.environ.get("SCREEN", "1280x800x24").rsplit("x", 1)[0]

APPS = {
    "mousepad": ["mousepad"],
    "galculator": ["galculator"],
    "form": ["yad", "--form", "--title=Contact form", "--text=Contact us",
             "--field=Name", "--field=Email", "--field=Password:H",
             "--field=Plan:CB", "--field=Subscribe:CHK",
             "", "", "", "Free!Pro!Team", "FALSE"],
}

INTERACTIVE = {
    "push button", "toggle button", "check box", "radio button", "menu item",
    "check menu item", "radio menu item", "combo box", "page tab", "spin button",
    "slider", "text", "entry", "password text", "terminal", "link", "list item",
    "tree item", "table cell", "scroll bar", "switch", "tool bar button",
}
TEXTY = {"text", "entry", "password text", "terminal"}
MAX_DEPTH = 30

LOCK = threading.RLock()  # AT-SPI calls are serialised
REFS = {}      # stable key -> ref
OBJS = {}      # ref -> accessible
_counter = [0]


def _ref_for(key):
    r = REFS.get(key)
    if r is None:
        _counter[0] += 1
        r = "e%d" % _counter[0]
        REFS[key] = r
    return r


def _states(acc):
    try:
        return acc.getState()
    except Exception:
        return None


def _value(acc, role):
    try:
        if role in TEXTY or acc.queryText is not None and "Text" in _ifaces(acc):
            t = acc.queryText()
            n = t.characterCount
            if n:
                return t.getText(0, min(n, 500))
            return ""
    except Exception:
        pass
    try:
        if "Value" in _ifaces(acc):
            return str(acc.queryValue().currentValue)
    except Exception:
        pass
    return None


def _ifaces(acc):
    try:
        return set(acc.get_interfaces()) if hasattr(acc, "get_interfaces") else set()
    except Exception:
        return set()


def build_scene():
    """Walk all apps, return (items, objs)."""
    items = []
    OBJS.clear()
    desktop = pyatspi.Registry.getDesktop(0)
    for ai in range(desktop.childCount):
        try:
            app = desktop.getChildAtIndex(ai)
            if app is None:
                continue
            app_name = app.name or "?"
            pid = 0
            try:
                pid = app.get_process_id()
            except Exception:
                pass
        except Exception:
            continue
        stack = [(app, (), 0)]
        while stack:
            acc, path, depth = stack.pop()
            try:
                st = _states(acc)
                if st is None:
                    continue
                showing = st.contains(pyatspi.STATE_SHOWING)
                if acc is not app and not showing:
                    continue  # prune hidden subtrees (closed menus, other tabs)
                role = acc.getRoleName()
                ifs = _ifaces(acc) if acc is not app else set()
                interactive = role in INTERACTIVE or (
                    "Action" in ifs and role not in ("label", "filler", "panel", "frame", "window", "dialog", "application"))
                if "EditableText" in ifs and st.contains(pyatspi.STATE_EDITABLE):
                    interactive = True
                if interactive and acc is not app:
                    comp = acc.queryComponent()
                    x, y, w, h = comp.getExtents(pyatspi.DESKTOP_COORDS)
                    if w > 0 and h > 0:
                        key = (app_name, pid, path, role)
                        ref = _ref_for(key)
                        OBJS[ref] = acc
                        it = {"ref": ref, "role": role, "name": (acc.name or "")[:80],
                              "app": app_name, "bounds": [x, y, w, h]}
                        v = _value(acc, role) if (role in TEXTY or "Text" in ifs or "Value" in ifs) else None
                        if v is not None:
                            it["value"] = v
                        if st.contains(pyatspi.STATE_FOCUSED):
                            it["focused"] = True
                        if not st.contains(pyatspi.STATE_ENABLED):
                            it["disabled"] = True
                        items.append(it)
                if depth < MAX_DEPTH:
                    n = acc.childCount
                    for i in range(n - 1, -1, -1):
                        c = acc.getChildAtIndex(i)
                        if c is not None:
                            stack.append((c, path + (i,), depth + 1))
            except Exception:
                continue
    # stack pops reversed children first, restore reading order by app then y/x
    items.sort(key=lambda e: (e["app"], e["bounds"][1], e["bounds"][0]))
    return items


def scene():
    with LOCK:
        return build_scene()


def find(ref):
    with LOCK:
        acc = OBJS.get(ref)
        if acc is None:
            build_scene()
            acc = OBJS.get(ref)
        return acc


def run(cmd, **kw):
    return subprocess.run(cmd, check=True, capture_output=True, **kw)


def centre(acc):
    x, y, w, h = acc.queryComponent().getExtents(pyatspi.DESKTOP_COORDS)
    return x + w // 2, y + h // 2


def xclick(acc):
    cx, cy = centre(acc)
    run(["xdotool", "mousemove", str(cx), str(cy), "click", "1"])


def op_launch(body):
    name = (body.get("app") or "").strip()
    cmd = APPS.get(name.lower()) or ([shutil.which(name)] if shutil.which(name) else None)
    if not cmd:
        return {"ok": False, "error": "unknown app %r; known: %s" % (name, sorted(APPS))}
    subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                     start_new_session=True)
    # wait until the app shows something on screen
    want = {name.lower(), os.path.basename(cmd[0]).lower()}
    deadline = time.time() + 10
    while time.time() < deadline:
        time.sleep(0.15)
        with LOCK:
            if any(w in e["app"].lower() for e in build_scene() for w in want):
                return {"ok": True}
    return {"ok": True, "warning": "app not visible in AT-SPI after 10s"}


def op_click(body):
    acc = find(body.get("ref"))
    if acc is None:
        return {"ok": False, "error": "unknown ref"}
    via = "xdotool"
    with LOCK:
        try:
            role = acc.getRoleName()
            if role not in TEXTY and "Action" in _ifaces(acc):
                a = acc.queryAction()
                if a.nActions > 0 and a.doAction(0):
                    via = "atspi"
        except Exception:
            pass
    if via == "xdotool":
        xclick(acc)
    return {"ok": True, "via": via}


def op_type(body):
    text = body.get("text", "")
    ref = body.get("ref")
    if ref:
        acc = find(ref)
        if acc is None:
            return {"ok": False, "error": "unknown ref"}
        with LOCK:
            try:
                if "EditableText" in _ifaces(acc):
                    if acc.queryEditableText().setTextContents(text):
                        return {"ok": True, "via": "atspi"}
            except Exception:
                pass
        xclick(acc)  # focus, then keyboard
        time.sleep(0.05)
    run(["xdotool", "type", "--delay", "12", "--", text])
    return {"ok": True, "via": "xdotool"}


def op_key(body):
    keys = body.get("keys", "")
    if not keys:
        return {"ok": False, "error": "keys required"}
    if body.get("ref"):
        acc = find(body["ref"])
        if acc is not None:
            xclick(acc)
    run(["xdotool", "key", "--clearmodifiers"] + keys.split())
    return {"ok": True}


OPS = {"launch": op_launch, "click": op_click, "type": op_type, "key": op_key}

REC = {"proc": None, "file": None}


def rec_start():
    if REC["proc"] and REC["proc"].poll() is None:
        return {"ok": False, "error": "already recording", "file": REC["file"]}
    os.makedirs(OUT, exist_ok=True)
    f = "%s/rec-%s.mp4" % (OUT, time.strftime("%Y%m%d-%H%M%S"))
    REC["proc"] = subprocess.Popen(
        ["ffmpeg", "-y", "-loglevel", "error", "-f", "x11grab", "-framerate", "15",
         "-video_size", GEOM, "-i", DISPLAY, "-c:v", "libx264", "-preset", "ultrafast",
         "-pix_fmt", "yuv420p", "-movflags", "+faststart", f],
        stdin=subprocess.PIPE)
    REC["file"] = f
    return {"ok": True, "file": f}


def rec_stop():
    p = REC["proc"]
    if not p or p.poll() is not None:
        return {"ok": False, "error": "not recording"}
    try:
        p.stdin.write(b"q")
        p.stdin.flush()
    except Exception:
        p.send_signal(signal.SIGINT)
    try:
        p.wait(timeout=15)
    except subprocess.TimeoutExpired:
        p.kill()
    f = REC["file"]
    REC["proc"] = None
    return {"ok": True, "file": f, "bytes": os.path.getsize(f) if os.path.exists(f) else 0}


def screenshot():
    r = run(["ffmpeg", "-loglevel", "error", "-f", "x11grab", "-video_size", GEOM,
             "-i", DISPLAY, "-frames:v", "1", "-f", "image2pipe", "-c:v", "png", "-"])
    return r.stdout


class H(BaseHTTPRequestHandler):
    server_version = "sandbox-agent/1"

    def log_message(self, *a):
        pass

    def _send(self, code, body, ctype="application/json"):
        if not isinstance(body, (bytes, bytearray)):
            body = json.dumps(body, separators=(",", ":")).encode()
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        try:
            if self.path == "/scene":
                self._send(200, scene())
            elif self.path == "/screenshot":
                self._send(200, screenshot(), "image/png")
            elif self.path == "/health":
                self._send(200, {"ok": True})
            else:
                self._send(404, {"ok": False, "error": "not found"})
        except Exception as e:
            self._send(500, {"ok": False, "error": repr(e)})

    def do_POST(self):
        try:
            n = int(self.headers.get("Content-Length") or 0)
            body = json.loads(self.rfile.read(n) or b"{}") if n else {}
            if self.path == "/act":
                t0 = time.perf_counter()
                fn = OPS.get(body.get("op"))
                res = fn(body) if fn else {"ok": False, "error": "op must be one of %s" % list(OPS)}
                res["ms"] = round((time.perf_counter() - t0) * 1000, 1)
                self._send(200 if res.get("ok") else 400, res)
            elif self.path == "/record/start":
                self._send(200, rec_start())
            elif self.path == "/record/stop":
                self._send(200, rec_stop())
            else:
                self._send(404, {"ok": False, "error": "not found"})
        except subprocess.CalledProcessError as e:
            self._send(500, {"ok": False, "error": (e.stderr or b"").decode()[-300:] or repr(e)})
        except Exception as e:
            self._send(500, {"ok": False, "error": repr(e)})


if __name__ == "__main__":
    ThreadingHTTPServer(("0.0.0.0", PORT), H).serve_forever()
