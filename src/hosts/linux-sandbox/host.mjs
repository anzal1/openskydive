// Host adapter for the Linux sandbox desktop (Docker + AT-SPI). Talks to the sandbox's HTTP agent.
// The sandbox has no on-screen overlay yet, so overlay calls only print to the console.
const APPS = { mousepad: 'Text editor', galculator: 'Calculator', form: 'Contact form' };
const APP_ALIAS = { yad: 'form' }; // the AT-SPI app name differs from the launcher name

export function linuxSandboxHost(base = process.env.OSD_SANDBOX_URL || 'http://127.0.0.1:7700') {
  const get = p => fetch(base + p).then(r => r.json());
  const act = body => fetch(base + '/act', { method: 'POST', body: JSON.stringify(body) }).then(r => r.json());
  let last = [];
  const scene = async () => {
    const els = (await get('/scene')).map(e => ({ ...e, app: APP_ALIAS[e.app] || e.app }));
    last = els;
    const running = new Set(els.map(e => e.app));
    const launchers = Object.entries(APPS).filter(([a]) => !running.has(a))
      .map(([a, label]) => ({ ref: 'app:' + a, role: 'button', label: `${label} (${a}) icon in dock` }));
    return [...els.map(({ ref, role, name, app, value }) => ({ ref, role, label: name, app, ...(value !== undefined && { value }) })), ...launchers];
  };
  const find = ref => last.find(e => e.ref === ref);
  const calls = {
    scene,
    async exists(ref) { if (ref.startsWith('app:')) return true; await scene(); return !!find(ref); },
    risk(ref) { const n = (find(ref)?.name || '').toLowerCase(); return /^(send|ok|submit|delete|pay)$/.test(n) ? 'send' : null; },
    opensApp: ref => ref.startsWith('app:'),
    async click(ref) {
      if (!ref.startsWith('app:')) return act({ op: 'click', ref });
      const app = ref.slice(4); await scene();
      return last.some(e => e.app === app) ? { ok: true, already: true } : act({ op: 'launch', app }); // launching is idempotent
    },
    async getValue(ref) { await scene(); return find(ref)?.value ?? ''; },
    setValue: (ref, text) => act({ op: 'type', ref, text }),
    reflexes: () => [
      { pattern: '^(open )?(the )?(text )?editor$', ref: 'app:mousepad' },
      { pattern: '^(open )?(the )?calculator$', ref: 'app:galculator' },
    ],
    sendSummary: () => 'the form',
    now: () => performance.now(),
    record: on => fetch(base + (on ? '/record/start' : '/record/stop'), { method: 'POST' }).then(r => r.json()),
  };
  const overlay = new Set(['orb', 'caption', 'outline', 'hideOutline', 'stage', 'unstage', 'hud', 'brainName', 'reset']);
  return { call: (fn, ...a) => (calls[fn] ? calls[fn](...a) : overlay.has(fn) ? null : Promise.reject(new Error('host has no ' + fn))) };
}
