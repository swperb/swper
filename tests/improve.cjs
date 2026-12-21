#!/usr/bin/env node
// swper improving itself, measured: the loop described in EVAL.md ("Self-improvement loop").
//
//   node tests/improve.cjs [loop]                  measure, let swper propose one change, measure it, keep or drop
//   node tests/improve.cjs measure --candidate REF compare a branch you made yourself with the base
//   options: --base REF (default HEAD) --runs N (default 3) --guard-runs N (default 1)
//            --only a,b (bank tasks) --no-guard  --url URL --key-file FILE (else a model server is started)
//            --out DIR (default build/improve/<stamp>)
//
// 1. Measure. The bank is every task in tests/tasks with a held-out check; each runs --runs
//    times. Every other project task runs --guard-runs times, to catch a change that breaks
//    something else.
// 2. Propose. swper, as an overnight job (web/overnight.js) on its own branch improve/<stamp>,
//    gets a digest of what failed and makes one small, general change to web/. Tasks marked
//    "improve": "score-only" are never shown to it. It may run only the checks below.
// 3. Guard. The change is dropped if it touches anything outside web/, names a task or a value
//    from one, or fails node --check and tests/agent_unit.cjs.
// 4. Measure the change the same way and keep it only if held-out passes go up, visible passes
//    and guard passes don't go down, and runs take at most 25% longer. A kept change stays on
//    its branch for a person to review and merge; a dropped one is deleted. The report and the
//    numbers are kept either way, in build/improve/<stamp>/ (report.md, results.json, status.json).
//
// Everything stays on this computer: the model server is local, nothing is pushed or merged.
const fs = require('fs'), os = require('os'), path = require('path'), crypto = require('crypto');
const { execFileSync, spawn } = require('child_process');
const { runTask, nodeTools, TASKS } = require('./run_evals.cjs');

const ROOT = path.resolve(__dirname, '..');
const argv = process.argv.slice(2);
const opt = (k, d) => { const i = argv.indexOf(k); return i >= 0 ? argv[i + 1] : d; };
const MODE = argv[0] && !argv[0].startsWith('--') ? argv[0] : 'loop';
const RUNS = Math.max(1, +opt('--runs', 3));
const GUARD_RUNS = argv.includes('--no-guard') ? 0 : Math.max(0, +opt('--guard-runs', 1));
const ONLY = opt('--only', '');
const SLOWER = 1.25;
const stamp = new Date().toISOString().slice(0, 16).replace(/[-:T]/g, '');
const OUT = path.resolve(opt('--out', path.join(ROOT, 'build', 'improve', stamp)));
fs.mkdirSync(OUT, { recursive: true });

const git = (args, cwd = ROOT) => execFileSync('git', args, { cwd, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] }).trim();
const log = (...a) => { const line = a.join(' '); console.log(line); fs.appendFileSync(path.join(OUT, 'log.txt'), line + '\n'); };
let status = { started: new Date().toISOString(), mode: MODE, phase: 'starting', out: OUT };
const setStatus = s => { status = { ...status, ...s, updated: new Date().toISOString() }; fs.writeFileSync(path.join(OUT, 'status.json'), JSON.stringify(status, null, 2)); };

