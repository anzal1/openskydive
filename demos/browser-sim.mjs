// Demo: three scenes on the browser sandbox desktop, recorded to media/.
// Run: OSD_BRAIN=vertex OSD_GCP_PROJECT=<your-project> node demos/browser-sim.mjs
import { chromium } from 'playwright';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { Controller } from '../src/controller.mjs';
import { createBrain } from '../src/brains/openai-compatible.mjs';

const sleep = ms => new Promise(r => setTimeout(r, ms));
const brain = createBrain();
const browser = await chromium.launch(process.env.CHROME ? { executablePath: process.env.CHROME } : {});
const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 },
  recordVideo: { dir: fileURLToPath(new URL('../media/raw', import.meta.url)), size: { width: 1280, height: 800 } } });
const page = await ctx.newPage();
const host = { call: (fn, ...a) => page.evaluate(([fn, a]) => window.__desk[fn](...a), [fn, a]) };
const c = new Controller(host, brain);
await page.exposeFunction('onTakeover', t => c.takeover(t));
await page.goto(pathToFileURL(fileURLToPath(new URL('../src/hosts/browser-sim/desk.html', import.meta.url))).href);
await host.call('brainName', `${brain.model} (${brain.kind})`);
await sleep(800);

await c.log('── 1  reflex + early start', 'b');
await c.listen('open notes and make a shopping list with eggs milk bread and coffee'.split(' '), { specAt: [7] });
await sleep(1600); await host.call('reset');

await c.log('── 2  correction mid-sentence', 'b');
await c.listen(['email', 'Sam', 'saying', 'the', 'demo', 'works', 'and', 'we', 'ship', 'Friday', '…', 'actually', 'send', 'it', 'to', 'Priya', 'instead'], { specAt: [9] });
await sleep(2200); await host.call('reset');

await c.log('── 3  you grab the mouse', 'b');
await c.listen('open notes and write a long trip plan for Goa with flights hotels beaches food and a day by day schedule for a week'.split(' '),
  { onWord: i => i === 23 && sleep(2600).then(() => page.mouse.move(640, 400, { steps: 6 })) });
await sleep(400); await page.mouse.move(700, 420, { steps: 4 }); await sleep(2500);

const s = brain.stats, cost = s.tokensIn / 1e6 * 0.30 + s.tokensOut / 1e6 * 1.20;
await c.log(`brain calls ${s.calls} · tokens in ${s.tokensIn} out ${s.tokensOut} · ~$${cost.toFixed(4)} at DeepSeek V4.1 Flash prices`, 'b');
await sleep(2500);
await ctx.close(); await browser.close();
