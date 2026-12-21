#!/usr/bin/env node
// Pictures of the phone page (web/remote, served by desktop/src/remote.rs) at iPhone size, light
// and dark, with a stand-in Mac (remote-mock.js). Headless Chrome over its DevTools protocol, no
// dependencies (Node 22+, Google Chrome). No model needed.
//   node tests/ui_preview/shoot-remote.cjs OUT_DIR
const { spawn } = require('child_process');
const fs = require('fs');
const os = require('os');
const path = require('path');

const out = process.argv[2];
if (!out) { console.error('usage: shoot-remote.cjs OUT_DIR'); process.exit(1); }
const CHROME = process.env.CHROME || '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';
const SHOTS = ['working', 'ask', 'untrusted', 'handoff', 'helper', 'night', 'idle', 'away'];
const DARK = ['working', 'ask'];
const sleep = ms => new Promise(r => setTimeout(r, ms));

// The page as the Mac serves it, with the stand-in loaded first and paths made relative.
function build(dir) {
  const web = path.join(__dirname, '../../web/remote');
  fs.mkdirSync(dir, { recursive: true });
  for (const f of ['remote.js', 'remote.css', 'icon.svg']) fs.copyFileSync(path.join(web, f), path.join(dir, f));
  fs.copyFileSync(path.join(__dirname, 'remote-mock.js'), path.join(dir, 'remote-mock.js'));
  const html = fs.readFileSync(path.join(web, 'index.html'), 'utf8').replace(/\/remote\//g, '')
    .replace('<script src="remote.js"></script>', '<script src="remote-mock.js"></script><script src="remote.js"></script>');
  fs.writeFileSync(path.join(dir, 'index.html'), html);
}

async function main() {
  fs.mkdirSync(out, { recursive: true });
  const site = fs.mkdtempSync(path.join(os.tmpdir(), 'swper-remote-'));
  build(site);
  const port = 9300 + Math.floor(Math.random() * 500);
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'swper-shoot-'));
  const chrome = spawn(CHROME, ['--headless=new', `--remote-debugging-port=${port}`, `--user-data-dir=${profile}`, '--hide-scrollbars', '--no-first-run', '--allow-file-access-from-files', 'about:blank'], { stdio: 'ignore' });
  try {
    let tabs;
    for (let i = 0; i < 50; i++) { try { tabs = await (await fetch(`http://127.0.0.1:${port}/json`)).json(); break; } catch (_) { await sleep(200); } }
    const ws = new WebSocket(tabs.find(t => t.type === 'page').webSocketDebuggerUrl);
    await new Promise(r => ws.addEventListener('open', r, { once: true }));
    let id = 0; const pending = new Map();
    ws.addEventListener('message', e => { const m = JSON.parse(e.data); if (m.id && pending.has(m.id)) { pending.get(m.id)(m); pending.delete(m.id); } });
    const send = (method, params = {}) => new Promise(r => { const n = ++id; pending.set(n, r); ws.send(JSON.stringify({ id: n, method, params })); });
    await send('Page.enable');
    // An iPhone 15: 393 x 852 points, 3x.
    await send('Emulation.setDeviceMetricsOverride', { width: 393, height: 852, deviceScaleFactor: 3, mobile: true });
    const shots = [...SHOTS.map(s => [s, 'light']), ...DARK.map(s => [s, 'dark'])];
    for (const [s, scheme] of shots) {
      await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: scheme }] });
      await send('Page.navigate', { url: 'file://' + path.join(site, 'index.html') + '?screen=' + s }); await sleep(700);
      const shot = await send('Page.captureScreenshot', { format: 'png' });
      const file = path.join(out, `remote-${s}${scheme === 'dark' ? '-dark' : ''}.png`);
      fs.writeFileSync(file, Buffer.from(shot.result.data, 'base64'));
      console.log(file);
    }
    ws.close();
  } finally {
    chrome.kill();
    await new Promise(r => chrome.once('exit', r));
    for (const d of [profile, site]) try { fs.rmSync(d, { recursive: true, force: true }); } catch (_) {}
  }
}
main().catch(e => { console.error(e); process.exit(1); });