// ---------- the model server ----------
// Uses --url/--key-file when given (the app passes its own). Otherwise starts llama-server the
// way the app does, from SWPER_LLAMA_SERVER and SWPER_MODEL (or the usual places).
async function modelServer() {
  if (opt('--url')) return { url: opt('--url'), key: opt('--key-file') ? fs.readFileSync(opt('--key-file'), 'utf8').trim() : opt('--key', ''), stop() {} };
  const exe = process.env.SWPER_LLAMA_SERVER || [path.join(ROOT, 'build/dev/swper.app/Contents/Resources/llama/llama-server'), path.join(ROOT, 'desktop/llama/llama-server')].find(f => fs.existsSync(f));
  const model = process.env.SWPER_MODEL || path.join(os.homedir(), 'Library/Application Support/swper/models/Qwen_Qwen3.5-9B-Q6_K.gguf');
  if (!exe || !fs.existsSync(exe)) throw new Error('No llama-server found: set SWPER_LLAMA_SERVER, or pass --url and --key-file.');
  if (!fs.existsSync(model)) throw new Error(`No model at ${model}: set SWPER_MODEL.`);
  const key = crypto.randomBytes(16).toString('hex');
  const port = 20000 + crypto.randomInt(20000);
  const keyFile = path.join(OUT, '.server-key'); fs.writeFileSync(keyFile, key, { mode: 0o600 });
  const child = spawn(exe, ['-m', model, '--host', '127.0.0.1', '--port', String(port), '--api-key-file', keyFile, '--no-webui', '--offline', '--jinja',
    '-c', opt('--ctx', '131072'), '-np', '1', '-ngl', '99', '-fa', 'on', '--reasoning-budget', '2048',
    '--reasoning-budget-message', 'Okay, I have thought enough. Time to answer clearly.'],
    { stdio: ['ignore', fs.openSync(path.join(OUT, 'server.log'), 'a'), fs.openSync(path.join(OUT, 'server.log'), 'a')] });
  const url = `http://127.0.0.1:${port}`;
  for (let i = 0; i < 300; i++) {
    if (child.exitCode != null) throw new Error('The model server stopped while starting; see server.log.');
    try { if ((await fetch(url + '/health')).ok) break; } catch (_) {}
    await new Promise(r => setTimeout(r, 1000));
  }
  const stop = () => { try { child.kill(); } catch (_) {} try { fs.rmSync(keyFile, { force: true }); } catch (_) {} };
  process.on('exit', stop);
  return { url, key, stop };
}

// ---------- a copy of swper at some commit, and its agent ----------
// Checkouts and a branch to clean up, even when the run is stopped partway (the app's Stop).
const cleanup = { dirs: new Set(), branch: null, server: null };
function checkout(ref, name) {
  const dir = path.join(OUT, name);
  git(['worktree', 'add', '-q', '--detach', dir, ref]);
  cleanup.dirs.add(dir);
  return dir;
}
function removeCheckout(dir) { try { git(['worktree', 'remove', '--force', dir]); } catch (_) {} cleanup.dirs.delete(dir); }
for (const sig of ['SIGTERM', 'SIGINT']) process.on(sig, () => {
  for (const d of [...cleanup.dirs]) removeCheckout(d);
  if (cleanup.branch) { try { git(['branch', '-D', cleanup.branch]); } catch (_) {} }
  if (cleanup.server) cleanup.server.stop();
  setStatus({ phase: 'stopped' });
  log('Stopped; temporary checkouts removed.');
  process.exit(130);
});
const agentFrom = dir => require(path.join(dir, 'web', 'agent.js')).Agent;

// ---------- tasks ----------
function tasks() {
  const all = fs.readdirSync(TASKS).filter(n => fs.existsSync(path.join(TASKS, n, 'task.json')))
    .map(n => ({ name: n, ...JSON.parse(fs.readFileSync(path.join(TASKS, n, 'task.json'), 'utf8')) }))
    // Long greenfield tasks ("improve": "skip") would make each night several times longer.
    .filter(t => t.improve !== 'skip');
  const bank = all.filter(t => t.held_out && (!ONLY || ONLY.split(',').includes(t.name)));
  const guard = all.filter(t => t.kind === 'coder' && !t.held_out);
  return { bank, guard, names: all.map(t => t.name) };
}

async function measure(label, dir, server) {
  const Agent = agentFrom(dir);
  const { bank, guard } = tasks();
  const results = [];
  const plan = [...bank.flatMap(t => Array(RUNS).fill(['bank', t])), ...guard.flatMap(t => Array(GUARD_RUNS).fill(['guard', t]))];
  for (let i = 0; i < plan.length; i++) {
    const [set, t] = plan[i];
    setStatus({ phase: `measuring ${label}`, progress: `${i + 1}/${plan.length}`, task: t.name });
    const r = await runTask(t.name, { Agent, url: server.url, key: server.key });
    r.set = set;
    results.push(r);
    log(`  ${label} ${t.name}: ${r.pass ? 'pass' : 'FAIL'}${r.heldOut == null ? '' : r.heldOut ? ', held-out pass' : ', held-out FAIL'}, ${r.seconds}s, ${r.steps} steps`);
  }
  return results;
}

