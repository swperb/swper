#!/usr/bin/env node
// Saves pictures of the first-run screens from a served UI preview (tests/ui_preview/make.sh),
// driving headless Chrome over its DevTools protocol. No dependencies (Node 22+, Google Chrome).
//   node tests/ui_preview/shoot.cjs http://127.0.0.1:8790 OUT_DIR [--old] [--only name]
// Each shot loads index.html?screen=..., optionally types a question and waits for the answer.
// The "bar" shots load index.html?bar=1 (the quick bar) and keep only the bar in the picture.
// "found" and "notfound" ask the model the preview points at, so they need its server running.
const { spawn } = require('child_process');
const fs = require('fs');
const os = require('os');
const path = require('path');

const [base, out] = process.argv.slice(2);
const old = process.argv.includes('--old');
const only = (i => i > 0 ? process.argv[i + 1] : '')(process.argv.indexOf('--only'));
if (!base || !out) { console.error('usage: shoot.cjs BASE_URL OUT_DIR [--old] [--only name]'); process.exit(1); }
const CHROME = process.env.CHROME || '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';

// name, screen, what to do on the page, and what to wait for before the picture.
const SHOTS = [
  { name: 'setup', screen: 'setup', wait: 1500 },
  { name: 'first-screen', screen: '', wait: 1500 },
  { name: 'small-mac', screen: 'small', wait: 2000 },
  { name: 'intel-mac', screen: 'intel', wait: 1500 },
  { name: 'found', screen: '', ask: 'where is my lease?', until: 'done' },
  { name: 'not-found', screen: '', ask: 'find my car insurance policy', until: 'done' },
  { name: 'vague', screen: '', ask: 'find my photo', until: 'ask' },
  // The quick bar (Option+Space): index.html?bar=1, shot at the bar's own size.
  { name: 'bar', bar: true, wait: 1500 },
  { name: 'bar-found', bar: true, ask: 'where is my lease?' },
];

const sleep = ms => new Promise(r => setTimeout(r, ms));

async function main() {
  fs.mkdirSync(out, { recursive: true });
  const port = 9300 + Math.floor(Math.random() * 500);
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'swper-shoot-'));
  const chrome = spawn(CHROME, ['--headless=new', `--remote-debugging-port=${port}`, `--user-data-dir=${profile}`,
    '--window-size=1200,820', '--hide-scrollbars', '--no-first-run', 'about:blank'], { stdio: 'ignore' });
  try {
    let tabs;
    for (let i = 0; i < 50; i++) { try { tabs = await (await fetch(`http://127.0.0.1:${port}/json`)).json(); break; } catch (_) { await sleep(200); } }
    const ws = new WebSocket(tabs.find(t => t.type === 'page').webSocketDebuggerUrl);
    await new Promise(r => ws.addEventListener('open', r, { once: true }));
    let id = 0; const pending = new Map();
    ws.addEventListener('message', e => { const m = JSON.parse(e.data); if (m.id && pending.has(m.id)) { pending.get(m.id)(m); pending.delete(m.id); } });
    const send = (method, params = {}) => new Promise(r => { const n = ++id; pending.set(n, r); ws.send(JSON.stringify({ id: n, method, params })); });
    const evaluate = async expr => (await send('Runtime.evaluate', { expression: expr, awaitPromise: true, returnByValue: true })).result?.result?.value;
    await send('Page.enable');
    await send('Emulation.setDeviceMetricsOverride', { width: 1200, height: 820, deviceScaleFactor: 2, mobile: false });
    for (const s of SHOTS) {
      if (only && s.name !== only) continue;
      const url = `${base}/index.html?${new URLSearchParams({ screen: s.screen || '', ...(old ? { old: '1' } : {}), ...(s.bar ? { bar: '1' } : {}) })}`;
      await send('Emulation.setDeviceMetricsOverride', { width: s.bar ? 640 : 1200, height: s.bar ? 460 : 820, deviceScaleFactor: 2, mobile: false });
      // A fresh start each time: no saved chat, no "seen it already" notes.
      // localStorage belongs to the page's origin, so clear it there, then load again.
      await send('Page.navigate', { url }); await sleep(500);
      await evaluate(`try { localStorage.clear() } catch (_) {}`);
      await send('Page.reload', { ignoreCache: true }); await sleep(s.wait || 2500);
      if (s.ask && s.bar) {
        await evaluate(`(() => { const t = document.getElementById('barInput'); t.value = ${JSON.stringify(s.ask)}; t.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })); })()`);
        const t0 = Date.now();
        await sleep(1000);
        while (await evaluate(`document.body.classList.contains('bar-busy')`)) {
          if (Date.now() - t0 > 240000) { console.error(`${s.name}: still waiting after 4 minutes`); break; }
          await sleep(1000);
        }
        await sleep(1200);
      } else if (s.ask) {
        await evaluate(`(() => { const t = document.getElementById('input'); t.value = ${JSON.stringify(s.ask)}; document.getElementById('send').click(); })()`);
        const t0 = Date.now();
        for (;;) {
          await sleep(1000);
          const st = await evaluate(`({ busy: !document.getElementById('stop').classList.contains('hidden'), ask: !!document.querySelector('.card.ask:not(.done)') })`);
          if (st.ask || !st.busy) break;
          if (Date.now() - t0 > 240000) { console.error(`${s.name}: still waiting after 4 minutes`); break; }
        }
        await sleep(1200);   // thumbnails and the closing lines
      }
      // The bar: just the window, as tall as the page asked the host to make it.
      const clip = s.bar ? await evaluate(`(() => { const r = document.getElementById('bar').getBoundingClientRect(); return { x: 0, y: 0, width: 640, height: Math.ceil(r.height), scale: 1 }; })()`) : null;
      const shot = await send('Page.captureScreenshot', { format: 'png', ...(clip ? { clip } : {}) });
      const file = path.join(out, `${s.name}.png`);
      fs.writeFileSync(file, Buffer.from(shot.result.data, 'base64'));
      console.log(file);
    }
    ws.close();
  } finally {
    chrome.kill();
    await new Promise(r => chrome.once('exit', r));
    try { fs.rmSync(profile, { recursive: true, force: true }); } catch (_) {}
  }
}
main().catch(e => { console.error(e); process.exit(1); });
