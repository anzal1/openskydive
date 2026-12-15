# openskydive Linux sandbox: a light Linux desktop an agent can see and drive

Xvfb 1280x800 + openbox + real GTK apps (mousepad, galculator, a yad contact form), with the
AT-SPI accessibility bus on. A small HTTP agent on :7700 exposes the accessibility tree and
input, so a desktop agent never touches the host Mac. A human can watch through noVNC.

## Build and run

```bash
cd src/hosts/linux-sandbox
nice -n 10 docker build --platform linux/arm64 -t openskydive-sandbox .

docker run -d --name openskydive-sandbox --cpus 2 --memory 2g \
  -p 127.0.0.1:6080:6080 -p 127.0.0.1:7700:7700 \
  -v "$PWD/out:/out" openskydive-sandbox
```

Watch: <http://localhost:6080/vnc.html?autoconnect=1&resize=scale>

Stop: `docker rm -f openskydive-sandbox`

## Smoke test

```bash
python3 smoke.py          # starts its own container, runs, removes it
python3 smoke.py --keep   # leave it running so you can watch
```

It launches mousepad, reads `/scene`, types "hello from the sandbox" through `/act`, reads
`/scene` again and checks the value, saves `out/smoke.png`, records a 2 second clip, drives
galculator (7 + 3 = 10) and opens the form, then prints median `/scene` and `/act` timings.

## API (port 7700)

| Call | What |
|---|---|
| `GET /scene` | Flat list of visible interactive elements: `ref`, `role`, `name`, `app`, `bounds` [x,y,w,h], `value` (text fields, spin/value widgets), `focused`, `disabled`. Refs (`e12`) stay the same while the element keeps its place in the app's tree. Hidden subtrees (closed menus, other tabs) are skipped. |
| `POST /act` `{"op":"launch","app":"mousepad"}` | Apps: `mousepad`, `galculator`, `form`, or any binary on PATH. Returns once the app shows in AT-SPI. |
| `POST /act` `{"op":"click","ref":"e7"}` | AT-SPI action if the element has one, else xdotool click at its centre. `via` in the reply says which. |
| `POST /act` `{"op":"type","ref":"e7","text":"..."}` | AT-SPI EditableText (replaces contents) if available, else focus + xdotool type. Without `ref`, xdotool types into the focused window. |
| `POST /act` `{"op":"key","keys":"ctrl+s"}` | xdotool key combo (space separated for several). Optional `ref` clicks it first. |
| `GET /screenshot` | PNG of the display. |
| `POST /record/start`, `POST /record/stop` | ffmpeg x11grab at 15 fps to `out/rec-<time>.mp4`. |

All `/act` replies are `{ok, ms, ...}`; failures carry `error`.

```bash
curl -s localhost:7700/scene
curl -s -XPOST localhost:7700/act -d '{"op":"launch","app":"mousepad"}'
curl -s localhost:7700/screenshot -o shot.png
```

## Notes

- Ports bind to 127.0.0.1 on the host. No password on VNC, so keep it that way.
- The container runs as root, so mousepad shows a "using the root account" banner. It sits
  above the text area and does not change the scene.
- Menus are listed as `menu` items; open one with a click, then read `/scene` again for its items.