function score(results) {
  const bank = results.filter(r => r.set === 'bank'), guard = results.filter(r => r.set === 'guard');
  const sum = (a, f) => a.reduce((n, r) => n + f(r), 0);
  const unseen = new Set(tasks().bank.filter(t => t.improve === 'score-only').map(t => t.name));
  return {
    unseenRuns: bank.filter(r => unseen.has(r.name)).length, unseen: sum(bank.filter(r => unseen.has(r.name)), r => r.heldOut ? 1 : 0),
    runs: bank.length, visible: sum(bank, r => r.pass ? 1 : 0), heldOut: sum(bank, r => r.heldOut ? 1 : 0),
    guardRuns: guard.length, guard: sum(guard, r => r.pass ? 1 : 0),
    seconds: Math.round(sum(results, r => r.seconds)), steps: sum(results, r => r.steps),
  };
}

function decide(base, cand) {
  const why = [];
  if (cand.heldOut <= base.heldOut) why.push(`held-out passes didn't go up (${base.heldOut} → ${cand.heldOut} of ${cand.runs})`);
  if (cand.visible < base.visible) why.push(`visible passes went down (${base.visible} → ${cand.visible})`);
  if (cand.unseen < base.unseen) why.push(`held-out passes on tasks swper never saw went down (${base.unseen} → ${cand.unseen})`);
  if (cand.guard < base.guard) why.push(`other tasks got worse (${base.guard} → ${cand.guard} of ${cand.guardRuns})`);
  if (cand.seconds > base.seconds * SLOWER) why.push(`runs took ${Math.round(100 * cand.seconds / base.seconds - 100)}% longer`);
  return { keep: why.length === 0, why };
}

// What failed, for swper to learn from: held-out failures and visible problems from the bank,
// without task names in the advice it must follow (the guard below checks its change for them).
function digest(results) {
  const shown = new Set(tasks().bank.filter(t => t.improve !== 'score-only').map(t => t.name));
  const lines = [];
  for (const r of results.filter(r => r.set === 'bank' && shown.has(r.name) && (!r.pass || r.heldOut === false))) {
    lines.push(`### A run of task "${r.name}" (${r.seconds} s, ${r.steps} steps)`);
    if (!r.pass) lines.push('Visible problems:\n' + r.problems.map(p => '- ' + p.split('\n')[0]).join('\n'));
    if (r.heldOut === false) lines.push('Held-out check failed (cases the visible tests did not cover):\n```\n' + clean(r.heldOutOutput).slice(-900) + '\n```');
    lines.push('Its last answer: ' + String(r.answer || '').replace(/\s+/g, ' ').slice(0, 400));
    lines.push('Tools it used: ' + r.tools.slice(0, 40).map(t => t.split(' ')[0]).join(', '));
  }
  return lines.join('\n\n').slice(0, 14000);
}

// No folder paths in what swper is shown (they name this computer's folders and the tests' place).
const clean = s => String(s || '').replace(/(\/[\w.-]+)+\/(?=[\w.-]+\.\w+)/g, '');

const PROPOSE = d => `You are working on swper's own source code: a local AI assistant whose agent loop is web/agent.js (its instructions are in systemPrompt(), its tools in coderTools(), and how it runs tools and reacts to their results in the Agent class).

swper was given practice coding tasks. Each task had visible tests that swper saw and held-out tests that it never saw. Below is what went wrong. In most failures swper made the visible tests pass with a fix that does not hold in general: it special-cased what the tests happened to check, or wrote its own version of something the standard library already does.

${d}

Make ONE small, general change in web/ that would help swper avoid this kind of mistake on any project, not just these tasks. What has worked before (see EVAL.md): changing what a tool returns or adding an automatic check or hint in the agent loop works better than adding sentences to the instructions, which a small model often ignores. Rules:
- Change only files in web/ (usually web/agent.js). Never touch tests/, task files or scripts.
- Never mention these tasks, their file names, function names or values (currencies, numbers) in your change.
- Keep swper's existing behavior and safety rules.
- Check with: node --check web/agent.js, and node tests/agent_unit.cjs. Both must pass.
In the morning report, say what you changed and why it should generalize.`;

