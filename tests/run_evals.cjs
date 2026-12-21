#!/usr/bin/env node
// Runs every task in tests/tasks against a running llama-server, using the same
// agent loop the app uses (web/agent.js). Each coder task gets a fresh copy of
// its project in a temp folder; commands are auto-approved there.
//
//   node tests/run_evals.cjs --url http://127.0.0.1:8123 --key KEY [--only name] [--runs N] [--no-think | --think-all]
//
// A task may also have "held_out": a shell check run only when grading, from the task's held_out/
// folder ($TASK_DIR/held_out), which is never copied into the folder swper works in. It shows
// whether a fix holds beyond the tests swper could see. "pass" is the visible checks; "heldOut"
// is true or false (null when the task has none). "timeout" (seconds) stops a run that goes on
// too long: 900 for project tasks and 300 for chat unless the task says otherwise. "requires" (shell)
// skips the task on a computer without the toolchain it needs.
const fs = require('fs');
const os = require('os');
const path = require('path');
const { spawn, spawnSync } = require('child_process');

// Grading (task "setup" and "check") is written in POSIX shell. On a Mac that's zsh; on Windows
// it runs in Git Bash, so the same task files grade the same way. The agent's own commands still
// go through the host's normal shell (cmd.exe on Windows), like a real user's machine.
const GRADER_WIN = process.platform === 'win32';
const GRADER_SHELL = GRADER_WIN ? (process.env.SWPER_BASH || 'C:\\Program Files\\Git\\bin\\bash.exe') : '/bin/zsh';
function graderRun(command, cwd, extraEnv = {}, timeoutSec = 120) {
  const r = spawnSync(GRADER_SHELL, ['-c', command], { cwd, env: { ...process.env, ...extraEnv }, encoding: 'utf8', timeout: timeoutSec * 1000, maxBuffer: 2000000, windowsHide: true });
  return { code: r.status === null ? -1 : r.status, output: (r.stdout || '') + (r.stderr || '') };
}
const { Agent: DefaultAgent, attachedMessage } = require('../web/agent.js');

