# Overlay design

Approved reference: `overlay.html` (open in a browser), screenshot `overlay-1440.png`.

- One dark surface ("island") at the bottom centre that changes shape with the agent's state: Listening, Acting, Waiting on you (staged), Done (with Undo), Paused (you're driving).
- A solid 2px amber ring with a 3px gap around the exact element about to be pressed, plus a small amber label. Blue while acting, amber while waiting.
- Look: Vercel toolbar and Linear command menu. Geist for words, Geist Mono only for numbers (tabular). Island: rgba(10,10,10,0.84) with blur(24px) saturate(180%), 1px white 8% hairline, top highlight, layered shadow. Radius 22 compact, 20 expanded.
- Colour: neutral greys; blue #3d8bff acting, amber #ffb224 staged, green #45d483 done. State always also has words.
- Motion (Emil Kowalski, Apple): enter from scale 0.96 + opacity over 180 ms cubic-bezier(0.23,1,0.32,1), exit 120 ms, buttons scale 0.97 on press, staged countdown drains linearly along the bottom edge, nothing animates on keyboard actions, reduced motion is opacity only, reduced transparency is solid.