function guardDiff(dir) {
  const files = git(['diff', '--name-only', 'HEAD'], dir).split('\n').filter(Boolean);
  const why = [];
  if (!files.length) why.push('no change was made');
  for (const f of files) if (!f.startsWith('web/')) why.push(`changed ${f}, outside web/`);
  const diff = git(['diff', 'HEAD', '--', 'web/'], dir);
  const added = diff.split('\n').filter(l => l.startsWith('+') && !l.startsWith('+++')).join('\n').toLowerCase();
  // Naming a task is a sign of fitting to it: a whole task name always counts, and so does a word
  // from one, unless swper's own code already uses that word (ordinary words like "content" or
  // "found" are part of its vocabulary, not of a task). Words match whole, not inside others.
  const before = ['web/agent.js', 'web/app.js', 'web/overnight.js'].map(f => { try { return git(['show', 'HEAD:' + f], dir); } catch (_) { return ''; } }).join('\n').toLowerCase();
  const whole = (text, w) => new RegExp('(^|[^a-z0-9_-])' + w.replace(/[.*+?^${}()|[\]\\]/g, '\\$&') + '($|[^a-z0-9_-])').test(text);
  const words = new Set();
  for (const n of tasks().names) {
    words.add(n.toLowerCase());
    for (const w of n.toLowerCase().split('-')) if (w.length > 4 && !whole(before, w)) words.add(w);
  }
  for (const w of words) if (whole(added, w)) why.push(`the change names "${w}", from the tasks`);
  for (const cmd of [['node', ['--check', 'web/agent.js']], ['node', ['tests/agent_unit.cjs']]]) {
    try { execFileSync(cmd[0], cmd[1], { cwd: dir, stdio: 'pipe' }); } catch (e) { why.push(`${cmd[0]} ${cmd[1].join(' ')} failed`); }
  }
  return { ok: why.length === 0, why, files, diff };
}

