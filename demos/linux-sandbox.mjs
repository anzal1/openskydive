// Demo: the same controller and brain driving real GTK apps in the Linux sandbox through AT-SPI.
// Start the sandbox first (see src/hosts/linux-sandbox/README.md), then:
//   OSD_BRAIN=vertex OSD_GCP_PROJECT=<your-project> node demos/linux-sandbox.mjs
import { Controller } from '../src/controller.mjs';
import { createBrain } from '../src/brains/openai-compatible.mjs';
import { linuxSandboxHost } from '../src/hosts/linux-sandbox/host.mjs';

const sleep = ms => new Promise(r => setTimeout(r, ms));
const host = linuxSandboxHost();
const brain = createBrain();
const c = new Controller(host, brain);

console.log(await host.call('record', true));
console.log('── 1  text editor: reflex opens it, the brain writes');
await c.listen('open the text editor and write a short packing list for a skydiving weekend'.split(' '), { specAt: [6] });
await sleep(1500);

console.log('── 2  calculator: the brain presses real buttons');
await c.listen('open the calculator and work out 12 times 8'.split(' '));
await sleep(1500);
const display = (await host.call('scene')).find(e => e.app === 'galculator' && e.role === 'text');
console.log('calculator display reads:', display?.value);

console.log('── 3  form: fill it, but the OK button is staged, not clicked early');
await c.listen(['fill', 'the', 'contact', 'form', 'for', 'Priya', 'Sharma', 'email', 'priya@example.com', 'and', 'submit', 'it'], { specAt: [6] });
await sleep(1500);
console.log(await host.call('record', false));
const s = brain.stats;
console.log(`brain calls ${s.calls} · tokens in ${s.tokensIn} out ${s.tokensOut} · ~$${(s.tokensIn / 1e6 * 0.30 + s.tokensOut / 1e6 * 1.20).toFixed(4)}`);
