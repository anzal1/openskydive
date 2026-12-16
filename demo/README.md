# openskydive demo: a Linux desktop in a browser tab

Status: work in progress. The desktop half works; the osd-app image build does not yet (see Known limits).

One command (when finished):

```sh
./demo/run.sh --brain fake          # no bridge needed
./demo/run.sh                       # openai-compatible brain at http://host.docker.internal:8787/v1
./demo/run.sh --url URL --model NAME
./demo/run.sh stop                  # stops and removes only the osd-demo container
```

It builds an image (Debian 13 slim: Xvnc, openbox, tint2 panel, picom, dbus, AT-SPI, noVNC, gedit,
GNOME Calculator, a file manager, Firefox ESR, and osd-app built with `--features linux`), runs it
with `--cpus 4 --memory 4g`, and prints `http://localhost:6080/vnc.html`.

Ctrl+Space opens the typing bar. If your Mac swallows it, use the Ask button in the panel.
`--brain fake` uses a small rule brain (`osd-app/src/demo_brain.rs`): `open gedit and type hello`,
`open calculator and type 6*7 and press return`, `click 7`, `scroll down 5`.

## Known limits

- **The image build is blocked on memory.** Compiling the `rune` crate needs more RAM than a default
  4 GB Colima VM has free when other containers run. rustc is killed (SIGKILL) at opt level 1, at
  opt level 0 with one job, and with 256 codegen units. It needs a VM with about 6 GB free, or a
  prebuilt osd-app binary (for example from a CI job).
- The overlay's software rendering (lavapipe through wgpu) is untested until the binary exists.
- Docker buildx must be installed for the cargo cache mount (`docker buildx version`).
