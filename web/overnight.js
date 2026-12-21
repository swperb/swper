// Overnight jobs: hand swper a task, it works on its own branch while nobody watches, and leaves
// a morning report. This file is the job logic only; the host (the Mac app, or the Node test
// harness) supplies the agent, the tools for the job's worktree, and the place to save things.
(function (root) {
  'use strict';

  // Shell pieces that are fine after an allowed command in a pipe, e.g. `npm test 2>&1 | tail -40`.
  // Only filters that can't write files or run programs (no sed, awk or cat), and never as the
  // first command; with no paths, so they read only what's piped in.
  const SAFE_FILTERS = /^(head|tail|grep|egrep|sort|uniq|wc|cut|tr)(\s|$)/;
  // Things that are never run overnight, whatever the allow list says.
  const NEVER = /(^|\s)(sudo|curl|wget|ssh|scp|rsync|open|osascript|shutdown|reboot|launchctl|brew|pip install|npm install|npm i|gem install|cargo install|git push|git remote)\b|rm\s+-[a-z]*r[a-z]*f?\s+(\/|~)/;
  // Shell features that would run or write something the allow list never sees: a newline or a
  // lone & (a second command), $ and backticks (substitution, variables), <( >( (process
  // substitution), and redirection other than 2>&1 and /dev/null.
  function shellProblem(c) {
    if (/[\r\n]/.test(c)) return 'more than one line';
    if (/[`$]/.test(c)) return 'a $ or backtick';
    if (/[<>]\(/.test(c)) return 'process substitution';
    const rest = c.replace(/&&/g, ' ').replace(/\d?>&\d/g, ' ').replace(/\d?>\s*\/dev\/null/g, ' ').replace(/<\s*\/dev\/null/g, ' ');
    if (/&/.test(rest)) return 'a background &';
    if (/[<>]/.test(rest)) return 'redirection to a file';
    return '';
  }

  // Is this command allowed overnight? Every piece of a pipeline or && chain must start with an
  // allowed command (or, after a pipe, be a harmless filter like tail). Returns true, or a reason
  // string. The host checks the same rules again (desktop/src/jobs.rs), with the same test cases
  // (tests/fixtures/overnight-commands.json).
  function checkCommand(cmd, allowed) {
    const c = String(cmd || '').trim();
    if (!c) return 'Empty command.';
    const shell = shellProblem(c);
    if (NEVER.test(c) || shell) return `Not run: overnight jobs never run commands like this (${shell ? shell + ': ' : ''}${c.slice(0, 80)}). Note it for the morning report if it matters.`;
    const prefixes = (allowed || []).map(a => String(a).trim()).filter(Boolean);
    const plain = c.replace(/\d?>&\d/g, '').replace(/\d?>\s*\/dev\/null/g, '').replace(/<\s*\/dev\/null/g, '');
    const chain = plain.split(/\|\||&&|;/).map(p => p.trim()).filter(Boolean);
    for (const link of chain) {
      const pipe = link.split('|').map(p => p.trim()).filter(Boolean);
      for (let i = 0; i < pipe.length; i++) {
        const piece = pipe[i].replace(/^cd\s+[^\s]+\s*$/, 'cd');
        if (piece === 'cd' && !/^cd\s+(\/|~|\.\.)/.test(pipe[i])) continue;
        if (i > 0 && SAFE_FILTERS.test(piece) && !/(^|\s)(\/|~|\.\.)/.test(piece.replace(/^\S+/, ''))) continue;
        if (!prefixes.some(a => piece === a || piece.startsWith(a + ' '))) {
          return `Not run: "${piece.slice(0, 80)}" isn't on the list of commands allowed for this overnight job (${prefixes.join(', ') || 'none'}). Use an allowed command instead, or note in the morning report what you would have run and why.`;
        }
      }
    }
    return true;
  }

  // A project can name its own commands in .swper-commands: one per line, # for comments.
  function parseProjectCommands(text) {
    return String(text || '').split('\n').map(l => l.replace(/#.*/, '').trim()).filter(Boolean).slice(0, 20);
  }

  // Suggested commands from the files a project has, after any the project names itself.
  // The person edits the list before starting.
  function suggestCommands(files, declared) {
    const has = f => files.includes(f);
    const out = (declared || []).slice();
    if (has('package.json')) out.push('npm test', 'npm run build');
    if (has('pyproject.toml') || has('setup.py') || has('requirements.txt') || files.some(f => f.endsWith('.py'))) out.push('python3 -m unittest', 'python3 -m pytest');
    if (files.some(f => /\.(sln|csproj)$/.test(f))) out.push('dotnet build', 'dotnet test');
    if (has('Cargo.toml')) out.push('cargo build', 'cargo test');
    if (has('go.mod')) out.push('go build', 'go test');
    if (has('Makefile')) out.push('make test');
    if (has('Package.swift')) out.push('swift build', 'swift test');
    return [...new Set(out)];
  }

  const RULES = (allowed, branch) =>
    `This is an overnight job: nobody is watching, so don't stop to ask questions. Work on your own until the task is done and checked, or until you're truly blocked.\n` +
    `- You're on a separate branch (${branch}), so you can't break the person's own copy. Still keep changes focused on the task.\n` +
    `- Don't change how existing behavior looks or works unless the task asks for it. New options must leave the old default output exactly as it was.\n` +
    `- Put new tests where the project's existing tests live, and don't leave scratch files behind.\n` +
    `- Commands you may run: ${allowed.join(', ') || 'none'}. Others are declined; don't keep trying them. You can always delete or rewrite files with your file tools instead.\n` +
    `- If you have to make a judgment call, pick the safer, simpler option and note it for the morning report.\n` +
    `- Save progress and decisions with note as you go.`;

  const CHECK =
    `Before you finish, review your work like the person will in the morning:\n` +
    `1. Run the allowed test or build commands and read the results.\n` +
    `2. If the project has a program people run (a CLI, script or app you can run with the allowed commands), run it the ordinary way, without your new options, and make sure its output looks the same as before your change. Then try the new behavior.\n` +
    `3. Look at git diff: remove scratch files, stray debug output, and changes the task didn't ask for.\n` +
    `Fix anything wrong and check again. Only when all of that is clean, reply with the single word DONE.`;

  const REPORT =
    `Write the morning report for the person who handed you this job. Plain language, short, in this order:\n` +
    `## What I did\nOne or two sentences.\n` +
    `## Changes\nEach file changed and why, one line each.\n` +
    `## How I checked\nThe commands you ran and what they showed. Say plainly if something couldn't run here.\n` +
    `## Not done or unsure\nAnything left, any judgment calls you made, any risk. Write "Nothing." if there's nothing.\n` +
    `## Questions for you\nOnly real questions. Write "None." if there are none.\n` +
    `Don't use any tools for this; just write the report.`;

  // Runs one job. opts: agent (a SwperAgent.Agent with the job's tools), task, allowed (list of
  // command prefixes), branch, projectName, onPhase(name), maxSteps.
  async function runJob(opts) {
    const { agent, task, branch = 'swper/night', projectName = 'project' } = opts;
    const allowed = opts.allowed || [];
    const declined = [];
    const started = Date.now();
    agent.reset('coder', projectName);
    agent.maxSteps = opts.maxSteps || 300;
    agent.approve = async (cmd, o = {}) => {
      // Edits to swper's own code (Developer Mode): the person started this job, and it works on its
      // own branch that they review in the morning, so these don't wait for a click.
      if (o.self) return true;
      const r = checkCommand(cmd, allowed);
      if (r !== true) declined.push(String(cmd).slice(0, 200));
      return r;
    };
    const phase = n => { try { opts.onPhase && opts.onPhase(n); } catch (_) {} };

    let checks = 0, failed = null;
    try {
      phase('working');
      await agent.send(`${task}\n\n${RULES(allowed, branch)}`, { signal: opts.signal });
      if (allowed.length) {
        while (checks < 3) {
          checks++;
          phase('checking');
          agent.maxSteps = Math.max(agent.maxSteps, 40);
          const answer = await agent.send(CHECK, { signal: opts.signal });
          if (/^\W*DONE\W*$/i.test(answer.trim()) || /\bDONE\W*$/.test(answer.trim())) break;
        }
      }
    } catch (e) {
      if (!e.modelFailed) throw e;
      failed = e.message;
    }
    phase('reporting');
    let report;
    if (failed) {
      report = `## What I did\nI had to stop early: ${failed}. Whatever I changed before that is on the branch, but it hasn't been checked.\n` +
        `## Not done or unsure\nThe task may be unfinished. Look at the changes before keeping them, or run the job again.`;
    } else {
      const toolsWere = agent.tools;
      agent.tools = null;   // the report is writing only
      try { report = await agent.send(REPORT, { signal: opts.signal }); } finally { agent.tools = toolsWere; }
    }
    phase('done');
    return { report, declined, checks, minutes: Math.round((Date.now() - started) / 60000), notes: agent.notes.slice() };
  }

  const api = { runJob, checkCommand, suggestCommands, parseProjectCommands, RULES, CHECK, REPORT };
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  else root.SwperOvernight = api;
})(typeof globalThis !== 'undefined' ? globalThis : this);