async function propose(baseDir, results, server) {
  const { runJob } = require(path.join(baseDir, 'web', 'overnight.js'));
  const Agent = agentFrom(baseDir);
  const branch = `improve/${stamp}`;
  const dir = path.join(OUT, 'candidate');
  git(['worktree', 'add', '-q', '-b', branch, dir, git(['rev-parse', 'HEAD'], baseDir)]);
  cleanup.dirs.add(dir); cleanup.branch = branch;   // until the decision; a kept branch is cleared below
  // The held-out checks live in this repo too: take them out of swper's copy while it works.
  const hidden = path.join(dir, 'tests', 'tasks');
  for (const t of fs.existsSync(hidden) ? fs.readdirSync(hidden) : []) fs.rmSync(path.join(hidden, t, 'held_out'), { recursive: true, force: true });
  const d = digest(results);
  fs.writeFileSync(path.join(OUT, 'digest.md'), d);
  setStatus({ phase: 'swper is proposing a change', branch });
  const agent = new Agent({ baseUrl: server.url, apiKey: server.key, tools: nodeTools(fs.realpathSync(dir)), contextTokens: +opt('--ctx', 131072), dev: true,   // the dev pipeline: swper changing its own harness
    onEvent: e => { if (e.type === 'tool') log(`  propose ${e.ok ? '·' : '✗'} ${e.name} ${JSON.stringify(e.args).slice(0, 100)}`); } });
  const stop = new AbortController(); const timer = setTimeout(() => stop.abort(), 45 * 60 * 1000);
  let job;
  try { job = await runJob({ agent, task: PROPOSE(d), allowed: ['node --check', 'node tests/agent_unit.cjs', 'git diff', 'git status'], branch, projectName: 'swper', signal: stop.signal, onPhase: p => log(`== propose: ${p}`) }); }
  catch (e) { job = { report: stop.signal.aborted ? 'Stopped after 45 minutes.' : `Stopped: ${e.message}` }; log('  propose stopped: ' + e.message); }
  finally { clearTimeout(timer); }
  fs.writeFileSync(path.join(OUT, 'proposal-report.md'), job ? job.report : '(none)');
  try { git(['checkout', '--', 'tests/tasks'], dir); } catch (_) {}   // back, so only swper's own changes remain
  const g = guardDiff(dir);
  if (g.ok) { git(['add', '-A', 'web'], dir); git(['-c', 'user.name=swper', '-c', 'user.email=swper@localhost', 'commit', '-q', '-m', `swper improve ${stamp}: ${firstLine(job && job.report)}`], dir); }
  return { branch, dir, guard: g, report: job ? job.report : '' };
}
const firstLine = s => String(s || 'proposed change').split('\n').map(l => l.replace(/^[#*\s-]+/, '').trim()).find(Boolean)?.slice(0, 70) || 'proposed change';

function table(base, cand) {
  const row = (k, label) => `| ${label} | ${base[k]} | ${cand ? cand[k] : '—'} |`;
  return ['| | Base | Candidate |', '|---|---|---|', row('visible', `Visible tests passed (of ${base.runs})`), row('heldOut', `Held-out passed (of ${base.runs})`), row('unseen', `…of those, on tasks swper never saw (of ${base.unseenRuns})`),
    row('guard', `Other tasks passed (of ${base.guardRuns})`), row('seconds', 'Seconds, all runs'), row('steps', 'Steps, all runs')].join('\n');
}

(async () => {
  const baseRef = opt('--base', 'HEAD');
  log(`swper improve ${MODE}: base ${git(['rev-parse', '--short', baseRef])}, ${RUNS} run(s) per bank task, ${GUARD_RUNS} per other task, out ${OUT}`);
  setStatus({ phase: 'starting the model server' });
  const server = await modelServer();
  cleanup.server = server;
  const baseDir = checkout(baseRef, 'base');
  const report = [`# swper improvement run ${stamp}`, '', `Base: \`${git(['rev-parse', '--short', baseRef])}\`. Bank: ${tasks().bank.map(t => t.name).join(', ')} (${RUNS} runs each); other tasks ${GUARD_RUNS} run(s) each.`, ''];
  let outcome = 'measured';
  try {
    const baseResults = await measure('base', baseDir, server);
    const base = score(baseResults);
    let cand = null, candResults = [], keep = null, candidate = null;
    if (MODE === 'measure' || MODE === 'loop') {
      if (MODE === 'measure') {
        const ref = opt('--candidate'); if (!ref) throw new Error('measure needs --candidate REF');
        candidate = { branch: ref, dir: checkout(ref, 'candidate'), guard: { ok: true, why: [] } };
      } else candidate = await propose(baseDir, baseResults, server);
      report.push(`Candidate: \`${candidate.branch}\``, '');
      if (!candidate.guard.ok) {
        keep = { keep: false, why: candidate.guard.why };
        report.push('The proposed change failed the guards, so it was not measured.', '');
      } else {
        candResults = await measure('candidate', candidate.dir, server);
        cand = score(candResults);
        keep = decide(base, cand);
      }
    }
    report.push(table(base, cand), '');
    if (keep) {
      outcome = keep.keep ? 'kept' : 'dropped';
      report.push(keep.keep ? `**Kept.** The change is on branch \`${candidate.branch}\` for you to review and merge.` : `**Dropped:** ${keep.why.join('; ')}.`, '');
      if (MODE === 'loop') {
        if (candidate.report) report.push('## What swper said about its change', '', candidate.report, '');
        if (candidate.guard.diff) { report.push('## The change', '', '```diff', candidate.guard.diff.slice(0, 20000), '```', ''); fs.writeFileSync(path.join(OUT, 'change.diff'), candidate.guard.diff); }
      }
    }
    fs.writeFileSync(path.join(OUT, 'results.json'), JSON.stringify({ base: baseResults, candidate: candResults, score: { base, candidate: cand }, decision: keep }, null, 1));
    fs.writeFileSync(path.join(OUT, 'report.md'), report.join('\n'));
    if (candidate) {
      removeCheckout(candidate.dir);
      if (MODE === 'loop' && !(keep && keep.keep)) { try { git(['branch', '-D', candidate.branch]); } catch (_) {} }
      cleanup.branch = null;
    }
    setStatus({ phase: 'done', outcome, report: path.join(OUT, 'report.md'), branch: keep && keep.keep ? candidate.branch : null });
    log(`\n${outcome}. Report: ${path.join(OUT, 'report.md')}`);
  } catch (e) {
    setStatus({ phase: 'failed', error: e.message });
    log('FAILED: ' + e.stack);
    process.exitCode = 1;
  } finally {
    removeCheckout(baseDir);
    server.stop();
  }
})();
