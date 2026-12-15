// The local controller. It owns time, perception, permissions and the hands; the brain only proposes.
// Any host (browser sandbox, Linux sandbox, macOS) implements the same small call surface:
//   scene() exists(ref) risk(ref) click(ref) getValue(ref) setValue(ref, v) opensApp(ref) reflexes()
//   sendSummary() now()  and overlay calls: orb() caption() outline() hideOutline() stage() unstage() hud()
const sleep = ms => new Promise(r => setTimeout(r, ms));
const now = () => performance.now();

export const SYSTEM = `You are the planner of a desktop agent. You see a compact list of on-screen elements (ref, role, label, value).
Reply ONLY with JSON lines, one action per line, no prose, no code fences:
{"op":"click","ref":"e1"}
{"op":"type","ref":"e3","text":"..."}   (replaces the field's whole value)
{"op":"done"}
Rules: use only refs that are on screen now. If the app you need is not open, click its dock icon first and then STOP (output done); you will be called again with the new screen.
Never redo an action already in history unless the user corrected it. If the user corrected something (e.g. "actually X"), fix that field.
Mode SPECULATIVE: the user is still talking. Only do safe, undoable steps: open the app they named, or fill a field whose full value they have already said (a name, an address). Never type text they are still dictating or composing; that waits for FINAL. Never click anything with risk "send". If nothing is safe yet, output done.
Mode FINAL: the user finished. Complete the request. Clicking a "send" button is allowed only if the user asked to send.
Keep text natural and short. Lists in note bodies: one item per line.`;

export class Controller {
  constructor(host, brain) { this.host = host; this.brain = brain; this.gen = 0; this.paused = false; this.history = []; this.ctrl = null; }
  d(fn, ...a) { return this.host.call(fn, ...a); }
  log(t, c) { console.log(t); return this.d('hud', t, c); }

  // Real user input always wins. Called by the host on any trusted (non-synthetic) input event.
  async takeover(tEvent) {
    if (this.paused) return;
    this.paused = true; this.gen++; this.ctrl?.abort();
    const tStop = await this.d('now');
    await this.d('hideOutline'); await this.d('unstage'); await this.d('orb', 'paused', 'You have control');
    await this.log(`TAKEOVER real input → agent halted in ${(tStop - tEvent).toFixed(1)} ms`, 'r');
  }

  // One brain pass. Actions fire as each JSON line closes; a newer generation cancels this one.
  async plan(utterance, mode) {
    const gen = ++this.gen; this.ctrl?.abort(); const ctrl = this.ctrl = new AbortController();
    let pass = 0, tFirstTok = null, tFirstAct = null; const t0 = now();
    while (pass++ < 3 && gen === this.gen && !this.paused) {
      const scene = await this.d('scene');
      const msgs = [{ role: 'system', content: SYSTEM }, { role: 'user', content:
        `Mode: ${mode}\nUser said: "${utterance}"\nHistory: ${JSON.stringify(this.history)}\nScreen: ${JSON.stringify(scene)}` }];
      await this.d('orb', 'thinking', mode === 'FINAL' ? 'Thinking' : 'Thinking (early)');
      let text = '', reopened = false, acted = false;
      try {
        for await (const delta of this.brain.stream(msgs, ctrl.signal)) {
          tFirstTok ??= now(); text += delta;
          let i;
          while ((i = text.indexOf('\n')) >= 0 || (text.trim().endsWith('}') && (i = text.length))) {
            const line = text.slice(0, i).trim(); text = text.slice(i + 1);
            if (!line.startsWith('{')) continue;
            let a; try { a = JSON.parse(line); } catch { text = line + '\n' + text; break; }
            if (gen !== this.gen || this.paused) return { aborted: true };
            if (a.op === 'done') break;
            const r = await this.fire(a, mode, gen);
            if (r) { acted = true; tFirstAct ??= this.tActStart; }
            if (r === 'opened') { reopened = true; break; }
            }
          if (reopened) break; // the screen changed under the rest of this reply: drop it and plan again
        }
      } catch (e) { if (e.name === 'AbortError') return { aborted: true }; throw e; }
      if (!reopened || !acted) break; // an app opened: plan again on the fresh screen
    }
    return { firstTok: tFirstTok && tFirstTok - t0, firstAct: tFirstAct && tFirstAct - t0 };
  }

