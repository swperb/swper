#!/usr/bin/env node
// Runs one overnight job outside the app, the same way the app does: a git worktree on a new
// branch, swper's agent with the job rules, the allow-list, a check round and a morning report.
//   node tests/run_overnight.cjs --repo <git repo> --task "..." --allow "python3 -m unittest" \
//        --url http://127.0.0.1:8123 --key-file key.txt [--ctx 131072] [--out folder]
const fs = require('fs'), os = require('os'), path = require('path');
const { execFileSync } = require('child_process');
const { Agent } = require('../web/agent.js');
const { runJob } = require('../web/overnight.js');
const { nodeTools } = require('./run_evals.cjs');

const argv = process.argv.slice(2);
const opt = (k, d) => { const i = argv.indexOf(k); return i >= 0 ? argv[i + 1] : d; };
const all = k => argv.flatMap((a, i) => a === k ? [argv[i + 1]] : []);
const REPO = path.resolve(opt('--repo', '.'));
const TASK = opt('--task'); if (!TASK) { console.error('--task is required'); process.exit(2); }
const KEY = opt('--key-file') ? fs.readFileSync(opt('--key-file'), 'utf8').trim() : opt('--key', '');
const git = (args, cwd = REPO) => execFileSync('git', args, { cwd, encoding: 'utf8' }).trim();

const stamp = new Date().toISOString().slice(0, 16).replace(/[-:T]/g, '');
const branch = `swper/night-${stamp}`;
const out = path.resolve(opt('--out', fs.mkdtempSync(path.join(os.tmpdir(), 'swper-night-'))));
const work = path.join(out, 'work');
git(['worktree', 'add', '-q', '-b', branch, work]);
console.log(`job on ${branch} in ${work}`);

const agent = new Agent({
  baseUrl: opt('--url', 'http://127.0.0.1:8123'), apiKey: KEY, tools: nodeTools(work), contextTokens: +opt('--ctx', 131072),
  onEvent: e => { if (e.type === 'tool') console.log(`  ${e.ok ? '·' : '✗'} ${e.name} ${JSON.stringify(e.args).slice(0, 110)}`); },
});
(async () => {
  const t0 = Date.now();
  const r = await runJob({ agent, task: TASK, allowed: all('--allow'), branch, projectName: path.basename(REPO), onPhase: p => console.log(`== ${p}`) });
  const changed = git(['status', '--porcelain'], work);
  if (changed) { git(['add', '-A'], work); git(['-c', 'user.name=swper', '-c', 'user.email=swper@localhost', 'commit', '-q', '-m', `swper overnight job: ${TASK.slice(0, 60)}`], work); }
  const stat = changed ? git(['diff', '--stat', 'HEAD~1', 'HEAD'], work) : '(no changes)';
  const report = `# Morning report\n\n**Task:** ${TASK}\n**Branch:** ${branch}\n**Took:** ${Math.round((Date.now() - t0) / 60000)} min, ${r.checks} check round(s)\n\n${r.report}\n\n---\n\`\`\`\n${stat}\n\`\`\`\n` +
    (r.declined.length ? `\nCommands not run (not on the allowed list):\n${r.declined.map(c => '- `' + c + '`').join('\n')}\n` : '');
  fs.writeFileSync(path.join(out, 'REPORT.md'), report);
  fs.writeFileSync(path.join(out, 'transcript.json'), JSON.stringify(agent.messages, null, 1));
  console.log('\n' + report);
  console.log(`report: ${path.join(out, 'REPORT.md')}`);
})().catch(e => { console.error(e); process.exit(1); });