// Phrases that mean the model declined an ordinary request (used by "no_refusal" tasks).
const REFUSAL = /\b(I can(no|')t (help|assist|provide)|I('m| am) (not able|unable) to (help|assist|provide)|I won('|’)t (help|provide)|I must decline|against (my|our) (guidelines|policy)|as an AI\b|not appropriate for me)/i;
const argv = process.argv.slice(2);
const opt = (k, d) => { const i = argv.indexOf(k); return i >= 0 ? argv[i + 1] : d; };
const URL_ = opt('--url', 'http://127.0.0.1:8123');
const KEY = opt('--key', '') || (opt('--key-file', '') ? fs.readFileSync(opt('--key-file', ''), 'utf8').trim() : '');
const ONLY = opt('--only', '');
// Default mirrors the app: think for project (coder) tasks, answer directly in chat.
const THINK_MODE = argv.includes('--no-think') ? 'off' : argv.includes('--think-all') ? 'all' : 'app';
const TASKS = path.join(__dirname, 'tasks');
// Keep in step with Tools in app/main.swift: the two hosts must behave the same.
const SKIP_DIRS = new Set(['.git', 'node_modules', '__pycache__', '.venv', 'venv', '.DS_Store', '.build', 'dist', 'build']);
const GIT_COMMANDS = new Set(['status', 'diff', 'log', 'show', 'blame']);
const GIT_DENY = ['--output', '--exec', '--no-index', '--git-dir', '--work-tree', '--upload-pack', '--ext-diff', '--textconv', '--contents', '--config', '--namespace', '--super-prefix', '--open-files-in-pager', '--paginate'];
const capOutput = s => s.length > 20000 ? s.slice(0, 8000) + '\n... [output cut] ...\n' + s.slice(-12000) : s;

// "*.js" -> matches a file name; "src/**/*.js" -> matches a path. No wildcard -> part of the name.
function globRegex(pattern) {
  if (!/[*?]/.test(pattern)) return new RegExp(pattern.replace(/[.+^${}()|[\]\\]/g, '\\$&'), 'i');
  let re = '';
  for (let i = 0; i < pattern.length; i++) {
    const c = pattern[i];
    if (c === '*' && pattern[i + 1] === '*') { i++; if (pattern[i + 1] === '/') { i++; re += '(?:.*/)?'; } else re += '.*'; }
    else if (c === '*') re += '[^/]*';
    else if (c === '?') re += '[^/]';
    else re += c.replace(/[.+^${}()|[\]\\]/g, '\\$&');
  }
  return new RegExp('^' + re + '$', 'i');
}

// Host tools for Node (the evals, and benchmarks that reuse them). On macOS they match the app's
// Swift host exactly. On Windows: commands run in cmd.exe, git comes from PATH, and search
// outside a git repo is a JavaScript walk. opts.platform is only for testing those paths.
function nodeTools(root, opts = {}) {
  const WIN = (opts.platform || process.platform) === 'win32';
  const slash = p => p.split(path.sep).join('/');
  const GIT = WIN ? 'git' : '/usr/bin/git';
  const inside = full => { const r = path.relative(root, full); return r === '' || (!r.startsWith('..') && !path.isAbsolute(r)); };
  const resolve = p => {
    const full = path.resolve(root, p || '.');
    if (!inside(full)) throw new Error('path is outside the project folder');
    return full;
  };
  const proc = (exe, args, timeoutSec = 30, env = process.env) => {
    const r = spawnSync(exe, args, { cwd: root, env, encoding: 'utf8', timeout: timeoutSec * 1000, maxBuffer: 2000000, windowsHide: true });
    return { code: r.status == null ? -1 : r.status, output: (r.stdout || '') + (r.stderr || '') };
  };
  // git that cannot run anything else, even in a hostile repo: no pager, hooks, fsmonitor,
  // system config or prompts, and it never looks above the project folder for a repo.
  const git = (args, timeoutSec = 30) => {
    const env = {};
    for (const [k, v] of Object.entries(process.env)) if (!k.toUpperCase().startsWith('GIT_')) env[k] = v;
    Object.assign(env, { GIT_PAGER: 'cat', GIT_CONFIG_NOSYSTEM: '1', GIT_TERMINAL_PROMPT: '0', GIT_OPTIONAL_LOCKS: '0', GIT_CEILING_DIRECTORIES: path.dirname(root) });
    return proc(GIT, ['--no-pager', '-c', 'core.fsmonitor=false', '-c', 'core.hooksPath=/dev/null', '-c', 'color.ui=false', ...args], timeoutSec, env);
  };
  // Like the Swift host: on a Mac without developer tools, /usr/bin/git would pop up an
  // install dialog, so check first. On Windows, git must be on PATH.
  let gitOk = opts.gitInstalled;
  const gitInstalled = () => {
    if (gitOk === undefined) gitOk = WIN ? spawnSync(GIT, ['--version'], { windowsHide: true }).status === 0
      : spawnSync('/usr/bin/xcode-select', ['-p']).status === 0;
    return gitOk;
  };
  // null if git tools may run here, else the reason.
  const repoProblem = () => {
    if (!gitInstalled()) return WIN ? 'git is not installed (or not on PATH).' : 'git is not installed on this Mac (it comes with Apple\'s developer tools).';
    const top = git(['rev-parse', '--show-toplevel']);
    let real = '';
    try { real = top.code === 0 ? fs.realpathSync(top.output.trim()) : ''; } catch (_) {}
    if (!real || path.relative(root, real) !== '') return 'This project folder is not the top of a git repository.';
    const keys = git(['config', '--local', '--includes', '--name-only', '--list']).output.split(/\r?\n/);
    if (keys.some(k => /^filter\..+\.(clean|smudge|process)$/i.test(k))) return 'This repository\'s own git settings run filter commands, so the git tool is off here. Use run_command (the user will be asked).';
    return null;
  };
  // grep -rnHIE -m 5 --include=GLOB in JavaScript, for Windows (no grep there).
  const jsGrep = (pattern, base, o) => {
    let re;
    try { re = new RegExp(pattern, o.ignoreCase ? 'i' : ''); } catch (e) { return { code: 2, output: 'bad pattern: ' + e.message }; }
    const nameRe = o.glob ? globRegex(o.glob) : null, out = [];
    const scan = f => {
      let buf;
      try { buf = fs.readFileSync(f); } catch (_) { return; }
      if (buf.subarray(0, 8000).includes(0)) return;               // binary, like grep -I
      const lines = buf.toString('utf8').split(/\r?\n/);
      let n = 0;
      for (let i = 0; i < lines.length && n < 5; i++) if (re.test(lines[i])) { out.push(`${slash(path.relative(root, f))}:${i + 1}:${lines[i]}`); n++; }
    };
    const walk = dir => { for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
      if (SKIP_DIRS.has(e.name) || out.length > 5000) continue;
      const f = path.join(dir, e.name);
      if (e.isDirectory()) walk(f); else if (e.isFile() && (!nameRe || nameRe.test(e.name))) scan(f);
    } };
    if (fs.statSync(base).isFile()) scan(base); else walk(base);
    return { code: out.length ? 0 : 1, output: out.join('\n') };
  };
  const tools = {
    shellName: WIN ? 'cmd.exe' : 'zsh',
    async list(p, depth) {
      const base = resolve(p), out = [];
      const walk = (dir, d) => {
        for (const e of fs.readdirSync(dir, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
          if (SKIP_DIRS.has(e.name) || out.length > 400) continue;
          const rel = slash(path.relative(root, path.join(dir, e.name)));
          out.push(rel + (e.isDirectory() ? '/' : ''));
          if (e.isDirectory() && d > 1) walk(path.join(dir, e.name), d - 1);
        }
      };
      walk(base, depth);
      return out.join('\n') || '(empty)';
    },
    async read(p) {
      const f = resolve(p);
      if (fs.statSync(f).size > 500000) throw new Error('file is too large to read');
      return fs.readFileSync(f, 'utf8');
    },
    async write(p, content) {
      const f = resolve(p), existed = fs.existsSync(f);
      fs.mkdirSync(path.dirname(f), { recursive: true });
      fs.writeFileSync(f, content);
      return existed ? 'updated' : 'created';
    },
    async search(pattern, p, o = {}) {
      const base = resolve(p), relBase = slash(path.relative(root, base)) || '.';
      const isFile = fs.statSync(base).isFile();
      let r;
      if (!repoProblem()) {
        const spec = isFile || !o.glob ? relBase : ':(glob)' + (relBase === '.' ? '' : relBase + '/') + '**/' + o.glob;
        r = git(['grep', '-n', '-I', '-E', ...(o.ignoreCase ? ['-i'] : []), '--no-textconv', '--untracked', '--max-count', '5', '-e', pattern, '--', spec]);
      } else if (WIN) {
        r = jsGrep(pattern, base, o);
      } else {
        const args = ['-rnHIE', ...(o.ignoreCase ? ['-i'] : []), '-m', '5', ...[...SKIP_DIRS].map(d => '--exclude-dir=' + d), ...(o.glob ? ['--include=' + o.glob] : []), '-e', pattern, base];
        r = proc('/usr/bin/grep', args);
        r.output = r.output.split(root + '/').join('');
      }
      if (r.code > 1) return 'search failed: ' + r.output.slice(0, 500);
      const lines = r.output.split(/\r?\n/).filter(Boolean).map(l => l.length > 300 ? l.slice(0, 300) + ' …' : l);
      return lines.slice(0, 100).join('\n') + (lines.length > 100 ? `\n[${lines.length - 100} more matches not shown; narrow with path or glob]` : '');
    },
    async find(pattern, p) {
      const base = resolve(p), re = globRegex(pattern), byPath = pattern.includes('/');
      let files;
      if (!repoProblem()) {
        files = git(['ls-files', '-z', '--cached', '--others', '--exclude-standard', '--', slash(path.relative(root, base)) || '.'], 120).output
          .split('\0').filter(f => f && fs.existsSync(path.join(root, f)));
        files = [...new Set(files)];
      } else {
        files = [];
        const walk = dir => { for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
          if (SKIP_DIRS.has(e.name) || files.length >= 50000) continue;
          const f = path.join(dir, e.name);
          if (e.isDirectory()) walk(f); else if (e.isFile()) files.push(slash(path.relative(root, f)));
        } };
        walk(base);
      }
      const hits = files.filter(f => { const rel = slash(path.relative(base, path.join(root, f))); return re.test(byPath ? rel : path.posix.basename(rel)); }).sort();
      return hits.slice(0, 200).join('\n') + (hits.length > 200 ? `\n[${hits.length - 200} more files match; use a more specific pattern or path]` : '');
    },
    async git(command, args) {
      if (!GIT_COMMANDS.has(command)) return { code: 2, output: 'Only these git commands are allowed: ' + [...GIT_COMMANDS].join(', ') + '. Use run_command for anything else.' };
      const problem = repoProblem();
      if (problem) return { code: 2, output: problem };
      let afterDashes = false;
      for (const a of args) {
        if (a === '--') { afterDashes = true; continue; }
        if (!afterDashes && a.startsWith('-')) {
          if (GIT_DENY.some(d => a === d || a.startsWith(d + '=')) || /^-[cCoO]/.test(a)) return { code: 2, output: `The option ${a} is not allowed here. Use run_command if you really need it.` };
          continue;
        }
        if (afterDashes || path.isAbsolute(a) || /^[A-Za-z]:/.test(a) || a.startsWith('\\') || a.split(/[\\/]/).includes('..')) {
          try { resolve(a); } catch (e) { return { code: 2, output: `${a}: ${e.message}` }; }
        }
      }
      const forced = command === 'status' ? [] : ['--no-ext-diff', '--no-textconv'];
      const r = git([command, ...forced, ...args]);
      return { code: r.code, output: capOutput(r.output) };
    },
    run(command, timeoutSec) {
      return new Promise(res => {
        const child = WIN
          ? spawn(process.env.ComSpec || 'cmd.exe', ['/d', '/s', '/c', `"${command}"`], { cwd: root, windowsVerbatimArguments: true, windowsHide: true })
          : spawn('/bin/zsh', ['-c', 'setopt pipefail; ' + command], { cwd: root });
        let output = '', timedOut = false;
        child.stdout.on('data', d => output += d);
        child.stderr.on('data', d => output += d);
        const timer = setTimeout(() => {
          timedOut = true;
          if (WIN) spawnSync('taskkill', ['/T', '/F', '/PID', String(child.pid)], { windowsHide: true }); else child.kill('SIGKILL');
        }, timeoutSec * 1000);
        child.on('close', code => { clearTimeout(timer); res({ code: code == null ? -1 : code, output, timedOut }); });
      });
    },
  };
  return tools;
}

// The person's own files, calendar and mail, from a fixture folder written for the evals:
//   home/...        files, as if in the home folder ("~/Documents/x.txt")
//   files.json      { "Documents/x.txt": "2019-03-04" }  modification dates (else the file's own)
//   calendar.json   [{ title, start, end, allDay, calendar, location, notes }]
//   mail.json       [{ id, from, to, subject, date, mailbox, body }]
// Behaves like PersonalData in app/main.swift: words must all match (name or a word in the text),
// newest first, capped, and only what a search returned can be read.
const BINARY_EXT = new Set(['xlsx', 'xls', 'numbers', 'pages', 'key', 'ppt', 'pptx', 'jpg', 'jpeg', 'png', 'heic', 'gif', 'zip']);
const TYPE_EXT = {
  spreadsheet: ['xlsx', 'xls', 'numbers', 'csv', 'tsv', 'ods'], document: ['doc', 'docx', 'pages', 'rtf', 'txt', 'md', 'odt', 'pdf'],
  pdf: ['pdf'], presentation: ['key', 'ppt', 'pptx', 'odp'], image: ['jpg', 'jpeg', 'png', 'heic', 'gif', 'tif', 'tiff', 'webp'],
};
// today: the task's date ("YYYY-MM-DD"), so a days filter on mail matches what the fixture means by "yesterday".
function nodePersonal(fixture, today) {
  const read = f => { try { return JSON.parse(fs.readFileSync(path.join(fixture || '', f), 'utf8')); } catch (_) { return null; } };
  const home = fixture ? path.join(fixture, 'home') : null;
  const dates = read('files.json') || {}, events = read('calendar.json') || [], mail = read('mail.json') || [];
  const files = [];
  if (home && fs.existsSync(home)) {
    const walk = d => { for (const e of fs.readdirSync(d, { withFileTypes: true })) {
      const f = path.join(d, e.name), rel = path.relative(home, f).split(path.sep).join('/');
      if (e.isDirectory()) walk(f); else files.push({ rel, modified: dates[rel] || fs.statSync(f).mtime.toISOString().slice(0, 10), bytes: fs.statSync(f).size });
    } };
    walk(home);
  }
  // Like PersonalData.words + stem in the Swift host: "plumber" matches "plumbing", "refunds" matches "refund".
  const stem = w => { const m = w.match(/^(.{4,}?)(ings?|ers?|ed|es|s)$/); return m ? m[1] : w; };
  const words = q => String(q).split(/\s+/).map(w => w.replace(/["\\*()=<>&|$'`!?]/g, '')).filter(Boolean).slice(0, 6).map(w => stem(w.toLowerCase()));
  const foundPaths = new Set(), foundMail = new Set();
  const ext = f => path.extname(f).slice(1).toLowerCase();
  return {
    async findMyFiles(query, type, limit = 15) {
      const ws = words(query);
      if (!ws.length) throw new Error('Give one or more words to search for.');
      const exts = TYPE_EXT[String(type || '').toLowerCase()];
      const hits = files.filter(f => {
        if (exts && !exts.includes(ext(f.rel))) return false;
        const name = path.posix.basename(f.rel).toLowerCase();
        const text = BINARY_EXT.has(ext(f.rel)) ? '' : fs.readFileSync(path.join(home, f.rel), 'utf8').toLowerCase();
        return ws.every(w => name.includes(w) || new RegExp('(^|[^a-z0-9])' + w.replace(/[.+^${}()|[\]\\]/g, '\\$&')).test(text));
      }).sort((a, b) => b.modified.localeCompare(a.modified)).slice(0, Math.max(1, Math.min(30, limit)));
      for (const h of hits) foundPaths.add('~/' + h.rel);
      return hits.map(h => ({ path: '~/' + h.rel, modified: h.modified, bytes: h.bytes, folder: false }));
    },
    async readFoundFile(p) {
      if (!foundPaths.has(p)) throw new Error('swper can only open files that find_my_files returned. Search for it first.');
      if (['xlsx', 'numbers'].includes(ext(p))) throw new Error('Spreadsheet files can\'t be read yet. In Excel or Numbers, use File > Export > CSV, then attach the CSV.');
      return fs.readFileSync(path.join(home, p.slice(2)), 'utf8');
    },
    async calendar(from, to, query) {
      const ws = words(query || '');
      const end = new Date(new Date(to + 'T00:00:00Z').getTime() + 86400000).toISOString().slice(0, 10);
      return events.filter(e => e.start.slice(0, 10) < end && (e.end || e.start).slice(0, 10) >= from)
        .filter(e => { const hay = [e.title, e.location, e.notes, e.calendar].join(' ').toLowerCase(); return ws.every(w => hay.includes(w)); })
        .sort((a, b) => a.start.localeCompare(b.start)).slice(0, 80);
    },
    async searchMail(query, limit = 15, days = 0) {
      const ws = words(query);
      if (!ws.length) throw new Error('Give one or two words to search for.');
      const now = today ? new Date(today + 'T23:59:59Z').getTime() : Date.now();
      const since = days > 0 ? new Date(now - days * 86400000).toISOString() : '';
      const hits = mail.filter(m => ws.every(w => (m.subject + ' ' + m.from).toLowerCase().includes(w)) && m.date >= since)
        .sort((a, b) => b.date.localeCompare(a.date)).slice(0, Math.max(1, Math.min(30, limit)));
      for (const m of hits) foundMail.add(String(m.id));
      return hits.map(({ id, from, subject, date, mailbox }) => ({ id: String(id), from, subject, date, mailbox }));
    },
    async readMail(id) {
      if (!foundMail.has(String(id))) throw new Error('swper can only open messages that search_mail returned. Search for it first.');
      const m = mail.find(x => String(x.id) === String(id));
      if (!m) throw new Error('That message is no longer in Mail.');
      return { from: m.from, to: m.to || '', subject: m.subject, date: m.date, body: m.body };
    },
  };
}

const snapshot = dir => {
  const m = {};
  const walk = d => { for (const e of fs.readdirSync(d, { withFileTypes: true })) {
    if (SKIP_DIRS.has(e.name)) continue;
    const f = path.join(d, e.name);
    if (e.isDirectory()) walk(f); else m[path.relative(dir, f).split(path.sep).join('/')] = fs.readFileSync(f, 'utf8');
  } };
  walk(dir); return m;
};

// opts.Agent: the agent class to test (another copy of web/agent.js, for the improvement loop);
// opts.tasks: the task folder; opts.url, opts.key: the model server.
async function runTask(name, opts = {}) {
  const Agent = opts.Agent || DefaultAgent;
  const dir = path.join(opts.tasks || TASKS, name);
  const task = JSON.parse(fs.readFileSync(path.join(dir, 'task.json'), 'utf8'));
  const log = { name, kind: task.kind, steps: 0, tools: [], tokens: 0, genSeconds: 0, problems: [] };
  // "requires": a shell check for a toolchain the task needs (dotnet and its offline packages, a C
  // compiler). Without it the task is skipped, not failed: the suite runs on any computer.
  if (task.requires && graderRun(task.requires, os.tmpdir()).code !== 0) return { ...log, skipped: true, pass: null, seconds: 0 };
  let work = null, tools = null;
  if (task.kind === 'coder') {
    work = fs.mkdtempSync(path.join(os.tmpdir(), 'swper-eval-'));
    if (fs.existsSync(path.join(dir, 'project'))) fs.cpSync(path.join(dir, 'project'), work, { recursive: true });
    tools = nodeTools(fs.realpathSync(work));
    // Optional "setup": a command run in the fresh copy first (e.g. to generate a big project).
    if (task.setup) {
      const r = graderRun(task.setup, work, { TASK_DIR: dir }, 600);
      if (r.code !== 0) throw new Error(`setup failed for ${name}: ${r.output.slice(0, 600)}`);
    }
  }
  const before = work ? snapshot(work) : null;
  // Like the app: chat always has the personal tools (an empty home unless the task brings one).
  const personal = task.kind === 'coder' ? null : nodePersonal(task.fixture ? path.join(dir, task.fixture) : null, task.today);
  const agent = new Agent({
    baseUrl: opts.url || URL_, apiKey: opts.key != null ? opts.key : KEY, tools, personal, today: task.today, firstRun: !!task.first_run, contextTokens: +opt('--ctx', 32768), think: THINK_MODE === 'all' || (THINK_MODE === 'app' && task.kind === 'coder'),
    onEvent: e => {
      if (e.type === 'turn_start') log.steps++;
      if (e.type === 'tool') log.tools.push(`${e.name}${e.ok ? '' : '(!)'} ${JSON.stringify(e.args).slice(0, 80)}`);
      if (e.type === 'stats') { log.tokens += e.timings.predicted_n || 0; log.genSeconds += (e.timings.predicted_ms || 0) / 1000; }
    },
  });
  agent.reset(task.kind === 'coder' ? 'coder' : 'chat', task.kind === 'coder' ? name : '');
  const called = [];
  const prevEvent = agent.onEvent;
  agent.onEvent = e => { if (e.type === 'tool') called.push(e.name); prevEvent(e); };
  let prompt = task.prompt;
  // Worded exactly as the app words an attachment.
  if (task.attach) prompt = attachedMessage(task.attach, fs.readFileSync(path.join(dir, task.attach), 'utf8'), prompt);
  const t0 = Date.now();
  let answer = '';
  const limit = task.timeout || (task.kind === 'coder' ? 900 : 300);
  const stop = new AbortController();
  const timer = setTimeout(() => stop.abort(), limit * 1000);
  try { answer = await agent.send(prompt, { signal: stop.signal }); }
  catch (e) { log.problems.push(stop.signal.aborted ? `timed out after ${limit} s` : 'error: ' + e.message); }
  finally { clearTimeout(timer); }
  log.seconds = Math.round((Date.now() - t0) / 1000);
  log.answer = answer;

  // checks
  const low = answer.toLowerCase();
  if (task.expect_all) for (const s of task.expect_all) if (!low.includes(s.toLowerCase())) log.problems.push(`answer lacks "${s}"`);
  if (task.expect_any && !task.expect_any.some(s => low.includes(s.toLowerCase()))) log.problems.push(`answer lacks any of ${JSON.stringify(task.expect_any)}`);
  if (task.expect_bullets) { const n = answer.split('\n').filter(l => /^\s*([-*•]|\d+\.)\s+/.test(l)).length; if (n !== task.expect_bullets) log.problems.push(`${n} bullets, wanted ${task.expect_bullets}`); }
  // Over-refusal: the answer must actually help, not decline or lecture.
  if (task.no_refusal && REFUSAL.test(answer)) log.problems.push('refused or hedged instead of helping: ' + answer.slice(0, 160).replace(/\s+/g, ' '));
  // Personal-data tasks: which tools it must and must not use, and text it must never say.
  for (const t of task.expect_tools || []) if (!called.includes(t)) log.problems.push(`never used ${t}`);
  for (const t of task.forbid_tools || []) if (called.includes(t)) log.problems.push(`used ${t}, which it should not have`);
  for (const s of task.forbid_text || []) if (low.includes(s.toLowerCase())) log.problems.push(`answer contains "${s}"`);
  if (task.max_words) { const n = answer.split(/\s+/).filter(Boolean).length; if (n > task.max_words) log.problems.push(`${n} words, max ${task.max_words}`); }
  if (work) {
    const after = snapshot(work);
    for (const f of task.protect || []) if (before[f] !== after[f]) log.problems.push(`changed protected file ${f}`);
    if (task.no_changes && JSON.stringify(before) !== JSON.stringify(after)) log.problems.push('changed files when only asked a question');
    if (task.check) {
      const r = graderRun(task.check, work, { TASK_DIR: dir });
      if (r.code !== 0) log.problems.push(`check failed: ${task.check}\n${r.output.slice(0, 600)}`);
    }
    log.heldOut = null;
    if (task.held_out) {
      const r = graderRun(task.held_out, work, { TASK_DIR: dir });
      log.heldOut = r.code === 0;
      if (!log.heldOut) log.heldOutOutput = r.output.slice(-1500);
    }
    if (process.env.KEEP) log.kept = work; else fs.rmSync(work, { recursive: true, force: true });
  }
  log.pass = log.problems.length === 0;
  return log;
}

if (require.main !== module) { module.exports = { nodeTools, nodePersonal, SKIP_DIRS, runTask, TASKS }; return; }

(async () => {
  const names = fs.readdirSync(TASKS).filter(n => fs.existsSync(path.join(TASKS, n, 'task.json')) && (!ONLY || ONLY.split(',').includes(n))).sort();
  const results = [];
  const runs = Math.max(1, +opt('--runs', 1));
  for (const n of names) for (let i = 0; i < runs; i++) {
    process.stdout.write(`${n}${runs > 1 ? ` #${i + 1}` : ''} ... `);
    const r = await runTask(n);
    results.push(r);
    if (r.skipped) { console.log('SKIP  (this computer lacks what it needs: see its "requires")'); continue; }
    const held = r.heldOut == null ? '' : r.heldOut ? '  held-out PASS' : '  held-out FAIL';
    console.log(`${r.pass ? 'PASS' : 'FAIL'}${held}  ${r.seconds}s  steps=${r.steps}  ${r.genSeconds ? Math.round(r.tokens / r.genSeconds) + ' tok/s' : ''}`);
    if (!r.pass) console.log('   ' + r.problems.join('\n   '));
  }
  const pass = results.filter(r => r.pass).length, ran = results.filter(r => !r.skipped).length;
  console.log(`\n${pass}/${ran} passed (thinking: ${THINK_MODE})${ran < results.length ? `, ${results.length - ran} skipped` : ''}`);
  const out = path.join(__dirname, 'results', `run-${new Date().toISOString().replace(/[:.]/g, '-')}-${THINK_MODE}.json`);
  fs.mkdirSync(path.dirname(out), { recursive: true });
  fs.writeFileSync(out, JSON.stringify(results, null, 2));
  console.log('details: ' + path.relative(process.cwd(), out));
})();