  // Pre-fire check, intent outline, policy, then act.
  async fire(a, mode, gen) {
    for (let w = 0; w < 10 && !(await this.d('exists', a.ref)); w++) await sleep(30);
    if (!(await this.d('exists', a.ref))) { await this.log(`skip ${a.ref}: not on screen (stale target)`, 'y'); return null; }
    const risk = await this.d('risk', a.ref);
    if (risk === 'send' && mode !== 'FINAL') { await this.log('policy: blocked early send', 'y'); return null; }
    await this.d('orb', 'acting', 'Acting'); await this.d('outline', a.ref); await sleep(140);
    this.tActStart = now(); // first visible effect starts here, typing time not counted
    if (gen !== this.gen || this.paused) return null;
    if (a.op === 'click') {
      if (risk === 'send') {
        const summary = await this.d('sendSummary');
        await this.d('stage', a.ref, `Sending <b>${summary}</b> in 2s · say "no" or move the mouse to cancel`, 2000);
        await this.log(`policy: send STAGED (${summary}), 2 s countdown`, 'y');
        for (let k = 0; k < 20; k++) { await sleep(100); if (gen !== this.gen || this.paused) return null; }
        await this.d('unstage');
      }
      const opens = await this.d('opensApp', a.ref);
      await this.d('click', a.ref); this.history.push(a);
      await this.log(`click ${a.ref}${risk ? ' (sent)' : ''}`, 'g');
      if (opens) { await sleep(120); return 'opened'; }
    } else if (a.op === 'type') {
      const prev = await this.d('getValue', a.ref);
      if (prev && prev !== a.text) await this.log(`correct ${a.ref}: "${prev.slice(0, 20)}" → "${a.text.slice(0, 20)}"`, 'y');
      for (let k = 1; k <= a.text.length; k += 2) {
        if (gen !== this.gen || this.paused) return null;
        await this.d('setValue', a.ref, a.text.slice(0, k)); await sleep(16);
      }
      await this.d('setValue', a.ref, a.text);
      this.history = this.history.filter(h => !(h.op === 'type' && h.ref === a.ref)); this.history.push(a);
      await this.log(`type ${a.ref} "${a.text.slice(0, 26).replace(/\n/g, ' / ')}${a.text.length > 26 ? '…' : ''}"`, 'g');
    }
    await this.d('hideOutline');
    return 'ok';
  }

  // Feed a word stream (scripted here; streaming speech-to-text in a real host).
  async listen(words, { specAt = [], onWord } = {}) {
    this.paused = false; this.history = [];
    const reflexes = (await this.d('reflexes')).map(r => [new RegExp(r.pattern, 'i'), r.ref]);
    await this.d('orb', 'listening', 'Listening');
    const stable = []; let reflexed = false;
    for (let i = 0; i < words.length; i++) {
      const w = words[i];
      if (w === '…') { await sleep(650); continue; }
      stable.push(w); await this.d('caption', stable.join(' '), '');
      const head = stable.slice(0, 4).join(' ');
      for (const [re, ref] of reflexes) if (!reflexed && [1, 2, 3, 4].some(k => re.test(stable.slice(0, k).join(' ')))) {
        const t = now(); reflexed = true; await this.d('click', ref); this.history.push({ op: 'click', ref });
        await this.log(`REFLEX "${head}" → click ${ref} in ${(now() - t).toFixed(0)} ms, no model`, 'b');
      }
      if (specAt.includes(i)) {
        await this.log(`speculate on partial: "${stable.join(' ')}"`, 'b');
        this.plan(stable.join(' '), 'SPECULATIVE').then(r => r.firstAct && this.log(`early pass: first action ${r.firstAct.toFixed(0)} ms after its start`, 'b'));
      }
      onWord?.(i);
      await sleep(300);
    }
    if (this.paused) return;
    await this.log(`speech ended: "${stable.join(' ')}"`);
    const r = await this.plan(stable.join(' '), 'FINAL');
    if (r.aborted) return;
    await this.log(`last word → first token ${r.firstTok?.toFixed(0)} ms, → first action ${r.firstAct ? r.firstAct.toFixed(0) + ' ms' : 'none needed (already done early)'}`, 'g');
    await this.d('orb', 'listening', 'Done · listening');
  }
}
