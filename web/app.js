// swper UI. Talks to its host (the Swift shell or the Tauri app) through call(op, args)
// and to the local model server over 127.0.0.1.
(function () {
  'use strict';
  const $ = id => document.getElementById(id);
  // Two hosts: the Mac app (Swift, WKWebView) and the desktop app (Rust, Tauri; see desktop/).
  const mac = window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.swper;
  const tauri = window.__TAURI_INTERNALS__;
  const bridge = mac || tauri;
  const call = (op, args = {}) => mac ? mac.postMessage({ op, args })
    : tauri ? tauri.invoke('swper', { op, args }).catch(e => { throw new Error(typeof e === 'string' ? e : (e && e.message) || String(e)); })
    : Promise.reject(new Error('Open swper as an app to use this.'));

  // The quick bar (Option+Space, web/bar.js) is this page in a second window: the host marks it,
  // the UI preview uses ?bar=1.
  const BAR = !!window.__SWPER_BAR || new URLSearchParams(location.search).has('bar');
  const state = { unsandboxed: new Set(), sandboxNext: null, outputs: new Set(), night: null, busy: false, abort: null, attachment: null, project: null, autoRun: false, cfg: null,
    chatId: '', gmail: { configured: false, connected: false, email: '' }, mailAsked: false };
  let agent = null;

  // ---------- small helpers ----------
  const esc = s => String(s).replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  // Yes/no questions. In the Tauri app the web view's confirm() says yes without asking, so the
  // host shows a real dialog ("ask"); the Mac app's web view shows confirm() itself.
  // Messages too: the Tauri web view's alert() shows nothing, so errors vanished. There the host
  // shows them as a system dialog ("tell"); nothing waits for it to close, as with alert().
  if (window.__TAURI_INTERNALS__) window.alert = message => { call('tell', { message: String(message == null ? '' : message) }).catch(() => {}); };
  // The .swper notes swper wrote itself (by hash), so notes that came with a project are told apart.
  const NOTES_KEY = 'swper.knownNotes';
  const notesStore = {
    known: h => { try { return JSON.parse(localStorage.getItem(NOTES_KEY) || '[]').includes(h); } catch (_) { return false; } },
    add: h => { try { const a = JSON.parse(localStorage.getItem(NOTES_KEY) || '[]').filter(x => x !== h); a.push(h); localStorage.setItem(NOTES_KEY, JSON.stringify(a.slice(-300))); } catch (_) {} },
  };
  // Things said once per computer (the privacy line, a permission heads-up), kept in localStorage.
  const once = {
    seen: k => { try { return localStorage.getItem('swper.once.' + k) === '1'; } catch (_) { return false; } },
    mark: k => { try { localStorage.setItem('swper.once.' + k, '1'); } catch (_) {} },
  };
  // The first two chats get the first-run guidance (agent.js FIRST_RUN); after that it costs
  // reliability on a small model for nothing.
  function firstRunChat() {
    let n = 0; try { n = +localStorage.getItem('swper.chatsStarted') || 0; localStorage.setItem('swper.chatsStarted', String(n + 1)); } catch (_) {}
    return n < 2;
  }
  const onMac = () => !state.cfg || state.cfg.host !== 'tauri' || state.cfg.os === 'macos';
  async function askYesNo(message, ok = 'OK') {
    if (window.__TAURI_INTERNALS__) { try { return !!(await call('ask', { message, ok })); } catch (e) { console.error('ask failed', e); return false; } }
    return confirm(message);
  }
  function el(tag, cls, html) { const e = document.createElement(tag); if (cls) e.className = cls; if (html != null) e.innerHTML = html; return e; }
  function scrollDown() { const l = $('log'); if (l.scrollHeight - l.scrollTop - l.clientHeight < 200) l.scrollTop = l.scrollHeight; }

  // Minimal Markdown: escape everything first, then add a few safe tags.
  function md(src) {
    const blocks = [];
    let s = String(src).replace(/```[^\n]*\n([\s\S]*?)(```|$)/g, (_, code) => { blocks.push(code.replace(/\n$/, '')); return `\u0000${blocks.length - 1}\u0000`; });
    // Plain-text math: $10^{22}$ -> 10<sup>22</sup>, \times -> ×  (models sometimes slip into LaTeX)
    s = s.replace(/\$\$?([^$\n]{1,120}?)\$\$?/g, (m, x) => /[\\^_{}]/.test(x) ? '\u0001' + x + '\u0002' : m);
    s = esc(s);
    s = s.replace(/\u0001([^\u0002]*)\u0002/g, (_, x) => x
      .replace(/\\times/g, '×').replace(/\\cdot/g, '·').replace(/\\approx/g, '≈').replace(/\\le(q)?/g, '≤').replace(/\\ge(q)?/g, '≥')
      .replace(/\\(text|mathrm)\{([^}]*)\}/g, '$2').replace(/\\,/g, ' ')
      .replace(/\^\{([^}]*)\}/g, '<sup>$1</sup>').replace(/\^(\w+)/g, '<sup>$1</sup>')
      .replace(/_\{([^}]*)\}/g, '<sub>$1</sub>').replace(/[{}]/g, ''));
    const inline = t => t
      .replace(/`([^`]+)`/g, '<code>$1</code>')
      .replace(/(^|[^\w`>])(\d+)\^(\d{1,3})(?![\w^])/g, '$1$2<sup>$3</sup>')
      .replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>')
      .replace(/(^|[^*])\*([^*\s][^*]*)\*/g, '$1<em>$2</em>')
      .replace(/\[([^\]]+)\]\((https?:\/\/[^)\s]+)\)/g, '<a href="$2">$1</a>');
    const out = [];
    let list = null, para = [], table = [];
    const flushPara = () => { if (para.length) { out.push('<p>' + inline(para.join('<br>')) + '</p>'); para = []; } };
    const flushList = () => { if (list) { out.push(`<${list.t}>` + list.items.map(i => '<li>' + inline(i) + '</li>').join('') + `</${list.t}>`); list = null; } };
    const flushTable = () => {
      if (!table.length) return;
      const rows = table.filter(r => !/^\|?\s*:?-{2,}/.test(r)).map(r => r.replace(/^\||\|$/g, '').split('|').map(c => inline(c.trim())));
      out.push('<table>' + rows.map((r, i) => '<tr>' + r.map(c => i ? `<td>${c}</td>` : `<th>${c}</th>`).join('') + '</tr>').join('') + '</table>');
      table = [];
    };
    for (const line of s.split('\n')) {
      let m;
      if (/^\u0000\d+\u0000$/.test(line.trim())) { flushPara(); flushList(); flushTable(); out.push(line.trim()); continue; }
      if (/^\s*\|.*\|\s*$/.test(line)) { flushPara(); flushList(); table.push(line.trim()); continue; } else flushTable();
      if ((m = line.match(/^(#{1,4})\s+(.*)/))) { flushPara(); flushList(); out.push(`<h${m[1].length + 1}>${inline(m[2])}</h${m[1].length + 1}>`); continue; }
      if ((m = line.match(/^\s*([-*•]|\d+[.)])\s+(.*)/))) {
        flushPara(); const t = /\d/.test(m[1]) ? 'ol' : 'ul';
        if (!list || list.t !== t) { flushList(); list = { t, items: [] }; }
        list.items.push(m[2]); continue;
      }
      if (!line.trim()) { flushPara(); flushList(); continue; }
      if (list && /^\s{2,}/.test(line)) { list.items[list.items.length - 1] += ' ' + line.trim(); continue; }
      flushList(); para.push(line);
    }
    flushPara(); flushList(); flushTable();
    return out.join('\n').replace(/\u0000(\d+)\u0000/g, (_, i) => `<pre><code>${esc(blocks[+i])}</code></pre>`);
  }

  // One hunk: trim the common start and end, show what is left.
  function diffHtml(before, after) {
    const a = (before || '').split('\n'), b = (after || '').split('\n');
    let p = 0; while (p < a.length && p < b.length && a[p] === b[p]) p++;
    let s = 0; while (s < a.length - p && s < b.length - p && a[a.length - 1 - s] === b[b.length - 1 - s]) s++;
    const ctx = 2, lines = [];
    for (let i = Math.max(0, p - ctx); i < p; i++) lines.push(`<span>  ${esc(a[i])}</span>`);
    for (let i = p; i < a.length - s; i++) lines.push(`<span class="del">- ${esc(a[i])}</span>`);
    for (let i = p; i < b.length - s; i++) lines.push(`<span class="add">+ ${esc(b[i])}</span>`);
    for (let i = a.length - s; i < Math.min(a.length, a.length - s + ctx); i++) lines.push(`<span>  ${esc(a[i])}</span>`);
    return `<div class="diff">${lines.slice(0, 400).join('\n')}</div>`;
  }

  // ---------- rendering a reply ----------
  // Like a Claude Code transcript: what swper says stays in view, and each run of steps between
  // two pieces of text folds into one quiet line ("Edited and read app.js +12 −3 ›") that opens
  // to show every step. Things that need the person (approvals, failures) are shown in full.
  let cur = null;
  function startAssistant() {
    $('welcome').classList.add('hidden');
    const root = el('div', 'msg assistant');
    $('log').appendChild(root);
    cur = { root, group: null, live: null, text: '', thinking: null, counts: { read: 0, change: 0, run: 0 }, edits: [], lastRun: null,
      found: new Map(), personal: new Set() };
    return cur;
  }
  // The live line at the end of the chat while swper works: what it is doing, and for how long.
  const working = { node: null, timer: null, start: 0 };
  function showWorking(text) {
    if (!working.node) {
      working.node = el('div', 'working', '<span class="dots"><i></i><i></i><i></i></span><span class="wtext"></span><span class="wtime"></span>');
      working.start = Date.now(); working.timer = setInterval(tickWorking, 1000);
    }
    if (!(working.slowUntil > Date.now())) working.node.querySelector('.wtext').textContent = text;
    tickWorking();
    if ($('log').lastChild !== working.node) $('log').appendChild(working.node);   // always last
    scrollDown();
  }
  function tickWorking() {
    if (!working.node) return;
    const t = Math.floor((Date.now() - working.start) / 1000);
    // A slow computer: say so once, plainly, and keep showing it working.
    if (t >= 20 && cur && !cur.text && !state.saidSlow) {
      state.saidSlow = true;
      working.node.querySelector('.wtext').textContent = 'Still working. This computer takes a little longer, but it’s on it';
      working.slowUntil = Date.now() + 15000;
    }
    working.node.querySelector('.wtime').textContent = t < 60 ? `${t}s` : `${Math.floor(t / 60)}m ${t % 60}s`;
  }
  function hideWorking() { if (working.node) { clearInterval(working.timer); working.node.remove(); working.node = null; } }
  function thinking(on) { if (on) showWorking('Thinking'); }
  // The current run of steps, or a new one.
  function group() {
    if (!cur.group) {
      const g = el('details', 'group', '<summary><span class="spin"></span><span class="gtext"></span><span class="gdiff"></span></summary>');
      g.steps = el('div', 'steps'); g.appendChild(g.steps); g.items = [];
      cur.root.appendChild(g); cur.group = g;
    }
    return cur.group;
  }
  const base = p => String(p || '').replace(/\/+$/, '').split('/').pop() || p;
  // Past tense once a step is done; each kind of step is said once per line.
  const STEP_KIND = {
    read_file: 'read', outline: 'read', read_found_file: 'read', edit_file: 'edited', list_files: 'listed',
    run_command: 'run', search: 'search', find_files: 'find', update_plan: 'plan', ask_user: 'ask', record_decision: 'decision',
    note: 'note', find_my_files: 'myfiles', calendar_events: 'calendar', search_mail: 'mail', read_mail: 'readmail',
  };
  function phrase(kind, items) {
    const files = [...new Set(items.map(x => base(x.args.path)).filter(Boolean))];
    const obj = files.length === 1 ? files[0] : plural(files.length, 'file', 'files');
    const n = items.length;
    switch (kind) {
      case 'read': return { verb: 'read', obj };
      case 'edited': return { verb: 'edited', obj };
      case 'created': return { verb: 'created', obj };
      case 'listed': {
        const dirs = [...new Set(items.map(x => x.args.path && x.args.path !== '.' ? base(x.args.path) : 'the project'))];
        return { verb: 'listed', obj: dirs.length === 1 ? dirs[0] : plural(dirs.length, 'folder', 'folders') };
      }
      case 'run': {
        // The last check says how it went: "all 12 tests passed", "the build failed (3 errors)".
        const last = [...items].reverse().find(x => x.check);
        if (!last) return { text: n === 1 ? 'ran a command' : `ran ${n} commands` };
        const k = last.check;
        if (k.kind === 'test' && k.total != null) return { text: k.failed ? `${k.failed} of ${plural(k.total, 'test', 'tests')} failed` : k.total === 1 ? 'the test passed' : `all ${k.total} tests passed` };
        if (k.kind === 'test') return { text: k.ok ? 'the tests passed' : 'some tests failed' };
        return { text: k.ok ? 'the build passed' : k.errors ? `the build failed (${plural(k.errors, 'error', 'errors')})` : 'the build failed' };
      }
      case 'planned': return { text: 'planned the solution' };
      case 'search': return { text: n === 1 ? 'searched the code' : `searched the code ${n} times` };
      case 'find': return { text: 'looked for files' };
      case 'plan': return { text: 'updated the task list' };
      case 'ask': return { text: 'asked you' };
      case 'decision': return { text: n === 1 ? 'recorded a decision' : `recorded ${n} decisions` };
      case 'note': return { text: 'took a note' };
      case 'myfiles': return { text: 'searched your files' };
      case 'calendar': return { text: 'checked your calendar' };
      case 'mail': return { text: 'searched your mail' };
      case 'readmail': return { text: n === 1 ? 'read an email' : `read ${n} emails` };
      default: return { text: 'used ' + items[0].name };
    }
  }
  function groupSummary(g) {
    const kinds = new Map();
    for (const x of g.items) {
      const k = x.name === 'write_file' ? (/^PLAN\.md$/i.test(base(x.args.path)) ? 'planned' : x.created ? 'created' : 'edited') : (STEP_KIND[x.name] || x.name);
      if (!kinds.has(k)) kinds.set(k, []);
      kinds.get(k).push(x);
    }
    const ps = [...kinds].map(([k, items]) => phrase(k, items));
    let text;
    // "Edited and read app.js": file steps on the same file share it.
    if (ps.length > 1 && ps.every(p => p.verb) && ps.every(p => p.obj === ps[0].obj)) {
      text = ps.map(p => p.verb).join(', ').replace(/, ([^,]*)$/, ' and $1') + ' ' + ps[0].obj;
    } else text = ps.map(p => p.text || p.verb + ' ' + p.obj).join(', ');
    const running = g.items.some(x => !x.done);
    g.classList.toggle('running', running);
    g.querySelector('.gtext').textContent = text[0].toUpperCase() + text.slice(1);
    const adds = g.items.reduce((t, x) => t + (x.adds || 0), 0), dels = g.items.reduce((t, x) => t + (x.dels || 0), 0);
    g.querySelector('.gdiff').innerHTML = (adds ? `<span class="add">+${adds}</span>` : '') + (dels ? `<span class="del">−${dels}</span>` : '');
  }
  // What the working line says during each step.
  const DOING = {
    read_file: a => `Reading ${base(a.path)}`, outline: a => `Reading ${base(a.path)}`, read_found_file: a => `Reading ${base(a.path)}`,
    edit_file: a => `Editing ${base(a.path)}`, write_file: a => /^PLAN\.md$/i.test(base(a.path)) ? 'Planning the solution' : `Writing ${base(a.path)}`, list_files: () => 'Looking at the files',
    find_files: () => 'Finding files', search: a => `Searching for “${a.pattern || ''}”`,
    run_command: a => ({ test: 'Running the tests', build: 'Checking the build' })[SwperAgent.checkKind(a.command)] || `Running ${String(a.command || '').slice(0, 60)}`,
    update_plan: () => 'Updating the task list', ask_user: () => 'Asking you', record_decision: () => 'Recording a decision', note: () => 'Taking a note',
    find_my_files: () => 'Searching your files', calendar_events: () => 'Checking your calendar', search_mail: () => 'Searching your mail', read_mail: () => 'Reading an email',
  };
  // Lines added and removed by one edit (the same trim as diffHtml).
  function diffCount(before, after) {
    if (before == null) return { adds: (after || '').split('\n').length, dels: 0 };
    const a = before.split('\n'), b = (after || '').split('\n');
    let p = 0; while (p < a.length && p < b.length && a[p] === b[p]) p++;
    let s = 0; while (s < a.length - p && s < b.length - p && a[a.length - 1 - s] === b[b.length - 1 - s]) s++;
    return { adds: b.length - s - p, dels: a.length - s - p };
  }
  function plural(n, one, many) { return `${n} ${n === 1 ? one : many}`; }
  const TOOL_LABEL = {
    update_plan: a => a.items ? 'update the task list' : 'tick a step',
    ask_user: a => `ask: ${a.question || ''}`,
    record_decision: a => `decision: ${a.decision || ''}`,
    list_files: a => `list ${a.path || '.'}`,
    read_file: a => `read ${a.path}`,
    outline: a => `outline ${a.path}`,
    find_files: a => `find ${a.pattern}`,
    note: a => `note: ${String(a.text || '').slice(0, 60)}`,
    search: a => `search “${a.pattern}”`,
    edit_file: a => `edit ${a.path}`,
    write_file: a => `write ${a.path}`,
    run_command: a => `run ${a.command}`,
    find_my_files: a => `search your files for “${a.query}”`,
    read_found_file: a => `read ${a.path}`,
    calendar_events: a => `check your calendar ${a.from}${a.to && a.to !== a.from ? ' to ' + a.to : ''}`,
    search_mail: a => `search your mail for “${a.query}”${a.days ? ` (last ${a.days} day${a.days == 1 ? '' : 's'})` : ''}`,
    read_mail: () => 'read an email',
  };

  function onEvent(e) {
    if (!cur) return;
    if (e.type === 'turn_start' || e.type === 'tool' || e.type === 'plan' || e.type === 'done' || e.type === 'token') saveSoon();
    switch (e.type) {
      case 'turn_start': thinking(true); break;   // until words or a step arrive
      case 'struggling': offerMidTask(); break;
      case 'green': saveCheckpoint(e.command); break;
      case 'repair_stop': offerGoBack(); break;
      case 'reasoning':
        if (!cur.live && !(cur.group && cur.group.classList.contains('running'))) thinking(true);
        break;
      case 'token':
        showWorking('Writing');
        if (!cur.live) { cur.live = el('div', 'body'); cur.root.appendChild(cur.live); cur.text = ''; cur.group = null; }
        cur.text += e.text; cur.live.innerHTML = md(cur.text); scrollDown(); break;
      case 'tool_start': {
        permissionHeadsUp(e.name);
        // Text before a step stays in view; the step joins the current run of steps.
        showWorking((DOING[e.name] || (() => 'Working'))(e.args || {})); cur.live = null; cur.text = '';
        const g = group();
        const d = el('details', 'tool', `<summary><span>${esc((TOOL_LABEL[e.name] || (() => e.name))(e.args))}</span><span class="st">…</span></summary>`);
        d.dataset.id = e.id; g.steps.appendChild(d);
        g.items.push({ id: e.id, name: e.name, args: e.args || {}, done: false });
        groupSummary(g); scrollDown(); break;
      }
      case 'tool': {
        const g = group();
        let item = g.items.find(x => x.id === e.id);
        if (!item) { item = { id: e.id, name: e.name, args: e.args || {} }; g.items.push(item); }
        item.done = true; item.ok = e.ok; if (e.check) item.check = e.check;
        if ((e.name === 'edit_file' || e.name === 'write_file') && e.ok) addOutput(e.args.path);
        if (e.files) for (const f of e.files) cur.found.set(f.path, f);
        if (['find_my_files', 'calendar_events', 'search_mail'].includes(e.name)) cur.personal.add(e.name);
        showWorking('Thinking');
        const d = [...cur.root.querySelectorAll('details.tool')].find(x => x.dataset.id === e.id) || g.steps.appendChild(el('details', 'tool', `<summary><span>${esc(e.name)}</span><span class="st"></span></summary>`));
        const st = d.querySelector('.st');
        const declined = e.name === 'run_command' && String(e.result).startsWith('The user declined');
        st.className = 'st ' + (e.ok ? 'ok' : 'bad');
        st.textContent = e.name === 'run_command' ? (e.ok ? 'passed' : declined ? 'skipped' : 'failed') : (e.ok ? '' : 'error');
        const pre = el('pre');
        if ((e.name === 'edit_file' || e.name === 'write_file') && e.ok) {
          pre.innerHTML = diffHtml(e.before, e.after);
          Object.assign(item, diffCount(e.before, e.after), { created: e.before == null });
          cur.counts.change = new Set([...cur.edits.map(x => x.path), e.args.path]).size;
          cur.edits.push({ path: e.args.path, before: e.before });
        } else {
          pre.textContent = e.full != null ? e.full : e.result;   // the person sees the whole log; the model gets the error lines
          if ((e.name === 'read_file' || e.name === 'read_found_file' || e.name === 'read_mail') && e.ok) cur.counts.read++;
          if (e.name === 'run_command' && !declined) {
            const run = { ok: e.ok, cmd: e.args.command, out: e.full != null ? e.full : e.result };
            const isCheck = /\b(test|tests|pytest|unittest|jest|vitest|mocha|spec|check|lint|build|tsc|cargo|go|make|npm|node|python3?\s+[\w./-]+\.py)\b/.test(run.cmd);
            if (isCheck || !cur.lastRun) cur.lastRun = run;
          }
        }
        d.appendChild(pre); groupSummary(g); break;
      }
      case 'plan': {
        // The task list: one card under the reply, updated in place.
        const card = planCard(e.items);
        if (cur.plan) cur.plan.replaceWith(card); else cur.root.after(card);
        cur.plan = card; scrollDown(); break;
      }
      case 'done':
        if (!cur.live && e.text) { cur.live = el('div', 'body'); cur.live.innerHTML = md(e.text); cur.root.appendChild(cur.live); }
        finishReply(); break;
      case 'delivered': onDelivered(e.ids); break;
      case 'lesson': {
        const box = el('div', 'notice lesson', '<strong>Lesson saved for next time</strong> (.swper/lessons.md):<ul>' + e.items.map(x => `<li>${esc(x)}</li>`).join('') + '</ul>');
        cur.root.appendChild(box); scrollDown(); break;
      }
      case 'notice':
        // Once per reply: the same note three times is noise.
        if (![...cur.root.querySelectorAll(':scope > .notice')].some(n => n.textContent === e.text)) cur.root.appendChild(el('div', 'notice', esc(e.text)));
        break;
      case 'checks': {
        // Once per project, calmly: how swper will check its work.
        const key = 'checks.' + ((state.project && state.project.path) || '') + '.' + e.main;
        if (!once.seen(key)) { once.mark(key); cur.root.appendChild(el('div', 'notice', `swper will check its work with <code>${esc(e.main)}</code>.`)); }
        break;
      }
      case 'mail_empty': if (state.gmail.configured && !state.gmail.connected) state.offerGmailAfter = true; break;
    }
  }

  // Stops the spinners: a step that never finished counts as stopped.
  function settle() {
    hideWorking();
    for (const g of cur.root.querySelectorAll('details.group')) {
      for (const x of g.items) if (!x.done) { x.done = true; x.ok = false; }
      groupSummary(g);
    }
  }
  // End of a reply: settle the steps, then surface only what needs attention.
  function finishReply() {
    settle();
    if (cur.lastRun && !cur.lastRun.ok) {
      cur.root.appendChild(el('div', 'attention', `The last check still fails: <code>${esc(cur.lastRun.cmd)}</code>. Open the steps above to see the output.`));
    }
    const undoable = cur.edits.filter(x => x.before != null);
    const created = cur.edits.filter(x => x.before == null).map(x => x.path);
    if (cur.edits.length) {
      const bar = el('div', 'changes');
      const files = [...new Set(cur.edits.map(x => x.path))];
      bar.appendChild(el('span', '', 'Changed ' + files.map(f => `<code>${esc(f)}</code>`).join(', ')));
      if (undoable.length) {
        const btn = el('button', 'btn', 'Undo');
        const edits = undoable.slice();
        btn.onclick = async () => {
          try {
            const first = new Map();               // earliest "before" per file
            for (const x of edits) if (!first.has(x.path)) first.set(x.path, x.before);
            for (const [path, before] of first) await call('write', { path, content: before });
            btn.textContent = 'Undone'; btn.disabled = true;
            agent.messages.push({ role: 'user', content: `(Note: I undid your changes to ${[...first.keys()].join(', ')}. Those files are back to how they were.)` });
            agent.messages.push({ role: 'assistant', content: 'Understood, those changes are undone.' });
            if (created.length) bar.appendChild(el('span', 'hint', ` New files were kept: ${esc(created.join(', '))}`));
          } catch (err) { btn.textContent = 'Could not undo: ' + err.message; }
        };
        bar.appendChild(btn);
      }
      cur.root.appendChild(bar);
    }
    const named = foundCards();
    privacyLine();
    if (named) nextStep();
    if (state.offerGmailAfter) {
      state.offerGmailAfter = false;
      if (!state.mailAsked) { state.mailAsked = true; gmailCard(cur.root, { after: true }); }
    }
    scrollDown();
  }

  // ---------- the person's own things: shown, not described ----------
  // One line before macOS asks for a permission, so the system prompt isn't a surprise. Once each.
  function permissionHeadsUp(tool) {
    if (!onMac() || !cur) return;
    const mail = tool === 'search_mail' && !state.gmail.connected;
    const say = { find_my_files: ['files', 'macOS may ask once for each folder swper looks in, like Documents. That only lets it look; it can’t change anything.'],
      calendar_events: ['calendar', 'To look in your calendar, macOS will ask you once.'] }[tool] || (mail ? ['mail', 'To look in Apple Mail, macOS will ask you once.'] : null);
    if (!say || once.seen('perm.' + say[0])) return;
    once.mark('perm.' + say[0]);
    cur.root.appendChild(el('div', 'notice', esc(say[1])));
  }

  // The files the answer names, as cards: a picture of each, where it is, and one click to it.
  function foundCards() {
    if (!cur.found.size) return;
    const said = [...cur.root.querySelectorAll('.body')].map(b => b.textContent).join(' ').toLowerCase();
    const name = p => base(p).toLowerCase();
    const stem = p => name(p).replace(/\.[a-z0-9]{1,5}$/, '');
    const named = [...cur.found.values()].filter(f => said.includes(name(f.path)) || (stem(f.path).length > 3 && said.includes(stem(f.path)))).slice(0, 3);
    if (!named.length) return false;
    // The card shows where it is: in the answer, a path becomes just the file's name.
    const folderOf = p => String(p).replace(/\/[^/]*$/, '');
    const plainFolder = p => p.replace(/^~\/?/, '').replace(/\/+$/, '').split('/').join(' › ') || 'your home folder';
    for (const c of cur.root.querySelectorAll('.body code')) {
      const t = c.textContent.trim().replace(/[\u2010-\u2014]/g, '-');
      const f = named.find(x => t === x.path || t === base(x.path) || t.endsWith('/' + base(x.path)));
      if (f) { c.replaceWith(el('strong', '', esc(base(f.path)))); continue; }
      const d = named.find(x => t.replace(/\/+$/, '') === folderOf(x.path));
      if (d) c.replaceWith(document.createTextNode(plainFolder(folderOf(d.path))));
    }
    const box = el('div', 'found');
    for (const f of named) box.appendChild(fileCard(f));
    cur.root.appendChild(box);
    return true;
  }
  // After the first find: one next step that builds on it.
  function nextStep() {
    if (!once.seen('firstFind')) {
      once.mark('firstFind');
      const next = el('div', 'nextstep', '<span>Next, try asking about your week:</span>');
      const b = el('button', 'idea', 'What’s on my calendar this week?');
      b.onclick = () => { next.remove(); send('What’s on my calendar this week?'); };
      next.appendChild(b); cur.root.appendChild(next);
    }
  }
  function fileCard(f) {
    const card = el('div', 'fcard');
    const img = el('img', 'thumb icon'); img.alt = '';
    const where = String(f.path).replace(/^~\//, '').split('/').slice(0, -1).join(' › ') || 'your home folder';
    const when = (d => isNaN(d) ? '' : d.toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric' }))(new Date(String(f.modified) + 'T12:00:00'));
    const meta = el('div', 'fmeta', `<div class="fname">${esc(base(f.path))}</div><div class="fwhere">in ${esc(where)}${when ? ' · changed ' + esc(when) : ''}</div>`);
    const row = el('div', 'actions');
    const open = el('button', 'btn primary', 'Open');
    const show = el('button', 'btn', onMac() ? 'Show in Finder' : 'Show in folder');
    const act = action => async () => { try { await call('foundFile', { path: f.path, action }); } catch (err) { meta.querySelector('.fwhere').textContent = err.message; } };
    open.onclick = act('open'); show.onclick = act('reveal');
    row.append(open, show); card.append(img, meta, row);
    call('foundFile', { path: f.path, action: 'thumb' }).then(src => { if (src) { img.src = src; if (!/^data:image\/png/.test(src) || /\.(jpe?g|png|heic|gif|webp|tiff?)$/i.test(f.path)) img.classList.remove('icon'); } else img.remove(); }).catch(() => img.remove());
    return card;
  }
  // Right after swper first looks through their things: where that happened, once, and true.
  // Files, calendar and Apple Mail are read on this computer; Gmail comes from Google's servers.
  function privacyLine() {
    const p = cur.personal;
    if (!p.size) return;
    const gmail = p.has('search_mail') && state.gmail.connected;
    if (gmail && !once.seen('privacy.gmail')) {
      once.mark('privacy.gmail');
      cur.root.appendChild(el('div', 'notice', 'Your email was read on this computer, not by someone else’s AI.'));
    } else if (!gmail && !once.seen('privacy.local')) {
      once.mark('privacy.local');
      cur.root.appendChild(el('div', 'notice', 'That search ran on this computer. Nothing was sent anywhere.'));
    }
  }

  // Asks the user before a command runs. After swper has read the person's own files or mail
  // (o.untrusted), it always asks, for edits too, even with "Run commands without asking".
  // The project's own build and test commands (o.check, from SwperAgent.autoRunCheck) run without
  // asking too: they are how swper checks its work, and the project already declares them.
  // Those checks run in the host's sandbox (no internet, writes only in the project and the
  // toolchains' caches; Mac only). Where there is no sandbox, or the sandbox stopped this command
  // before, they ask like any other command.
  // Changes to swper itself (Developer Mode, o.self) always ask too, and say what they change.
  function approve(cmd, o = {}) {
    if (state.autoRun && !o.untrusted && !o.self) return Promise.resolve(true);
    if (o.check && !o.untrusted && !o.self && state.cfg && state.cfg.os === 'macos' && !state.unsandboxed.has(cmd)) { state.sandboxNext = cmd; return Promise.resolve(true); }
    return new Promise(resolve => {
      const where = state.project ? ` in <strong>${esc(state.project.name)}</strong>` : '';
      const why = o.untrusted ? '<div class="hint">It read your files or mail in this chat, so it asks first.</div>'
        : o.self ? '<div class="hint">This changes swper itself (Developer Mode). swper reloads with it once it\'s done.</div>' : '';
      const verb = o.self ? 'change itself' : o.kind && o.kind !== 'run_command' ? 'do this' : 'run this';
      const box = el('div', 'approve', `<div>swper wants to ${verb}${where}:</div><pre>${esc(cmd)}</pre>${why}`);
      const row = el('div', 'actions');
      const done = (v, always) => { if (always) { state.autoRun = true; $('autoRun').checked = true; } box.querySelectorAll('button').forEach(b => b.disabled = true); box.classList.add('hidden'); resolve(v); };
      const yes = el('button', 'btn primary', 'Run it'); yes.onclick = () => done(true);
      const all = el('button', 'btn', 'Always run in this project'); all.onclick = () => done(true, true);
      const no = el('button', 'btn', "Don't run"); no.onclick = () => done(false);
      if (o.untrusted || o.self) { yes.textContent = o.self ? 'Allow' : 'Allow once'; no.textContent = "Don't allow"; row.append(yes, no); }
      else row.append(yes, all, no);
      box.appendChild(row);
      cur.root.appendChild(box); scrollDown(); yes.focus();
      // The phone sees it too, with the same words, but never "Always run" (that's a setting).
      remoteCard(box, { kind: o.kind && o.kind !== 'run_command' ? 'change' : 'run', title: `swper wants to ${verb}${state.project ? ' in ' + state.project.name : ''}:`,
        body: cmd, warn: o.untrusted ? 'It read your files or mail in this chat, so it asks first.' : '' }, [yes, no]);
    });
  }

  // swper asks the person to choose (ask_user): a card with the options, plus a box for another answer.
  function ask(question, options) {
    return new Promise(resolve => {
      const box = el('div', 'card ask', `<h3>${esc(question)}</h3>`);
      const row = el('div', 'actions');
      const done = v => { state.pendingAsk = null; box.querySelectorAll('button,textarea').forEach(b => b.disabled = true); row.remove(); other.remove(); box.appendChild(el('p', 'answered', 'You chose: ' + esc(v))); box.classList.add('done'); saveSoon(); resolve(v); };
      options.forEach((o, i) => { const b = el('button', i ? 'btn' : 'btn primary', esc(o)); b.onclick = () => done(o); row.appendChild(b); });
      const other = el('div', 'other');
      const ta = el('textarea'); ta.rows = 2; ta.placeholder = options.length ? 'Or type another answer…' : 'Type a word or two…';
      const go = el('button', 'btn', 'Send answer'); go.onclick = () => { if (ta.value.trim()) done(ta.value.trim()); };
      ta.onkeydown = e => { if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); go.click(); } };
      other.append(ta, go);
      box.append(row, other);
      (cur ? cur.root : $('log')).appendChild(box); scrollDown();
      state.pendingAsk = done;   // a message typed in the main box answers the question
      remoteCard(box, { kind: 'ask', title: question }, [...row.querySelectorAll('button')], v => done(v), go);
    });
  }

  // ---------- sending ----------
  async function send(text, o = {}) {
    text = text.trim();
    if (!text) return;
    if (state.pendingAsk) { state.pendingAsk(text); $('input').value = ''; autosize(); return; }
    // While swper works on a reply, a new message waits in the queue and joins at its next step.
    if (state.busy && !state.night && agent && !state.attachment && !state.cardWaiting) return queueMessage(text);
    if (state.busy || state.cardWaiting) return;
    // Typing a new message instead of picking Resume or Retry counts as Dismiss.
    if (state.interrupted && state.interrupted.dismiss) state.interrupted.dismiss();
    // Working on code from plain chat ("clone the repo", "build swper with swper"): offer to open a
    // project folder first, once per chat. Opening one sends the question there instead.
    if (!state.project && !state.projectAsked && !state.attachment && SwperAgent.wantsProject(text)) {
      state.projectAsked = true;
      state.cardWaiting = true;
      try { await projectCard(); } finally { state.cardWaiting = false; }
      if (state.busy) return;
    }
    let full = text, label = '';
    if (state.attachment) {
      const a = state.attachment;
      full = SwperAgent.attachedMessage(a.name, a.text, text);
      agent.untrusted = true;   // a document is written by others: edits and commands ask first
      label = 'Attached: ' + a.name; clearAttachment();
    }
    $('welcome').classList.add('hidden');
    if (o.note) $('log').appendChild(el('div', 'notice', esc(o.note)));   // swper's own message (Resume), not the person's
    else {
      const u = el('div', 'msg user');
      if (label) u.appendChild(el('div', 'attachname', esc(label)));
      u.appendChild(el('div', 'bubble', esc(o.shown || text)));
      $('log').appendChild(u);
    }
    $('input').value = ''; autosize();
    // Too vague to search ("find my photo"): one short question back, then search with both.
    const vague = o.question || (!state.project && !label && !o.note ? SwperAgent.vagueFind(text) : '');
    if (vague) {
      state.cardWaiting = true;
      let answer;
      try { cur = null; answer = await ask(vague, []); } finally { state.cardWaiting = false; }
      full = o.question ? (/^(find|where|search|look|my|the|a)\b/i.test(answer) ? answer : 'Find my ' + answer) : `${text}: ${answer}`;
    }
    // A big task, and one of the person's own stronger computers is around: offer it, once per chat.
    if (state.helper && !state.handedOff && !state.handoffAsked && SwperAgent.wantsBigger(full, { project: !!state.project })) {
      state.handoffAsked = true;
      state.cardWaiting = true;
      try { if (await handoffCard(state.helper)) useHelper(state.helper); } finally { state.cardWaiting = false; }
    }
    // A stronger computer on the same Wi-Fi that swper hasn't paired with yet: offer it the same
    // way; saying yes pairs once with a code shown on that computer, then hands off.
    else if (!state.helper && !state.handoffAsked && (state.sharing?.nearby || []).length && SwperAgent.wantsBigger(full, { project: !!state.project })) {
      state.handoffAsked = true;
      state.cardWaiting = true;
      try { const h = await pairCard(state.sharing.nearby[0]); if (h) useHelper(h); } finally { state.cardWaiting = false; }
    }
    startAssistant();
    setBusy(true);
    // A question about their mail, with Gmail not connected yet: offer it first, once per chat.
    if (!state.project && state.gmail.configured && !state.gmail.connected && !state.mailAsked && !gmailDeclined() && SwperAgent.wantsMail(text)) {
      state.mailAsked = true;
      await gmailCard($('log'), { before: true, beforeNode: cur.root });
    }
    state.abort = new AbortController();
    agent.think = !!state.project;   // think for code, answer directly for chat
    if (state.switching) { cur.root.appendChild(el('div', 'notice', 'One moment…')); await state.switching; }
    let failed = false;
    try { await agent.send(full, { signal: state.abort.signal }); }
    catch (err) {
      failed = true;
      if (state.abort.signal.aborted) cur.root.appendChild(el('div', 'notice', 'Stopped.'));
      else {
        const box = el('div', 'err', 'That didn’t work. Try asking again; if it keeps happening, use Help → Report a Problem.');
        const d = el('details', '', '<summary>Details</summary>'); d.appendChild(el('pre', '', esc(err.message))); box.appendChild(d);
        cur.root.appendChild(box);
      }
      // keep the conversation valid for the next turn
      const last = agent.messages[agent.messages.length - 1];
      if (last && last.tool_calls) {
        const answered = new Set(agent.messages.filter(m => m.role === 'tool').map(m => m.tool_call_id));
        for (const c of last.tool_calls) if (!answered.has(c.id)) agent.messages.push({ role: 'tool', tool_call_id: c.id, content: '(stopped by the user)' });
      }
      if (agent.messages[agent.messages.length - 1].role !== 'assistant') agent.messages.push({ role: 'assistant', content: '(stopped)' });
      settle();
    }
    saveTranscript();
    setBusy(false);
    afterReply(failed);
    $('input').focus();
    maybeSwitchModel();
  }
  // ---------- the message queue ----------
  // Each queued message shows under the reply with a Remove button until swper reads it.
  const queued = new Map();   // id -> { text, node }
  function queueMessage(text) {
    const id = agent.queue(text);
    const u = el('div', 'msg user queued');
    u.appendChild(el('div', 'bubble', esc(text)));
    const meta = el('div', 'qmeta', 'Queued: swper reads it at its next step. ');
    const rm = el('button', 'linkbtn', 'Remove');
    rm.onclick = () => { if (agent.unqueue(id)) { u.remove(); queued.delete(id); saveSoon(); } };
    meta.appendChild(rm); u.appendChild(meta);
    $('log').appendChild(u);
    queued.set(id, { text, node: u });
    $('input').value = ''; autosize(); scrollDown(); saveSoon();
  }
  // swper has read them: they become ordinary messages, and its reply carries on below them.
  function onDelivered(ids) {
    if (cur) finishReply();
    for (const id of ids) {
      const q = queued.get(id); if (!q) continue;
      q.node.classList.remove('queued'); const m = q.node.querySelector('.qmeta'); if (m) m.remove();
      $('log').appendChild(q.node);   // keep the order: after what swper wrote before reading it
      queued.delete(id);
    }
    const plan = cur && cur.plan;
    startAssistant();
    if (plan) { cur.root.after(plan); cur.plan = plan; }
    scrollDown();
  }
  // After a reply ends (finished, stopped, failed): what's still queued. After a stop or a failure
  // it goes back into the message box; otherwise it is sent as the next message.
  // The model stays behind the curtain: no name, size or speed on screen. A power user finds it by
  // hovering "this computer" in the Environment panel (or sets SWPER_MODEL / SWPER_CTX).
  function showModel() {
    const c = state.cfg || {};
    const name = String(c.model || '').replace(/^Qwen_/, '').replace(/-Q\d.*$/, '').replace(/-/g, ' ');
    $('modelDot').classList.toggle('on', !!c.running || !!c.port);
    const m = c.machine || {}, hint = $('machineHint');
    if (!hint) return;
    const quant = (String(m.model || c.model || '').match(/-(I?Q\d\w*)(\.gguf)?$/) || [])[1];
    const ctx = m.context || c.context;
    const speed = m.measured && m.measured.writePerSecond ? `${Math.round(m.measured.writePerSecond)} tokens/s` : '';
    // Other programs hold much of the graphics card's memory: say so where it's seen, in plain
    // words short enough for the panel; the hover says why.
    hint.textContent = m.gpuBusy ? 'Slower right now' : 'this computer';
    hint.classList.toggle('warn', !!m.gpuBusy);
    hint.title = [m.gpuBusy ? 'Another program is using much of the graphics card, so answers are slower until it closes.' : '',
      'How swper set itself up for this computer:',
      [name, quant, ctx ? `${Math.round(ctx / 1024)}K context` : '', speed, c.quick ? 'fast start while the rest arrives' : ''].filter(Boolean).join(' · '),
      ...(m.reasons || [])].filter(Boolean).join('\n');
  }
  function afterReply(stopped) {
    refreshProjectInfo();
    const left = agent.inbox.splice(0);
    for (const x of left) { const q = queued.get(x.id); if (q) q.node.remove(); queued.delete(x.id); }
    if (!left.length) return;
    const text = left.map(x => x.text).join('\n\n');
    if (stopped) { $('input').value = text + ($('input').value ? '\n\n' + $('input').value : ''); autosize(); }
    else setTimeout(() => send(text), 0);
  }

  function setBusy(b) {
    // While working, Stop shows beside Send: a message sent then is queued (see queueMessage).
    state.busy = b; $('stop').classList.toggle('hidden', !b);
    $('input').placeholder = b ? 'Send a message: swper reads it at its next step…' : (state.project ? 'Ask about the code, paste an error, or describe a change…' : PLACEHOLDER);
    saveChat().then(() => renderRecents());   // working / not working, right away; Recents shows the chat
    // Live editing: the app holds reloads and restarts while swper is working (see swperBeforeReload).
    if (state.cfg && (state.cfg.dev || state.cfg.custom)) call('devBusy', { busy: b || !!state.night }).catch(() => {});
    tellActivity();
  }
  // The menu-bar item's one line (desktop/src/ambient.rs): Thinking…, BIGRIG is helping, the overnight job.
  function tellActivity() {
    if (state.cfg && state.cfg.host === 'tauri') call('activity', { who: 'main', busy: !!state.busy, helper: state.handedOff || '', night: !!state.night }).catch(() => {});
  }

  function clearAttachment() { state.attachment = null; $('attachment').classList.add('hidden'); $('attachment').innerHTML = ''; }
  function autosize() { const t = $('input'); t.style.height = 'auto'; t.style.height = Math.min(200, t.scrollHeight) + 'px'; }

  function newChat() {
    if (state.busy || !agent) return;
    agent.reset(state.project ? 'coder' : 'chat', state.project ? state.project.name : '');
    state.interrupted = null; queued.clear();
    useLocal(true); state.handoffAsked = false; state.midOffered = false;
    state.chatId = SwperAgent.chatId(); state.mailAsked = false; state.offerGmailAfter = false; state.projectAsked = false;
    $('chatId').textContent = state.chatId;
    state.outputs = new Set(); renderOutputs(); hideWorking();
    [...$('log').children].forEach(n => { if (n.id !== 'welcome') n.remove(); });   // messages, notices and cards
    $('welcome').classList.remove('hidden');
    $('welcome').querySelector('h1').textContent = state.project ? `Working in ${state.project.name}. What should we do?` : 'Ask your computer anything.';
    $('input').placeholder = state.project ? 'Ask about the code, paste an error, or describe a change…' : PLACEHOLDER;
    agent.firstRun = !state.project && firstRunChat(); agent.refreshSystem();
    welcomeNote();
    saveChat();   // a new chat replaces the saved one
    if (typeof renderRecents === 'function') renderRecents(false);
  }

  const PLACEHOLDER = 'Ask your computer anything, like “where’s my lease?”';
  // On a computer that runs the lighter model: say so once, kindly, without a spec sheet.
  function welcomeNote() {
    const n = $('welcomeNote'), tier = state.cfg && state.cfg.tier;
    const show = !state.project && (tier === 'small' || tier === 'tiny') && !once.seen('tierNote');
    n.classList.toggle('hidden', !show);
    if (!show) return;
    n.textContent = tier === 'tiny'
      ? 'This computer has less memory than most, so swper runs its lightest version here. It’s best at short things: finding a file, a quick question, a short note. Answers come a bit slower.'
      : 'This computer has less memory than most, so swper runs a lighter version here. Finding files and everyday questions work well; long documents and code work better on a computer with more memory.';
    once.mark('tierNote');
  }

  // ---------- startup ----------
  async function boot() {
    document.body.classList.add('loading');
    if (!bridge) { $('bootMsg').textContent = 'This page is part of the swper app. Open swper to use it.'; return; }
    // First launch: the shell copies or downloads what swper needs. The person reads one plain
    // line, a few things they'll be able to ask, and a small percentage with the time left.
    const bootStart = Date.now();
    const eta = etaClock();
    for (;;) {
      const st = await call('status');
      if (st.phase === 'ready') break;
      if (st.phase === 'failed') return bootFail(st.message, st.detail);
      if (st.phase === 'unsupported') return bootUnsupported(st.message);
      const copying = st.phase === 'copying' || st.phase === 'downloading';
      $('bootProgress').classList.toggle('hidden', !copying);
      $('bootHint').classList.toggle('hidden', !(st.phase === 'checking' && Date.now() - bootStart > 5000));
      bootTeaser(copying);
      if (copying) {
        const pct = Math.floor(st.progress * 100);
        $('bootMsg').textContent = 'Getting ready. This happens only once.';
        $('bootBar').style.width = pct + '%';
        const left = eta(st.progress);
        // quickFirst: the small model comes first, so the wait ends at the bar's end, not after 8 GB.
        $('bootNote').textContent = [`${pct}%`, left, st.quickFirst ? 'then you can start' : ''].filter(Boolean).join(' · ');
      } else if (st.phase === 'waiting') {
        $('bootMsg').textContent = st.message;
      }
      await new Promise(r => setTimeout(r, copying ? 250 : 500));
    }
    bootTeaser(false);
    $('bootProgress').classList.add('hidden');
    $('bootHint').classList.add('hidden');
    $('bootMsg').textContent = 'Almost ready…';
    state.cfg = await call('config');
    // In Developer Mode the app keeps this copy as the one that works, and undoes a change after
    // which the page doesn't get this far (custom.rs). An older app answers "unknown op".
    if (state.cfg.custom && typeof SwperAgent === 'object' && typeof SwperAgent.Agent === 'function') {
      call('pageReady').then(r => { if (r && r.undone) { state.devUndone = r.undone; showDevMode(); $('log').appendChild(el('div', 'notice', esc(r.undone))); } }).catch(() => {});
    }
    showModel();
    // The Tauri app on a Mac draws its own title bar (the window buttons sit over the sidebar).
    if (state.cfg.host === 'tauri' && state.cfg.os === 'macos') document.body.classList.add('overlay-titlebar');
    showDevMode();
    const base = `http://127.0.0.1:${state.cfg.port}`;
    const t0 = Date.now();
    for (;;) {
      try { const r = await fetch(base + '/health'); if (r.ok) break; } catch (_) {}
      if (Date.now() - t0 > 180000) return bootFail('swper is taking too long to start. Quit it and open it again; if that doesn\'t help, report it and we\'ll fix it.', 'No answer from the model server after 3 minutes. Its log: ' + state.cfg.log);
      $('bootMsg').textContent = 'Almost ready…';
      await new Promise(r => setTimeout(r, 500));
    }
    // The indexer measures speed just after the model loads; show it once it's in.
    setTimeout(async () => { try { state.cfg.machine = (await call('config')).machine; showModel(); } catch (_) {} }, 20000);
    const personal = {
      findMyFiles: (query, type, limit) => call('findMyFiles', { query, type, limit }),
      readFoundFile: path => call('readFoundFile', { path }),
      calendar: (from, to, query) => call('calendar', { from, to, query }),
      searchMail: (query, limit, days) => call('searchMail', { query, limit, days: days || 0 }),
      readMail: id => call('readMail', { id }),
    };
    const tools = {
      list: (path, depth) => call('list', { path, depth }),
      read: path => call('read', { path }),
      write: (path, content) => call('write', { path, content }),
      search: (pattern, path, o = {}) => call('search', { pattern, path, glob: o.glob || '', ignoreCase: !!o.ignoreCase }),
      find: (pattern, path) => call('find', { pattern, path }),
      git: (command, args) => call('git', { command, args }),
      run: async (command, timeout) => {
        const sandbox = state.sandboxNext === command; state.sandboxNext = null;
        const r = await call('run', { command, timeout, sandbox });
        if (r && r.sandboxBlocked) state.unsandboxed.add(command);   // next time: ask, then run normally
        return r;
      },
    };
    state.base = base;
    state.tools = tools;
    state.recover = async () => {
      if (state.handedOff) { const name = state.handedOff; useLocal(); return `${name} stopped answering, so swper is finishing this here.`; }
      await call('restartModel');
      const t0 = Date.now();
      for (;;) {
        try { const r = await fetch(state.base + '/health'); if (r.ok) return; } catch (_) {}
        if (Date.now() - t0 > 180000) throw new Error('The model did not come back after a restart. Quit and reopen swper.');
        await new Promise(r => setTimeout(r, 500));
      }
    };
    await refreshConnections();
    agent = new SwperAgent.Agent({ baseUrl: base, apiKey: state.cfg.key, tools, personal, approve, ask, onEvent, contextTokens: state.cfg.context, recover: state.recover, memoryStore: notesStore, dev: selfChange() });
    $('boot').classList.add('hidden');
    document.body.classList.remove('loading');
    if (!(await restoreChat())) newChat();   // picks chat or project mode from whatever is open
    renderRecents();
    $('input').focus();
    if (state.cfg.quick) watchUpgrade();
    watchPeers();
    watchRemote();
  }

  // Time left, from how fast the bar has moved over the last half minute. Nothing until it has
  // a fair estimate; rounded, so it doesn't twitch.
  function etaClock() {
    const samples = [];
    return progress => {
      const now = Date.now();
      samples.push([now, progress]);
      while (samples.length > 2 && now - samples[0][0] > 30000) samples.shift();
      const [t0, p0] = samples[0];
      if (now - t0 < 5000 || progress <= p0) return '';
      const secs = (1 - progress) * (now - t0) / 1000 / (progress - p0);
      if (secs < 60) return 'less than a minute left';
      const min = Math.round(secs / 60);
      return min > 90 ? 'more than an hour left' : `about ${min} minute${min === 1 ? '' : 's'} left`;
    };
  }
  // While it gets ready: what swper will do for them, one example at a time.
  const TEASERS = ["“Where’s my lease?”", "“Find the spreadsheet Dana sent me”", "“What’s on my calendar this week?”", "“Sum up this school form in three lines”"];
  let teaserTimer = null;
  function bootTeaser(on) {
    $('bootTeaser').classList.toggle('hidden', !on);
    if (on && !teaserTimer) {
      let i = 0;
      teaserTimer = setInterval(() => {
        const ex = $('bootExample'); ex.classList.add('fade');
        setTimeout(() => { i = (i + 1) % TEASERS.length; ex.textContent = TEASERS[i]; ex.classList.remove('fade'); }, 400);
      }, 4500);
    } else if (!on && teaserTimer) { clearInterval(teaserTimer); teaserTimer = null; }
  }
  // A computer swper can't run on yet (an Intel Mac): not an error, so no red and no report button.
  function bootUnsupported(msg) {
    $('boot').classList.add('calm'); bootTeaser(false);
    $('bootProgress').classList.add('hidden'); $('bootHint').classList.remove('hidden');
    $('bootMsg').textContent = msg;
    $('bootHint').textContent = 'If you have a newer Mac at home, swper works there. Nothing was changed on this one.';
  }

  // ---------- fast start ----------
  // On the first launch a small model answers while the full one copies in the background (on a
  // big computer: the 4B, then the 9B, then the big model, one switch at a time).
  // The status line shows the copy quietly; the switch happens between turns, never mid-answer.
  const STATUS = 'Runs on this computer · works offline';
  const statusLine = () => state.handedOff ? `${state.handedOff} is helping · your files stay on this computer` : STATUS;

  // ---------- your phone as a remote (desktop/src/remote.rs) ----------
  // The owner's iPhone opens this Mac's swper in Safari over their own Tailscale. This page stays
  // the source of truth: it tells the host what it is doing (a small snapshot, when it changes),
  // and does what the phone asked exactly as a click or a message here would: an answer clicks the
  // card's own button, so the same Promise resolves. The phone can only send, answer a card that is
  // waiting, or stop; each is noted in the chat ("From your iPhone: …").
  const remote = { cards: new Map(), next: 1, sent: '', sentAt: 0, seen: false, later: [], timer: null };
  // A card the phone may answer: its words, and the buttons it may press (free: a typed answer).
  // probe: what shows the card still waits (its buttons, or the answer box when it has none).
  function remoteCard(box, spec, buttons, free, probe) {
    const id = 'c' + (remote.next++) + '-' + Math.random().toString(36).slice(2, 8);
    remote.cards.set(id, { box, spec, buttons, free, probe: probe ? [probe] : buttons });
    remoteSoon();
    return id;
  }
  const remoteWaiting = c => c.box.isConnected && !c.box.classList.contains('hidden') && c.probe.length > 0 && c.probe.every(b => b.isConnected && !b.disabled);
  function remoteSnapshot() {
    const cards = [];
    for (const [id, c] of remote.cards) {
      if (!remoteWaiting(c)) { remote.cards.delete(id); continue; }
      cards.push({ id, ...c.spec, options: c.buttons.map(b => b.textContent), free: !!c.free });
    }
    const bodies = [...$('log').querySelectorAll('.msg.assistant .body')];
    let last = bodies.length ? bodies[bodies.length - 1].innerText.trim() : '';
    if (last.length > 700) last = '…' + last.slice(-700).replace(/^\S*\s/, '');
    const w = working.node;
    const night = state.night ? { task: state.night.task || '', status: state.night.bar ? state.night.bar.textContent : '' } : null;
    return { busy: !!state.busy, status: w ? [w.querySelector('.wtext').textContent, w.querySelector('.wtime').textContent].filter(Boolean).join(' · ') : '',
      helper: state.handedOff || '', night, plan: ((agent && agent.plan) || []).map(x => ({ content: x.content, status: x.status })),
      last, chat: agent && agent.messages.some(m => m.role === 'user') ? chatTitle(agent.messages) : '', queued: queued.size, cards };
  }
  // Pushed when it changes (at most every 400 ms), and every 10 s so the phone knows swper is open.
  function remoteSoon() { if (!remote.timer && remote.on) remote.timer = setTimeout(remotePush, 400); }
  async function remotePush() {
    remote.timer = null;
    const snap = JSON.stringify(remoteSnapshot());
    if (snap === remote.sent && Date.now() - remote.sentAt < 10000) return;
    remote.sent = snap; remote.sentAt = Date.now();
    try { const r = await call('remoteState', JSON.parse(snap)); remoteSeen(r && r.seen); } catch (_) {}
  }
  function remoteSeen(seen) {
    if (seen === remote.seen) return;
    remote.seen = !!seen;
    const hint = $('phoneHint'); if (hint) hint.textContent = remote.seen ? 'connected' : '';
  }
  // What the phone asked for. The host nudges this (window.swperRemote) the moment something
  // arrives; a poll catches anything missed: every second while the phone is looking, else every 10 s.
  async function remoteTake() {
    let r;
    try { r = await call('remoteTake'); } catch (_) { return; }
    remoteSeen(r.seen);
    for (const a of r.actions || []) remoteDo(a);
    remoteLater();
  }
  window.swperRemote = () => { remoteTake(); };
  const fromWho = a => `From your ${a.from || 'phone'}`;
  function remoteDo(a) {
    if (a.kind === 'answer') {
      const c = remote.cards.get(a.card);
      if (!c || !remoteWaiting(c)) return;   // answered here meanwhile
      const label = a.text != null ? a.text : (c.buttons[a.choice] || {}).textContent;
      if (label == null || (a.text != null && !c.free)) return;
      c.box.after(el('div', 'notice remote-note', esc(`${fromWho(a)}: ${label}`)));
      if (a.text != null) c.free(a.text); else c.buttons[a.choice].click();
      if (!c.box.classList.contains('hidden')) c.box.appendChild(el('p', 'answered remote-src', `Answered on ${esc(a.from || 'phone')}`));
      remoteSoon(); return;
    }
    if (a.kind === 'stop') {
      if (!state.busy) return;
      $('log').appendChild(el('div', 'notice remote-note', esc(`${fromWho(a)}: Stop`)));
      if (state.night && state.night.abort) state.night.abort.abort(); else if (state.abort) state.abort.abort();
      return;
    }
    if (a.kind === 'send' && a.text) { remote.later.push(a); }
  }
  // A message from the phone goes in like one typed here: into the queue while swper works, or a
  // new reply. While a card here waits for an answer it waits too; during an overnight job it goes
  // into the message box, as typing here would.
  function remoteLater() {
    while (remote.later.length) {
      const a = remote.later[0];
      if (state.cardWaiting && !state.pendingAsk) return;
      remote.later.shift();
      $('welcome').classList.add('hidden');
      if (state.night || (state.busy && state.attachment)) {
        $('input').value = a.text + ($('input').value ? '\n\n' + $('input').value : ''); autosize();
        $('log').appendChild(el('div', 'notice remote-note', esc(`${fromWho(a)}: “${a.text}”. It waits in the message box for now.`)));
        continue;
      }
      $('log').appendChild(el('div', 'notice remote-note', esc(fromWho(a) + ':')));
      const draft = $('input').value;
      // What the person was typing here stays in the box.
      const back = () => { if (draft && !$('input').value) { $('input').value = draft; autosize(); } };
      send(a.text).finally(back); back();
    }
  }
  function watchRemote() {
    if (!state.cfg || state.cfg.host !== 'tauri' || BAR) return;
    remote.on = true;
    new MutationObserver(remoteSoon).observe($('log'), { childList: true, subtree: true, characterData: true, attributes: true, attributeFilter: ['class', 'disabled'] });
    setInterval(remoteSoon, 10000);
    const tick = async () => { await remoteTake(); setTimeout(tick, remote.seen ? 1000 : 10000); };
    remotePush(); tick();
  }

  // ---------- your other computers (desktop/src/peers.rs) ----------
  // One swper, many machines. The host finds the person's own stronger computer on their Tailscale
  // (no address, key or password) and keeps a door to it on 127.0.0.1. For a big task swper asks
  // once: "Would you like to hand this off to BIGRIG?" Only the model's thinking moves there: the
  // files, commands, mail and calendar stay here, and every tool still runs on this computer.
  async function watchPeers() {
    for (;;) {
      let p;
      try { p = await call('peers'); } catch (_) { return; }   // a host without peers (the Swift app)
      state.helper = p.helper || null;
      state.sharing = p;
      // Gone, busy or no longer stronger between turns: carry on here, saying so once.
      if (state.handedOff && !state.helper && !state.busy) {
        const name = state.handedOff; useLocal();
        $('log').appendChild(el('div', 'notice', esc(`${name} isn't available right now, so swper carries on here.`)));
      }
      showPeers();
      await new Promise(r => setTimeout(r, 15000));
    }
  }
  function useHelper(h) {
    state.handedOff = h.name;
    agent.baseUrl = `http://127.0.0.1:${h.port}`;
    agent.apiKey = h.key;
    agent.contextTokens = h.context || state.cfg.context;
    $('status').textContent = statusLine();
    showPeers(); tellActivity();
  }
  function useLocal(quiet) {
    if (!agent) return;
    const was = state.handedOff;
    state.handedOff = null;
    agent.baseUrl = state.base; agent.apiKey = state.cfg.key; agent.contextTokens = state.cfg.context;
    if (was || !quiet) $('status').textContent = statusLine();
    showPeers(); tellActivity();
  }
  // The question, in plain words. No model, size or address: just the computer's own name.
  function handoffCard(h) {
    return new Promise(resolve => {
      const why = h.why === 'bigger' ? 'It can think harder than this one.' : h.why === 'faster' ? 'It works much faster than this one.' : 'It can keep more of the project in mind at once.';
      const box = el('div', 'card handoff', `<h3>Would you like to hand this off to ${esc(h.name)}?</h3><p>${esc(why)} Your files stay on this computer; ${esc(h.name)} only does the thinking.</p>`);
      const row = el('div', 'actions');
      const done = v => { box.querySelectorAll('button').forEach(b => b.disabled = true); row.remove();
        box.appendChild(el('p', 'answered', v ? `Handed off to ${esc(h.name)}.` : 'Kept on this computer.')); box.classList.add('done'); resolve(v); };
      const yes = el('button', 'btn primary', `Hand it off`); yes.onclick = () => done(true);
      const no = el('button', 'btn', 'Keep it here'); no.onclick = () => done(false);
      row.append(yes, no); box.appendChild(row);
      $('log').appendChild(box); scrollDown(); yes.focus();
      remoteCard(box, { kind: 'handoff', title: `Would you like to hand this off to ${h.name}?`, text: `${why} Your files stay on this computer.` }, [yes, no]);
    });
  }
  // Checkpoints: each time the project's build or tests pass, the files are saved under swper's
  // own git ref (tools.rs, refs/swper/checkpoints): no branch, commit or stash of the person's.
  // When repairs stop without a pass, one card offers the last version that worked. Going back
  // is undoable. Git projects only; anything else just has no card.
  async function saveCheckpoint(command) {
    if (!state.project) return;
    try {
      const r = await call('checkpoint', { label: `${command || 'A check'} passed` });
      if (r && r.id) state.checkpoint = { id: r.id, at: Date.now(), project: state.project.name };
    } catch (_) {}
  }
  function offerGoBack() {
    const c = state.checkpoint;
    if (!c || !cur || !state.project || c.project !== state.project.name) return;
    const at = new Date(c.at).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' });
    const box = el('div', 'card handoff', `<h3>Go back to the version that passed at ${esc(at)}?</h3><p>Your files go back to how they were then. Your branch and commits aren't touched, and you can undo this.</p>`);
    const row = el('div', 'actions');
    const done = html => { row.remove(); box.appendChild(el('p', 'answered', html)); box.classList.add('done'); };
    const back = el('button', 'btn primary', 'Go back'), keep = el('button', 'btn', 'Keep these changes');
    back.onclick = async () => {
      back.disabled = keep.disabled = true;
      try {
        const r = await call('checkpointRestore', { id: c.id });
        done(`Back to the version from ${esc(at)}.`);
        const undo = el('button', 'btn', 'Undo');
        undo.onclick = async () => { undo.disabled = true; try { await call('checkpointRestore', { id: r.undo }); undo.replaceWith(el('span', 'hint', 'Undone: the changes are back.')); } catch (err) { undo.replaceWith(el('span', 'err', esc(err.message))); } };
        box.appendChild(undo);
      } catch (err) { done(esc('Could not go back: ' + err.message)); }
      scrollDown();
    };
    keep.onclick = () => done('Kept the changes.');
    row.append(back, keep); box.appendChild(row);
    cur.root.appendChild(box); scrollDown();
  }

  // Mid-task: this computer keeps failing at the same thing, or the task runs long. If a stronger
  // computer of the person's is around, offer it without stopping: a yes takes effect at the next
  // step, with the whole conversation so far. Once per chat.
  function offerMidTask() {
    const h = state.helper;
    if (!h || state.handedOff || state.midOffered || !cur) return;
    state.midOffered = true;
    const box = el('div', 'card handoff', `<h3>This is taking a while here. Hand the rest to ${esc(h.name)}?</h3><p>${esc(h.name)} picks up where this left off. Your files stay on this computer.</p>`);
    const row = el('div', 'actions');
    const done = text => { row.remove(); box.appendChild(el('p', 'answered', esc(text))); box.classList.add('done'); };
    const yes = el('button', 'btn primary', 'Hand it off'); yes.onclick = () => { useHelper(h); done(`Handed off to ${h.name}.`); };
    const no = el('button', 'btn', 'Keep going here'); no.onclick = () => done('Kept on this computer.');
    row.append(yes, no); box.appendChild(row);
    cur.root.appendChild(box); scrollDown();
    remoteCard(box, { kind: 'handoff', title: `This is taking a while here. Hand the rest to ${h.name}?`, text: `${h.name} picks up where this left off. Your files stay on this computer.` }, [yes, no]);
  }
  // Pairing, on the asking computer: one yes, then the 6-digit code the other computer shows.
  function pairCard(n) {
    return new Promise(resolve => {
      const box = el('div', 'card handoff', `<h3>Would you like to hand this off to ${esc(n.name)}?</h3><p>${esc(n.name)} is on this Wi-Fi and can help with big tasks. Your files stay on this computer; ${esc(n.name)} only does the thinking.</p>`);
      const row = el('div', 'actions');
      const end = (v, text) => { box.querySelectorAll('button,input').forEach(b => b.disabled = true); row.remove();
        box.appendChild(el('p', 'answered', esc(text))); box.classList.add('done'); resolve(v); };
      const yes = el('button', 'btn primary', 'Connect'), no = el('button', 'btn', 'Keep it here');
      no.onclick = () => end(null, 'Kept on this computer.');
      yes.onclick = async () => {
        yes.disabled = no.disabled = true;
        let name;
        try { name = (await call('pairStart', { id: n.id })).name; }
        catch (e) { return end(null, `${e.message} Kept on this computer.`); }
        row.innerHTML = '';
        box.querySelector('p').textContent = `Type the 6-digit code shown on ${name}.`;
        const code = el('input', 'paircode'); code.inputMode = 'numeric'; code.maxLength = 7; code.placeholder = '000 000'; code.autocomplete = 'off';
        const go = el('button', 'btn primary', 'Pair'), skip = el('button', 'btn', 'Keep it here');
        skip.onclick = () => { call('pairFinish', { code: '' }).catch(() => {}); end(null, 'Kept on this computer.'); };
        go.onclick = async () => {
          if (code.value.replace(/\D/g, '').length !== 6) { code.focus(); return; }
          go.disabled = skip.disabled = code.disabled = true;
          try { await call('pairFinish', { code: code.value }); }
          catch (e) { return end(null, `${e.message} Kept on this computer.`); }
          // The host has looked again; the helper is there now, or within a few seconds.
          for (let i = 0; i < 10 && !state.helper; i++) { try { const p = await call('peers'); state.helper = p.helper || null; state.sharing = p; } catch (_) {} if (!state.helper) await new Promise(r => setTimeout(r, 500)); }
          showPeers();
          if (state.helper) end(state.helper, `Paired with ${name}. Handed off.`);
          else end(null, `Paired with ${name}, but it can't help right now. Kept on this computer.`);
        };
        code.onkeydown = e => { if (e.key === 'Enter') { e.preventDefault(); go.click(); } };
        row.append(code, go, skip); box.appendChild(row); code.focus();
      };
      row.append(yes, no); box.appendChild(row);
      $('log').appendChild(box); scrollDown(); yes.focus();
    });
  }
  // Pairing, on the helping computer: the host shows the code here and brings the window forward.
  window.swperPairCode = ({ name, code }) => {
    const box = el('div', 'card paircard', `<h3>${esc(name)} wants to hand big tasks to this computer</h3><p>To allow it, type this code on ${esc(name)}:</p><div class="bigcode">${esc(code.slice(0, 3))} ${esc(code.slice(3))}</div><p class="hint">Only the thinking happens here; ${esc(name)}'s files stay on ${esc(name)}. The code works for two minutes.</p>`);
    const row = el('div', 'actions');
    const no = el('button', 'btn', "Don't allow"); no.onclick = () => { call('pairDecline').catch(() => {}); no.disabled = true; };
    row.append(no); box.appendChild(row);
    state.pairBox = box;
    $('welcome').classList.add('hidden');
    $('log').appendChild(box); scrollDown();
  };
  window.swperPairDone = ({ name, ok }) => {
    const box = state.pairBox; state.pairBox = null;
    if (!box) return;
    box.querySelectorAll('button').forEach(b => b.disabled = true);
    const r = box.querySelector('.actions'); if (r) r.remove();
    box.querySelector('.bigcode')?.remove();
    box.appendChild(el('p', 'answered', esc(ok ? `Paired with ${name}. It can hand big tasks to this computer now.` : `Not paired with ${name}.`)));
    box.classList.add('done');
  };
  // The Environment panel: the helper when there is one, and whether this computer helps others.
  function showPeers() {
    const row = $('helperRow'), p = state.sharing || {};
    if (row) {
      const h = state.helper;
      row.classList.toggle('hidden', !h);
      if (h) {
        $('helperName').textContent = h.name;
        $('helperHint').textContent = state.handedOff ? 'helping now' : 'for big tasks';
        const back = $('helperBack'); back.classList.toggle('hidden', !state.handedOff);
        $('helperForget').classList.toggle('hidden', !!state.handedOff || h.via !== 'wifi');
      }
    }
    const phone = $('phoneRow');
    if (phone) { phone.classList.toggle('hidden', !p.remote); phone.dataset.url = p.remote || ''; }
    const share = $('shareRow');
    if (share) { share.classList.toggle('hidden', !p.tailscale); $('shareOn').checked = p.sharing !== false;
      $('shareHint').textContent = p.helping ? 'helping another computer now' : ''; }
  }
  async function watchUpgrade() {
    for (;;) {
      let st;
      try { st = await call('status'); } catch (_) { return; }
      const u = st.upgrade || {};
      if (u.phase === 'copying' || u.phase === 'downloading') $('status').textContent = `${STATUS} · finishing setup ${Math.floor(u.progress * 100)}%`;
      else if (u.phase === 'waiting' || u.phase === 'failed') $('status').textContent = u.message;
      else if (u.phase === 'ready') { state.upgradeReady = true; maybeSwitchModel(); return; }
      await new Promise(r => setTimeout(r, 1000));
    }
  }
  window.swperUpgradeReady = () => { if (state.cfg && state.cfg.quick) { state.upgradeReady = true; maybeSwitchModel(); } };
  function maybeSwitchModel() {
    if (!state.upgradeReady || state.busy || state.switching) return;
    state.upgradeReady = false;
    state.switching = (async () => {
      try {
        const cfg = await call('switchModel');
        state.cfg = cfg; showModel();
        state.base = `http://127.0.0.1:${cfg.port}`;
        if (!state.handedOff) { agent.baseUrl = state.base; agent.apiKey = cfg.key; agent.contextTokens = cfg.context; }
        $('status').textContent = statusLine();
        if (cfg.quick) watchUpgrade();   // a big computer: the 9B now, the big model still on its way
      } catch (err) {
        $('status').textContent = STATUS;   // keep answering with the small model
        console.error(err);
      } finally { state.switching = null; }
    })();
  }
  // Start-up failed: plain words, a Details fold with the technical text, and one button that
  // saves a report and opens a filled-in issue in the browser (the person reviews it and submits).
  function bootFail(msg, detail = '') {
    $('boot').classList.add('error'); $('bootProgress').classList.add('hidden'); $('bootHint').classList.add('hidden');
    $('bootMsg').textContent = msg;
    $('bootReport').classList.remove('hidden');
    $('bootDetail').textContent = detail || '(no more detail)';
    const btn = $('bootReportBtn'), note = $('bootReportNote');
    btn.onclick = async () => {
      btn.disabled = true; note.textContent = 'Saving a report…';
      try {
        const r = await call('reportStartup', { message: msg, detail });
        note.textContent = r.opened
          ? `Your browser has a new issue ready, with what happened and this computer's details filled in. Check it, then press Submit. The full report (no chats or personal files) is saved as ${r.path}: drag it into the issue to help us fix it faster.`
          : `Saved a report as ${r.path}. Send it to whoever gave you swper.`;
      } catch (e) { note.textContent = 'Couldn\'t save the report: ' + e.message; btn.disabled = false; }
    };
  }

  // ---------- connections: Gmail ----------
  // swper signs in to Google only when the person clicks Connect; the shell does the sign-in in
  // their browser and keeps the token in the Keychain. Read-only (gmail.readonly).
  const DECLINED_KEY = 'swper.gmail.notNow';
  function gmailDeclined() { try { return localStorage.getItem(DECLINED_KEY) === '1'; } catch (_) { return false; } }
  function setGmailDeclined(v) { try { v ? localStorage.setItem(DECLINED_KEY, '1') : localStorage.removeItem(DECLINED_KEY); } catch (_) {} }

  async function refreshConnections() {
    try { const c = await call('connections'); state.gmail = c.gmail || state.gmail; } catch (_) {}
    const g = state.gmail;
    // Gmail needs a Google sign-in built into this copy (SWPER_GOOGLE_CLIENT_ID). Without one it can't
    // work at all, so the connector isn't shown or offered; a connected account still shows, to disconnect.
    $('connectorsBox').classList.toggle('hidden', !g.configured && !g.connected);
    $('gmailState').textContent = g.connected ? (g.email || 'Connected') : 'Not connected';
    $('gmailState').title = g.connected ? 'Read-only. swper can search and read your Gmail, never send, delete or change it.' : '';
    $('gmailBtn').textContent = g.connected ? 'Disconnect' : 'Connect Gmail';
  }

  // Runs the sign-in. Resolves true once connected.
  async function connectGmail(statusEl) {
    if (statusEl) statusEl.textContent = 'Finish signing in to Google in your browser…';
    try {
      const st = await call('connectGmail');
      state.gmail = st; setGmailDeclined(false); await refreshConnections();
      if (statusEl) statusEl.textContent = `Connected${st.email ? ' as ' + st.email : ''}. swper can read your Gmail; it can't send, delete or change anything.`;
      return true;
    } catch (err) {
      if (statusEl) statusEl.textContent = err.message;
      return false;
    }
  }

  // The "Open project folder" card, shown ahead of a question about working on code.
  function projectCard() {
    return new Promise(resolve => {
      $('welcome').classList.add('hidden');
      const box = el('div', 'card');
      box.innerHTML = `<h3>Work on code in a folder?</h3>
        <p>In plain chat swper can't see or change files. Open a project folder and swper can read the code, change it and run commands there, asking you before each command.</p>
        <div class="hint">For swper's own code, open your copy of the swper repository (to get one: <code>git clone https://github.com/swperb/swper.git</code> in Terminal). Your question goes to the project when it opens.</div>`;
      const row = el('div', 'actions');
      const done = () => { row.remove(); box.classList.add('done'); resolve(); };
      const open = el('button', 'btn primary', 'Open project folder…');
      const no = el('button', 'btn', 'Just answer');
      open.onclick = async () => { if (await openProjectFolder()) done(); };
      no.onclick = done;
      row.append(open, no); box.appendChild(row);
      $('log').appendChild(box); scrollDown(); open.focus();
    });
  }

  // The "Connect Gmail" card. before: shown ahead of a mail question; the question waits for the
  // person's choice, then goes on (with Gmail if they connected it). after: shown when a search found nothing.
  function gmailCard(where, o = {}) {
    return new Promise(resolve => {
      const g = state.gmail;
      const box = el('div', 'card');
      const lead = o.after ? 'Nothing turned up in Apple Mail. If your mail is in Gmail, connect it and ask again.'
        : 'This looks like a question about your email. swper can look in your Gmail if you connect it.';
      box.innerHTML = `<h3>Connect Gmail?</h3><p>${esc(lead)}</p>
        <div class="hint">You sign in to Google in your browser. swper gets read-only access: it can search and read mail, never send, delete or change it.
        Your mail is read over the internet from Google; what you ask and the answers stay on this computer.</div>
        <div class="hint">Gmail is a preview: until Google finishes reviewing swper, only a limited number of people can connect it.
        If Google says the app isn't verified or can't take more users, use Apple Mail for now.</div>`;
      const status = el('div', 'hint');
      const row = el('div', 'actions');
      const done = v => { row.remove(); box.classList.add('done'); resolve(v); };
      if (!g.configured) {
        status.textContent = "This copy of swper has no Google sign-in set up yet (SWPER_GOOGLE_CLIENT_ID), so it will look in Apple Mail.";
        const ok = el('button', 'btn', 'OK'); ok.onclick = () => done(false); row.append(ok);
      } else {
        const yes = el('button', 'btn primary', 'Connect Gmail');
        const no = el('button', 'btn', o.after ? 'Not now' : 'Not now, use Apple Mail');
        const never = el('button', 'btn', "Don't ask again");
        let waiting = false;
        yes.onclick = async () => {
          if (waiting) return;
          waiting = true; yes.disabled = true; no.textContent = 'Cancel';
          const ok = await connectGmail(status);
          waiting = false;
          if (ok) { done(true); if (o.after && agent) agent.messages.push({ role: 'user', content: '(Note: I connected my Gmail. Search it when I ask about mail.)' }, { role: 'assistant', content: 'Got it, I will search your Gmail.' }); }
          else { yes.disabled = false; no.textContent = o.after ? 'Not now' : 'Not now, use Apple Mail'; }
        };
        no.onclick = () => { if (waiting) { call('cancelConnect'); return; } done(false); };
        never.onclick = () => { setGmailDeclined(true); done(false); };
        row.append(yes, no, never);
      }
      box.append(status, row);
      if (o.beforeNode) where.insertBefore(box, o.beforeNode); else where.appendChild(box);
      scrollDown();
    });
  }

  $('gmailBtn').onclick = async () => {
    if (state.gmail.connected) {
      if (!(await askYesNo('Disconnect Gmail? swper will stop reading it and Google will forget swper\'s access.', 'Disconnect'))) return;
      state.gmail = await call('disconnectGmail').catch(err => { alert(err.message); return state.gmail; });
      return refreshConnections();
    }
    if (!state.gmail.configured) return alert("This copy of swper has no Google sign-in set up. Whoever built it needs to set SWPER_GOOGLE_CLIENT_ID (see the README).");
    $('gmailBtn').textContent = 'Waiting for Google…';
    const ok = await connectGmail(null);
    if (!ok) alert('Gmail wasn\'t connected.');
    refreshConnections();
  };

  // ---------- export a chat, report a problem ----------
  // Every chat has an id (shown in the sidebar). Exports and reports carry it, so a report and its
  // saved chat can be matched later. Nothing is sent anywhere: export saves a file; report saves
  // the chat on this Mac, shows it in Finder, and opens a new GitHub issue with only the id, the
  // app details and what the person wrote. They decide whether to attach the chat.
  function chatMeta(note) {
    const c = state.cfg || {};
    return { id: state.chatId, when: new Date().toLocaleString(), version: c.version, model: c.model, context: c.context,
      mode: state.project ? 'project' : 'chat', os: c.os, memoryGB: c.memoryGB,
      gmail: state.gmail.connected ? 'connected' : 'not connected', note };
  }
  // Every chat's full transcript is written to disk after each reply (finished, stopped or
  // failed), one file per chat: ~/Library/Application Support/swper/chat/transcripts/<chat id>.md.
  // Other swper copies, the lessons step and developers read it there; no save dialog needed.
  function saveTranscript() {
    if (!agent || agent.messages.length < 2) return;
    call('saveTranscript', { id: state.chatId, content: SwperAgent.exportChat(agent.messages, chatMeta()) }).catch(() => {});
  }

  async function exportChat() {
    if (!agent) return;
    try {
      const path = await call('exportChat', { name: state.chatId + '.md', content: SwperAgent.exportChat(agent.messages, chatMeta()) });
      if (path) flash(`Saved ${path.split('/').pop()}`);
    } catch (err) { alert('Could not export: ' + err.message); }
  }
  function flash(text) { const s = $('status'); s.textContent = text; clearTimeout(flash.t); flash.t = setTimeout(() => { s.textContent = statusLine(); }, 4000); }
  async function copyChatId() { try { await call('copyText', { text: state.chatId }); flash(`Copied chat ID ${state.chatId}`); } catch (_) {} }

  function reportCard() {
    if (!agent || $('log').querySelector('.card.report:not(.done)')) return;
    $('welcome').classList.add('hidden');
    const c = state.cfg || {};
    const box = el('div', 'card report', `<h3>Report a problem with this chat</h3>
      <div class="hint">Chat ID <code>${esc(state.chatId)}</code></div>
      <textarea rows="3" placeholder="What went wrong, or what did you expect?"></textarea>
      <div class="hint">swper saves this chat on your computer and shows the file${c.canReport ? ', then opens a new issue in your browser with the chat ID filled in. Drag the file into the issue if you\'re happy to share it: it may contain your email or files' : '. This copy has no issue page set (SWPER_ISSUES_URL), so send the file and chat ID to whoever builds it'}.</div>`);
    const row = el('div', 'actions');
    const go = el('button', 'btn primary', c.canReport ? 'Save chat and open issue' : 'Save chat');
    const cancel = el('button', 'btn', 'Cancel');
    row.append(go, cancel); box.appendChild(row);
    $('log').appendChild(box); scrollDown(); box.querySelector('textarea').focus();
    cancel.onclick = () => box.remove();
    go.onclick = async () => {
      const note = box.querySelector('textarea').value.trim();
      const name = state.chatId + '.md';
      try {
        const path = await call('saveReport', { name, content: SwperAgent.exportChat(agent.messages, chatMeta(note)) });
        let msg = `Saved as ${path.replace(/^\/Users\/[^/]+/, '~')}.`;
        if (c.canReport) {
          const title = `[${state.chatId}] ${note.split('\n')[0].slice(0, 80) || 'Problem in a chat'}`;
          const body = [`**Chat ID:** \`${state.chatId}\``, `**swper:** ${c.version || '?'} · ${c.model || '?'} · ${state.project ? 'project' : 'chat'} mode · Gmail ${state.gmail.connected ? 'connected' : 'not connected'}`,
            `**Computer:** ${c.os || '?'} · ${c.memoryGB || '?'} GB`, '', '### What went wrong', '', note || '(not described)', '',
            '### Chat', '', `Saved on the reporter's computer as \`${name}\`. Drag it here to attach it (check it first: it can contain personal email or files).`].join('\n');
          await call('openIssue', { title, body });
          msg += ' The issue is open in your browser: drag the file in, then submit.';
        }
        row.remove(); box.classList.add('done'); box.querySelector('textarea').disabled = true;
        box.appendChild(el('div', 'hint', esc(msg)));
      } catch (err) { box.appendChild(el('div', 'err', esc(err.message))); }
    };
  }

  window.swperMenu = what => {
    if (what === 'new') newChat();
    else if (what === 'export') exportChat();
    else if (what === 'copyId') copyChatId();
    else if (what === 'report') reportCard();
    else if (what === 'connections') { document.body.classList.remove('panel-off'); $('gmailBtn').focus(); }
    else if (what === 'open') $('openProject').click();
    else if (what === 'panel') $('panelToggle').click();
    else if (what === 'devMode') setDevMode(!(state.cfg && state.cfg.custom));
  };
  // The same shortcuts where there is no menu bar (Windows, Linux): Ctrl+N, Ctrl+O, Ctrl+Shift+E, Ctrl+.
  document.addEventListener('keydown', e => {
    if (BAR || !state.cfg || state.cfg.os === 'macos' || !e.ctrlKey || e.altKey || e.metaKey) return;
    const k = e.key.toLowerCase();
    const what = !e.shiftKey && k === 'n' ? 'new' : !e.shiftKey && k === 'o' ? 'open' : e.shiftKey && k === 'e' ? 'export' : k === '.' ? 'panel' : '';
    if (what) { e.preventDefault(); window.swperMenu(what); }
  });
  $('copyChatId').onclick = () => { closeMenu(); copyChatId(); };
  $('exportChat').onclick = () => { closeMenu(); exportChat(); };
  $('reportChat').onclick = () => { closeMenu(); reportCard(); };
  $('deleteChat').onclick = () => {
    closeMenu();
    if (!agent.messages.some(m => m.role === 'user')) return newChat();
    deletePastChat({ id: state.chatId, title: chatTitle(agent.messages) });
  };
  // The chat's menu (…) in the title bar.
  const closeMenu = () => $('chatMenu').classList.add('hidden');
  $('chatMenuBtn').onclick = e => { e.stopPropagation(); $('chatMenu').classList.toggle('hidden'); };
  document.addEventListener('click', e => { if (!$('chatMenu').contains(e.target)) closeMenu(); });
  // Links in replies and documents open in the browser, after a yes that shows the whole address
  // (link text can say anything). In the Tauri app the host also keeps this window on swper's page.
  document.addEventListener('click', async e => {
    const a = e.target.closest && e.target.closest('a[href]');
    if (!a || !window.__TAURI_INTERNALS__) return;
    const url = a.getAttribute('href') || '';
    if (!/^https?:\/\//i.test(url)) return;
    e.preventDefault();
    if (!(await askYesNo('Open this address in your browser?\n\n' + url, 'Open'))) return;
    call('openLink', { url }).catch(err => alert(err.message));
  });
  // The side panel (environment, outputs, changes); its state is remembered.
  const setPanel = on => { document.body.classList.toggle('panel-off', !on); try { localStorage.setItem('swperPanel', on ? '1' : '0'); } catch (_) {} };
  setPanel((() => { try { return localStorage.getItem('swperPanel') !== '0'; } catch (_) { return true; } })());
  $('panelToggle').onclick = () => setPanel(document.body.classList.contains('panel-off'));

  // ---------- updates ----------
  // The shell checks, downloads and verifies; the page only shows the banner and asks to relaunch.
  window.swperUpdate = u => {
    const b = $('update'), t = $('updateText');
    if (!u || !u.state) return;
    b.classList.remove('busy');
    if (u.state === 'ready') { t.textContent = `Relaunch to update${u.version ? ' to ' + u.version : ''}`; b.title = u.notes || ''; b.classList.remove('hidden'); }
    else if (u.state === 'installing') { t.textContent = 'Installing update…'; b.classList.add('busy'); b.classList.remove('hidden'); }
    else if (u.state === 'failed' && /Relaunch to retry/.test(u.message || '')) { t.textContent = 'Relaunch to retry update'; b.title = u.message; b.classList.remove('hidden'); }
    else b.classList.add('hidden');
  };
  $('update').onclick = async () => {
    if ($('update').classList.contains('busy')) return;
    const t = $('updateText').textContent;
    if (/retry/.test(t)) { $('updateText').textContent = 'Checking…'; $('update').classList.add('busy'); return call('checkForUpdates'); }
    if (state.busy && !(await askYesNo('swper is still answering. Relaunch now and stop it?', 'Relaunch'))) return;
    call('relaunchToUpdate');
  };
  call('updateStatus').then(window.swperUpdate).catch(() => {});

  // ---------- wiring ----------
  $('send').onclick = () => send($('input').value);
  $('stop').onclick = () => state.abort && state.abort.abort();
  $('input').addEventListener('keydown', e => { if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); send($('input').value); } });
  $('input').addEventListener('input', () => { autosize(); saveSoon(); });
  $('newChat').onclick = newChat;
  // The first screen's suggestions do the thing, on this computer, right away.
  document.querySelectorAll('#welcome .idea').forEach(b => b.onclick = () => {
    if (b.dataset.act === 'find') send('Find a file I lost', { question: 'What are you looking for? A word or two is enough, like “lease”, “taxes” or “resume”.' });
    else if (b.dataset.act === 'attach') $('attach').click();
    else send(b.dataset.p);
  });
  function showProject(r) {
    state.project = r;
    $('projectName').textContent = r.name; $('projectName').title = r.path;
    $('projectBox').classList.remove('hidden');
    $('overnight').classList.remove('hidden');
    $('srProjectName').textContent = r.name; $('srProject').title = r.path; $('srProject').classList.remove('hidden');
    refreshProjectInfo();
  }
  function projectClosed() {
    state.project = null;
    for (const id of ['projectBox', 'overnight', 'srProject', 'srBranch', 'pBranch', 'changesBox', 'improveBox']) $(id).classList.add('hidden');
  }
  // The branch and the uncommitted changes in the project (git), for the status row and the panel.
  async function refreshProjectInfo() {
    showDevMode();
    if (!state.project) return;
    refreshImprove();
    let info = null;
    try { info = await call('projectInfo'); } catch (_) {}   // an older app answers "unknown op"
    const branch = info && info.branch;
    for (const [box, name] of [['srBranch', 'srBranchName'], ['pBranch', 'pBranchName']]) { $(name).textContent = branch || ''; $(box).classList.toggle('hidden', !branch); }
    const ch = (info && info.changes) || [];
    $('changesBox').classList.toggle('hidden', !ch.length);
    const add = ch.reduce((t, c) => t + (c.add || 0), 0), del = ch.reduce((t, c) => t + (c.del || 0), 0);
    $('changesTotal').innerHTML = `<span class="add">+${add}</span> <span class="del">−${del}</span>`;
    $('changes').innerHTML = '';
    for (const c of ch.slice(0, 12)) {
      const row = el('div', 'prow file', `<span class="fname">${esc(base(c.path))}</span><span class="hint"><span class="add">+${c.add || 0}</span> <span class="del">−${c.del || 0}</span></span>`);
      row.title = c.path; $('changes').appendChild(row);
    }
    if (ch.length > 12) $('changes').appendChild(el('div', 'hint indent', `and ${ch.length - 12} more`));
  }
  // Files swper wrote or changed in this chat.
  function addOutput(path) { if (path) { state.outputs.add(path); renderOutputs(); } }
  function renderOutputs() {
    const list = [...state.outputs];
    $('outputsBox').classList.toggle('hidden', !list.length);
    $('outputs').innerHTML = '';
    for (const p of list.slice(-12).reverse()) {
      const row = el('div', 'prow file', '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M5.5 4.5 2 8l3.5 3.5M10.5 4.5 14 8l-3.5 3.5"/></svg><span class="fname"></span>');
      row.querySelector('.fname').textContent = base(p); row.title = p; $('outputs').appendChild(row);
    }
  }
  function outputsFrom(msgs) {
    state.outputs = new Set();
    for (const m of msgs) for (const c of (m.role === 'assistant' && m.tool_calls) || []) {
      if (c.function && (c.function.name === 'edit_file' || c.function.name === 'write_file')) {
        try { state.outputs.add(JSON.parse(c.function.arguments || '{}').path); } catch (_) {}
      }
    }
    state.outputs.delete(undefined); renderOutputs();
  }
  async function openProjectFolder() {
    if (state.busy) return false;
    const r = await call('pickFolder').catch(err => alert(err.message));
    if (!r) return false;
    showProject(r); state.autoRun = false; $('autoRun').checked = false;
    newChat();
    return true;
  }

  // ---------- the chat survives reloads, restarts and crashes ----------
  // After every step the chat (what the model saw, the task list, the open project, the draft and
  // whether swper was mid-task) is saved to disk by the app. Only the current chat is kept, and it
  // never leaves this Mac. If swper was killed or crashed mid-task, the chat comes back with
  // Resume and Retry. In development the page also reloads when web/ changes (swperBeforeReload).
  function snapshot(reason) {
    if (!agent) return null;
    return { v: 1, reason: reason || '', savedAt: new Date().toISOString(), chatId: state.chatId,
      project: state.project, autoRun: state.autoRun, draft: $('input').value,
      // Until the person picks Resume, Retry or Dismiss, an interrupted task stays marked as one.
      working: !!(state.busy && !state.night) || !!state.interrupted,
      partial: state.interrupted ? state.interrupted.partial || '' : state.busy && cur ? cur.text || '' : '',
      queued: agent.inbox.map(x => x.text),
      mode: agent.mode, messages: agent.messages, notes: agent.notes, plan: agent.plan || [],
      personalOn: agent.personalOn, projectsOn: agent.projectsOn, untrusted: !!agent.untrusted };
  }
  // A chat that read the person's files, mail or calendar, or had a document attached, stays
  // untrusted when it is reopened (reload, crash, Recents): the saved flag, or what its messages show.
  const PERSONAL_TOOLS = new Set(['find_my_files', 'read_found_file', 'calendar_events', 'search_mail', 'read_mail']);
  function wasUntrusted(s) {
    if (s.untrusted) return true;
    return (s.messages || []).some(m => (m.role === 'user' && /^Attached (document|file) "/.test(String(m.content || '')))
      || (m.role === 'assistant' && (m.tool_calls || []).some(c => c && c.function && PERSONAL_TOOLS.has(c.function.name))));
  }
  let saveTimer = null;
  function saveChat(reason) {
    clearTimeout(saveTimer); saveTimer = null;
    const snap = snapshot(reason);
    if (!snap) return Promise.resolve();
    $('chatTitle').textContent = snap.messages.some(m => m.role === 'user') ? chatTitle(snap.messages) : 'New chat';
    // Recents is ordered by the last message, not by when a chat was last opened.
    if (snap.messages.length !== state.lastCount) { state.lastCount = snap.messages.length; state.updatedAt = snap.savedAt; }
    snap.updatedAt = state.updatedAt || snap.savedAt;
    const args = { data: JSON.stringify(snap) };
    // Chat history: once a chat has an exchange, it is also kept under its id (see Recents).
    if (snap.messages.length > 1 && snap.messages.some(m => m.role === 'user')) {
      args.id = snap.chatId;
      args.meta = JSON.stringify({ id: snap.chatId, title: chatTitle(snap.messages), savedAt: snap.updatedAt,
        project: snap.project ? snap.project.name : '', path: snap.project ? snap.project.path : '' });
    }
    return call('saveChat', args).catch(() => {});
  }
  function saveSoon() { if (!saveTimer) saveTimer = setTimeout(() => saveChat(), 300); }

  window.swperBeforeReload = () => {
    const snap = snapshot('reload');
    if (!snap) return;
    try { sessionStorage.setItem('swperDev', JSON.stringify(snap)); } catch (_) {}
    saveChat('reload');
  };
  // The app calls this when web files changed while swper was working: it reloads afterwards.
  window.swperReloadPending = files => {
    let n = $('reloadPending');
    if (!n) { n = el('div', 'notice'); n.id = 'reloadPending'; $('log').appendChild(n); }
    n.textContent = `Code changed (${files}). swper will reload when this ${state.night ? 'overnight job' : 'reply'} is done.`;
    scrollDown();
  };

  const PLAN_MARK = {
    completed: '<svg viewBox="0 0 16 16"><circle cx="8" cy="8" r="7" class="fill"/><path d="M5 8.2l2 2 4-4.4" class="tick"/></svg>',
    in_progress: '<svg viewBox="0 0 16 16"><circle cx="8" cy="8" r="6.5" class="ring"/><circle cx="5.3" cy="8" r="1.05" class="dot"/><circle cx="8" cy="8" r="1.05" class="dot"/><circle cx="10.7" cy="8" r="1.05" class="dot"/></svg>',
    pending: '<svg viewBox="0 0 16 16"><circle cx="8" cy="8" r="6.5" class="ring dashed"/></svg>',
  };
  function planCard(items) {
    // The wrapper takes the chat column's width; the card draws inside it.
    const wrap = el('div', 'plan-wrap'), box = wrap.appendChild(el('div', 'plan'));
    const done = items.filter(x => x.status === 'completed').length;
    box.innerHTML = `<div class="plan-head">Task list <span>${done} of ${items.length}</span></div>` +
      '<ol>' + items.map(x => `<li class="${x.status}">${PLAN_MARK[x.status] || PLAN_MARK.pending}<span>${esc(x.content)}</span></li>`).join('') + '</ol>';
    return wrap;
  }


  // Makes a saved conversation valid to continue: every tool call gets a result.
  function closeDangling(msgs) {
    const out = [];
    for (let i = 0; i < msgs.length; i++) {
      out.push(msgs[i]);
      const calls = msgs[i].role === 'assistant' && msgs[i].tool_calls;
      if (!calls || !calls.length) continue;
      const answered = new Set();
      while (i + 1 < msgs.length && msgs[i + 1].role === 'tool') { answered.add(msgs[i + 1].tool_call_id); out.push(msgs[++i]); }
      for (const c of calls) if (!answered.has(c.id)) out.push({ role: 'tool', tool_call_id: c.id, content: '(swper stopped before this finished)' });
    }
    return out;
  }

  const QUEUED_PREAMBLE = /^\(I sent this while you were working\.[^)]*\)\s*/;
  async function restoreChat() {
    let s = null;
    try { s = JSON.parse(sessionStorage.getItem('swperDev') || 'null'); sessionStorage.removeItem('swperDev'); } catch (_) {}
    if (!s) { try { s = JSON.parse(await call('loadChat') || 'null'); } catch (_) { s = null; } }
    if (!s || !Array.isArray(s.messages)) return false;
    const empty = s.messages.length < 2 && !s.draft && !(s.queued || []).length;
    if (empty && !s.project) return false;
    await applySnapshot(s);
    return true;
  }

  // Shows a saved chat (after a crash or reload, or picked from Recents) and makes it the current one.
  async function applySnapshot(s) {
    let lost = '';
    if (s.project) {
      const r = await call('reopenFolder', { path: s.project.path }).catch(() => null);
      if (r) { showProject(r); state.autoRun = !!s.autoRun; $('autoRun').checked = state.autoRun; }
      else { lost = s.project.name; if (state.project) await closeProjectQuietly(); }
    } else if (state.project) await closeProjectQuietly();
    newChat();
    outputsFrom(s.messages || []);   // after newChat, which clears them
    if (s.chatId) { state.chatId = s.chatId; $('chatId').textContent = s.chatId; }
    state.updatedAt = s.updatedAt || s.savedAt; state.lastCount = (s.messages || []).length;
    if (s.messages.length > 1) {
      agent.messages = closeDangling(s.messages); agent.notes = s.notes || []; agent.plan = s.plan || [];
      agent.personalOn = !!s.personalOn; agent.projectsOn = !!s.projectsOn;
      agent.untrusted = wasUntrusted(s);
      agent.refreshSystem();   // the prompt from the code running now
      $('welcome').classList.add('hidden');
      for (const m of agent.messages) {
        if (m.role === 'user') {
          // swper's own notes (Resume) show as a line, not as the person's message; queued messages lose their preamble.
          const c = String(m.content || '');
          if (/^\((swper stopped partway|Your last answer was cut off)/.test(c)) { $('log').appendChild(el('div', 'notice', 'Resumed')); continue; }
          if (/^\(Note: I undid/.test(c)) { $('log').appendChild(el('div', 'notice', 'Changes undone')); continue; }
          if (/^\(Your task list still shows/.test(c)) continue;   // swper's own reminder, not the person's words
          const u = el('div', 'msg user'); u.appendChild(el('div', 'bubble', esc(c.replace(QUEUED_PREAMBLE, '')))); $('log').appendChild(u);
        }
        else if (m.role === 'assistant' && m.content && m.content.trim()) { const a = el('div', 'msg assistant'); a.appendChild(el('div', 'body', md(m.content))); $('log').appendChild(a); }
      }
      if (s.working && s.partial && s.partial.trim()) { const a = el('div', 'msg assistant'); a.appendChild(el('div', 'body', md(s.partial))); $('log').appendChild(a); }
      if (agent.plan.length) $('log').appendChild(planCard(agent.plan));
    }
    if (lost) $('log').appendChild(el('div', 'notice', `The project folder ${esc(lost)} isn't available any more. Open it again to keep working on it.`));
    if (s.working) { state.interrupted = { partial: s.partial || '' }; state.interrupted.dismiss = interruptedCard(s); }
    else if (s.reason === 'reload') $('log').appendChild(el('div', 'notice', 'Reloaded after a code change. The chat is back; tool steps are hidden.'));
    // Messages still queued when swper stopped go back into the message box, unsent.
    const back = (s.queued || []).join('\n\n');
    $('input').value = [back, s.draft || ''].filter(Boolean).join('\n\n'); autosize(); scrollDown();
    saveChat();
    renderRecents();
  }

  // ---------- chat history (Recents) ----------
  // Every chat with at least one exchange is kept on this Mac and listed in the sidebar, newest
  // first. Clicking one opens it where it left off (with its project, if that folder is still
  // there); Delete removes it for good.
  function chatTitle(msgs) {
    const first = msgs.find(m => m.role === 'user');
    let t = String(first ? first.content : '').replace(QUEUED_PREAMBLE, '');
    const att = t.match(/^Attached document "([^"]+)"[^\n]*:\n\n[\s\S]*\n(?:```|~~~~)\n\n([\s\S]*)$/);
    if (att) t = att[2] || att[1];
    t = t.replace(/\s+/g, ' ').trim();
    return t.length > 60 ? t.slice(0, 57).trimEnd() + '…' : t || 'Untitled chat';
  }
  let recents = [];
  // Grouped by project, like folders: the group of the newest chat first; "Chats" for chats
  // without a project. A group can be folded; that is remembered.
  const folded = new Set((() => { try { return JSON.parse(localStorage.getItem('swperFolded') || '[]'); } catch (_) { return []; } })());
  async function renderRecents(refresh = true) {
    if (refresh) { try { recents = await call('listChats') || []; } catch (_) { recents = []; } }
    const box = $('recents');
    box.innerHTML = '';
    $('recentsBox').classList.toggle('hidden', !recents.length);
    const groups = new Map();
    for (const c of recents) { const k = c.project || ''; if (!groups.has(k)) groups.set(k, []); groups.get(k).push(c); }
    for (const [name, chats] of groups) {
      const key = name || '(chats)', isFolded = folded.has(key);
      const head = el('button', 'group-head' + (isFolded ? ' folded' : ''), `<span>${esc(name || 'Chats')}</span><svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4 6l4 4 4-4"/></svg>`);
      head.title = name ? (chats[0].path || name) : 'Chats without a project';
      head.onclick = () => {
        if (folded.has(key)) folded.delete(key); else folded.add(key);
        try { localStorage.setItem('swperFolded', JSON.stringify([...folded])); } catch (_) {}
        renderRecents(false);
      };
      box.appendChild(head);
      if (isFolded) continue;
      for (const c of chats) {
        const row = el('div', 'recent' + (c.id === state.chatId ? ' active' : ''));
        const open = el('button', 'recent-open', esc(c.title || 'Untitled chat'));
        open.title = c.savedAt ? new Date(c.savedAt).toLocaleString([], { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' }) : '';
        open.onclick = () => openPastChat(c.id);
        const del = el('button', 'recent-del', '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4.5 4.5l7 7M11.5 4.5l-7 7"/></svg>');
        del.title = 'Delete chat';
        del.onclick = e => { e.stopPropagation(); deletePastChat(c); };
        row.append(open, del);
        if (state.busy && c.id === state.chatId) row.appendChild(el('span', 'live-dot'));
        box.appendChild(row);
      }
    }
  }
  async function openPastChat(id) {
    if (id === state.chatId) return;
    if (state.busy || state.night) return alert('swper is working. Wait for it to finish, or press Stop, before opening another chat.');
    let s = null;
    try { s = JSON.parse(await call('openChat', { id }) || 'null'); } catch (_) {}
    if (!s || !Array.isArray(s.messages)) { alert("That chat couldn't be opened. It may have been deleted."); return renderRecents(); }
    s.reason = 'open';
    await saveChat();   // the chat on screen is already in history; save its last state
    await applySnapshot(s);
  }
  // "Open in swper" from the quick bar: its chat, here. While swper works here, it waits in Recents.
  window.swperOpenChat = async id => {
    if (!agent || id === state.chatId) return;
    if (state.busy || state.night || state.cardWaiting) { await renderRecents(); return flash('Your question from the quick bar is in Recents.'); }
    let s = null;
    try { s = JSON.parse(await call('openChat', { id }) || 'null'); } catch (_) {}
    if (!s || !Array.isArray(s.messages)) return renderRecents();
    s.reason = 'open';
    await saveChat();
    await applySnapshot(s);
    $('input').focus();
  };
  async function deletePastChat(c) {
    if (state.busy && c.id === state.chatId) return alert('swper is working in this chat. Stop it first.');
    if (!(await askYesNo(`Delete "${c.title}"? This removes the chat and its transcript from this computer, and can't be undone.`, 'Delete'))) return;
    await call('deleteChat', { id: c.id }).catch(() => {});
    if (c.id === state.chatId) newChat();
    renderRecents();
  }
  async function closeProjectQuietly() {
    await call('closeFolder').catch(() => {});
    projectClosed();
  }

  // swper was mid-task when the app quit, crashed or was killed.
  function interruptedCard(s) {
    const box = el('div', 'card');
    const when = s.savedAt ? new Date(s.savedAt).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' }) : '';
    box.innerHTML = `<h3>swper stopped partway through</h3>
      <p>The app quit or crashed while swper was working${when ? ' (last step saved at ' + esc(when) + ')' : ''}. Everything above was kept.${state.project ? ' Files it already changed stay changed.' : ''}</p>`;
    const row = el('div', 'actions');
    const resume = el('button', 'btn primary', 'Resume'), retry = el('button', 'btn', 'Retry from my last message'), dismiss = el('button', 'btn', 'Dismiss');
    const close = () => { row.remove(); box.classList.add('done'); state.interrupted = null; };
    resume.onclick = () => {
      // The model sees what it had written so far, then carries on.
      const part = state.interrupted && state.interrupted.partial;
      if (part && part.trim()) agent.messages.push({ role: 'assistant', content: part });
      close(); send(state.project
        ? '(swper stopped partway through this task. Continue from where you left off. Check the files first: some changes may already be made.)'
        : '(Your last answer was cut off. Continue it from exactly where it stopped, without repeating what you already wrote.)', { note: 'Resumed' }); };
    retry.onclick = () => {
      const i = agent.messages.map(m => m.role).lastIndexOf('user');
      if (i < 1) return close();
      const text = agent.messages[i].content;
      agent.messages = agent.messages.slice(0, i); agent.plan = [];
      const bubbles = [...$('log').querySelectorAll('.msg.user')];
      const last = bubbles[bubbles.length - 1];
      if (last) { let n = last; while (n) { const next = n.nextSibling; if (n !== box) n.remove(); n = next; } }
      close(); send(text);
    };
    dismiss.onclick = () => {
      const part = state.interrupted && state.interrupted.partial;
      if (part && part.trim()) agent.messages.push({ role: 'assistant', content: part + '\n\n(stopped here)' });
      close(); saveChat();
    };
    row.append(resume, retry, dismiss); box.appendChild(row);
    $('log').appendChild(box);
    return () => dismiss.onclick();
  }
  $('openProject').onclick = () => openProjectFolder();
  $('closeProject').onclick = async () => {
    if (state.busy) return;
    if (state.night) return alert('An overnight job is running in this project. Stop it first.');
    await call('closeFolder'); projectClosed(); newChat();
  };
  $('autoRun').onchange = e => { state.autoRun = e.target.checked; };
  $('helperBack').onclick = () => { if (state.busy) return; const n = state.handedOff; useLocal(); if (n) $('log').appendChild(el('div', 'notice', esc(`Back on this computer.`))); };
  $('helperForget').onclick = async () => { if (state.busy) return; try { await call('forgetPaired'); } catch (_) {} state.helper = null; useLocal(); showPeers(); };
  $('phoneCopy').onclick = async () => {
    const url = $('phoneRow').dataset.url; if (!url) return;
    try { await call('copyText', { text: url }); flash('Copied. Paste it into Safari on your iPhone, then Share → Add to Home Screen.'); } catch (_) {}
  };
  $('shareOn').onchange = e => { call('setSharing', { on: e.target.checked }).catch(() => {}); if (state.sharing) state.sharing.sharing = e.target.checked; };
  $('attach').onclick = async () => {
    try {
      const r = await call('pickDocument');
      if (!r) return;
      let text = r.text, note = '';
      const LIMIT = 60000;
      if (text.length > LIMIT) { text = text.slice(0, LIMIT); note = ' (long: only the first part will be read)'; }
      state.attachment = { name: r.name, text };
      $('attachment').innerHTML = `Attached: ${esc(r.name)}${note} <button title="Remove">Remove</button>`;
      $('attachment').querySelector('button').onclick = clearAttachment;
      $('attachment').classList.remove('hidden');
      $('input').focus();
    } catch (err) { alert(err.message); }
  };

  // ---------- improving swper itself (tests/improve.cjs, EVAL.md) ----------
  // Only when the open project is a swper checkout. The loop runs in the background on this
  // app's model server; chatting still works but waits its turn for the model.
  // Dev edition: swper may change itself (Improve swper, its harness in the prompt). A release copy
  // changes only through tested updates. The host says which it is: built as dev, or running from SWPER_WEB.
  function devEdition() { return !!(state.cfg && (state.cfg.edition === 'dev' || state.cfg.dev)); }
  // Developer Mode (the person's own copy of swper, custom.rs) or a dev edition: swper may change itself.
  function selfChange() { return devEdition() || !!(state.cfg && state.cfg.custom); }
  // Developer Mode: the person's own copy of swper (custom.rs), which swper changes when they ask.
  // On opens the copy as the project; off goes back to the release. Either way the page reloads to
  // run the other copy, and the chat comes back (saveChat).
  function showDevMode() {
    const c = state.cfg || {};
    // Like a Mac's Develop menu: the switch is in the swper menu (on Windows and Linux, which have
    // no menu bar, at the bottom of the ⋯ menu), and the panel shows it only once it's on.
    // The Tauri app has it; not while the page comes from SWPER_WEB (that's already development).
    const has = c.host === 'tauri' && !c.dev;
    $('devBox').classList.toggle('hidden', !has || !c.custom);
    $('devModeItem').classList.toggle('hidden', !has || c.os === 'macos');
    $('devModeItem').textContent = c.custom ? 'Turn off Developer Mode' : 'Developer Mode…';
    $('devMode').checked = !!c.custom;
    const old = c.custom && c.customBase && c.version && c.customBase !== c.version;
    const note = !c.custom ? '' : state.devUndone ? state.devUndone : old ? `Your copy is from swper ${c.customBase}; swper ${c.version} is installed. Turn this off to use it.`
      : 'swper runs your own copy. Ask it to change how it works.';
    $('devNote').textContent = note; $('devNote').classList.toggle('hidden', !note);
    $('devOpen').classList.toggle('hidden', !c.custom || !!(state.project && state.project.path === c.customDir));
  }
  async function setDevMode(on) {
    if (state.busy) { $('devMode').checked = !!state.cfg.custom; return; }
    let r;
    try { r = await call('customize', { on }); }
    catch (err) { $('devMode').checked = !!state.cfg.custom; $('log').appendChild(el('div', 'notice', 'Developer mode: ' + esc(err.message))); scrollDown(); return; }
    if (on) { showProject(r.project); state.autoRun = false; $('autoRun').checked = false; newChat(); }
    else if (state.project && state.project.path === state.cfg.customDir) { await closeProjectQuietly(); newChat(); }
    await saveChat();
    if (window.swperBeforeReload) window.swperBeforeReload();
    location.reload();
  }
  $('devMode').onchange = () => setDevMode($('devMode').checked);
  $('devModeItem').onclick = async () => {
    $('chatMenu').classList.add('hidden');
    const on = !(state.cfg && state.cfg.custom);
    if (on && !(await askYesNo('Developer Mode gives you your own copy of swper, which it changes when you ask: its instructions, its tools, its window. You can turn it off any time to go back to the standard swper.', 'Turn On'))) return;
    setDevMode(on);
  };
  $('devOpen').onclick = async () => {
    if (state.busy) return;
    const r = await call('customize', { on: true }).catch(() => null);
    if (r && r.project) { showProject(r.project); state.autoRun = false; $('autoRun').checked = false; newChat(); showDevMode(); }
  };

  let improveTimer = null, improveShown = '';
  const IMPROVE_PHASE = { done: 'Finished', failed: 'Stopped with an error', stopped: 'Stopped partway' };
  async function refreshImprove() {
    let st = null;
    try { st = await call('improveStatus'); } catch (_) {}   // an older app answers "unknown op"
    const box = $('improveBox');
    box.classList.toggle('hidden', !(st && st.available && state.project && devEdition()));
    if (!st || !st.available || !devEdition()) return;
    $('improveBtn').textContent = st.running ? 'Stop' : 'Run now';
    $('improveNightly').checked = !!st.nightly;
    const note = !st.running && st.nightly ? (st.nightlyNote || 'Next run tonight between 1 and 5 am') : '';
    $('improveNote').textContent = note; $('improveNote').classList.toggle('hidden', !note);
    state.improveReport = !st.running && st.report ? st.report : '';
    $('improveReport').classList.toggle('hidden', !state.improveReport);
    const phase = st.phase || '';
    $('improveState').textContent = st.running ? `${phase}${st.progress ? ` (${st.progress})` : ''}`
      : phase ? `${IMPROVE_PHASE[phase] || phase}${st.outcome ? `: change ${st.outcome}` : ''}` : 'Practice, measure, keep what helps';
    $('improveState').title = st.out || '';
    clearTimeout(improveTimer);
    if (st.running || st.nightly) improveTimer = setTimeout(refreshImprove, st.running ? 30000 : 300000);
    // When a run finishes, its report goes into the chat once.
    if (!st.running && st.report && st.started && improveShown !== st.started && phase === 'done') {
      improveShown = st.started;
      if (state.improveWatching) {
        state.improveWatching = false;
        const a = el('div', 'msg assistant'); a.appendChild(el('div', 'body', md(st.report))); $('log').appendChild(a); scrollDown();
      }
    }
  }
  $('improveNightly').onchange = async () => {
    try { await call('improveNightly', { on: $('improveNightly').checked }); }
    catch (err) { $('log').appendChild(el('div', 'notice', 'Improve swper: ' + esc(err.message))); scrollDown(); }
    refreshImprove();
  };
  $('improveReport').onclick = () => {
    if (!state.improveReport) return;
    const a = el('div', 'msg assistant'); a.appendChild(el('div', 'body', md(state.improveReport))); $('log').appendChild(a);
    $('welcome').classList.add('hidden'); scrollDown();
  };
  $('improveBtn').onclick = async () => {
    try {
      const st = await call('improveStatus');
      if (st.running) {
        if (!(await askYesNo('Stop improving swper? The run so far is kept in build/improve.', 'Stop'))) return;
        await call('improveStop');
      } else {
        if (!(await askYesNo('swper will practice on its test tasks, propose one change to itself on a new branch, and measure it. This takes a few hours and keeps the model busy. A kept change waits on its branch for you to review and merge. Start?', 'Start'))) return;
        await call('improveStart', { runs: 3 });
        state.improveWatching = true;
        $('log').appendChild(el('div', 'notice', 'swper is improving itself in the background: practice runs, one proposed change, then the same runs again. The report comes here when it\'s done (a few hours). Chatting still works, a little slower.'));
      }
    } catch (err) { $('log').appendChild(el('div', 'notice', 'Improve swper: ' + esc(err.message))); }
    scrollDown();
    refreshImprove();
  };

  // ---------- overnight jobs ----------
  // The job runs on its own branch with its own agent; chat waits while it works (one model).
  async function overnightCard() {
    if (state.busy || state.night) return;
    const task = $('input').value.trim();
    $('welcome').classList.add('hidden');
    let files = [];
    try { files = String(await call('list', { path: '.', depth: 1 })).split('\n').map(l => l.trim().replace(/\/$/, '')).filter(Boolean); } catch (_) {}
    let declared = [];
    try { declared = SwperOvernight.parseProjectCommands(await call('read', { path: '.swper-commands' })); } catch (_) {}
    const suggested = SwperOvernight.suggestCommands(files, declared);
    const box = el('div', 'night', `<h3>Do it overnight</h3>
      <div class="hint">swper works on its own branch, so your copy of ${esc(state.project.name)} isn't touched. It starts from your last commit.</div>
      <textarea rows="3" placeholder="What should swper do?">${esc(task)}</textarea>
      <div class="hint">Commands it may run (comma-separated). Anything else is skipped and noted in the report.</div>
      <input value="${esc(suggested.join(', '))}">
      ${state.helper ? `<label class="prow toggle nighthelper"><span>Let ${esc(state.helper.name)} do the thinking <span class="hint">faster; your files stay here</span></span><input type="checkbox" checked><span class="switch"></span></label>` : ''}
      ${declared.length ? `<div class="hint">From this project's .swper-commands file, written by whoever made the project: ${esc(declared.join(', '))}. Remove any you don't trust; an allowed command runs whatever the project's code tells it to.</div>` : ''}`);
    const row = el('div', 'actions');
    const go = el('button', 'btn primary', 'Start'), cancel = el('button', 'btn', 'Cancel');
    row.append(go, cancel); box.appendChild(row);
    $('log').appendChild(box); scrollDown(); box.querySelector('textarea').focus();
    cancel.onclick = () => box.remove();
    go.onclick = () => {
      const t = box.querySelector('textarea').value.trim();
      if (!t) return box.querySelector('textarea').focus();
      const allowed = box.querySelector('input').value.split(',').map(x => x.trim()).filter(Boolean);
      const helperBox = box.querySelector('.nighthelper input');
      const helper = helperBox && helperBox.checked ? state.helper : null;
      row.remove(); box.querySelectorAll('textarea,input').forEach(x => x.disabled = true);
      $('input').value = ''; autosize();
      runOvernight(box, t, allowed, helper).catch(err => { box.appendChild(el('div', 'err', 'The overnight job stopped: ' + esc(err.message))); endNight(); });
    };
  }

  function endNight() { state.night = null; setBusy(false); $('overnight').disabled = false; maybeSwitchModel(); }

  async function runOvernight(box, task, allowed, helper = null) {
    const job = await call('jobStart', { allowed });   // the host checks every command against it too
    const status = el('div', 'nightbar', 'Starting…');
    box.appendChild(status);
    if (job.uncommitted) box.appendChild(el('div', 'hint', 'Note: you have uncommitted changes. The job starts from your last commit, without them.'));
    if (job.onBattery) box.appendChild(el('div', 'hint', 'This computer is on battery. Plug it in so the job can run through the night.'));
    const abort = new AbortController();
    state.night = { abort, task, bar: status }; setBusy(true); $('overnight').disabled = true;
    const stop = el('button', 'btn', 'Stop the job'); stop.onclick = () => abort.abort();
    box.appendChild(stop);
    const jt = {};
    for (const k of Object.keys(state.tools)) jt[k] = state.tools[k];
    jt.list = (path, depth) => call('list', { path, depth, job: true });
    jt.read = path => call('read', { path, job: true });
    jt.write = (path, content) => call('write', { path, content, job: true });
    jt.search = (pattern, path, o = {}) => call('search', { pattern, path, glob: o.glob || '', ignoreCase: !!o.ignoreCase, job: true });
    jt.find = (pattern, path) => call('find', { pattern, path, job: true });
    jt.git = (command, args) => call('git', { command, args, job: true });
    jt.run = (command, timeout) => call('run', { command, timeout, job: true });
    let steps = 0, phase = 'working';
    const show = () => { status.textContent = `${{ working: 'Working', checking: 'Checking its work', reporting: 'Writing the morning report', done: 'Done' }[phase] || phase} · ${steps} steps · started ${new Date(Date.now()).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' })}`; };
    const started = Date.now();
    // With a helper, the job thinks there; if it goes away in the night, the job finishes here.
    const jobAgent = new SwperAgent.Agent({ baseUrl: state.base, apiKey: state.cfg.key, tools: jt, contextTokens: state.cfg.context, dev: selfChange(),
      recover: async e => {
        if (jobAgent.baseUrl !== state.base) { jobAgent.baseUrl = state.base; jobAgent.apiKey = state.cfg.key; jobAgent.contextTokens = state.cfg.context; return `${helper.name} stopped answering, so the job carried on here.`; }
        return state.recover(e);
      },
      onEvent: e => { if (e.type === 'turn_start') { steps++; show(); } } });
    if (helper) { jobAgent.baseUrl = `http://127.0.0.1:${helper.port}`; jobAgent.apiKey = helper.key; jobAgent.contextTokens = helper.context || state.cfg.context; box.appendChild(el('div', 'hint', `${esc(helper.name)} is doing the thinking.`)); }
    let r;
    try {
      r = await SwperOvernight.runJob({ agent: jobAgent, task, allowed, branch: job.branch, projectName: state.project.name, signal: abort.signal, onPhase: p => { phase = p; show(); } });
    } catch (err) {
      if (!abort.signal.aborted) throw err;
      r = { report: '## What I did\nThe job was stopped before it finished. Whatever it changed so far is on the branch.', declined: [], checks: 0 };
    }
    stop.remove();
    let report = r.report;
    if (r.declined && r.declined.length) report += '\n\n## Commands I skipped\nNot on the allowed list:\n' + r.declined.map(c => '- `' + c + '`').join('\n');
    const fin = await call('jobFinish', { task, report });
    status.textContent = `Finished in ${Math.max(1, Math.round((Date.now() - started) / 60000))} min · ${steps} steps · branch ${fin.branch}`;
    box.appendChild(el('div', 'bubble', md('# Good morning\n\n' + report)));
    const acts = el('div', 'actions');
    const see = el('button', 'btn', 'See the changes'), keep = el('button', 'btn primary', 'Keep the branch'), discard = el('button', 'btn', 'Discard');
    see.onclick = async () => { const d = await call('jobDiff'); const pre = el('pre'); pre.textContent = d; box.appendChild(pre); see.disabled = true; scrollDown(); };
    const close = async k => {
      const res = await call('jobClose', { keep: k });
      acts.remove();
      box.appendChild(el('div', 'hint', k ? `Kept on branch <code>${esc(res.branch)}</code> in ${esc(state.project.name)}. Look it over, then merge it when you're happy.` : 'Discarded. Nothing was changed in your project.'));
    };
    keep.onclick = () => close(true); discard.onclick = () => close(false);
    if (!fin.changed) acts.append(discard); else acts.append(see, keep, discard);
    box.appendChild(acts); scrollDown();
    endNight();
  }
  $('overnight').onclick = () => overnightCard().catch(err => alert(err.message));

  if (BAR) SwperBar.start({ call, md, esc, el, fileCard, chatTitle, state });
  else boot().catch(err => bootFail('swper couldn\'t start. Opening it again often helps; if it doesn\'t, report it and we\'ll fix it.', err.message));
})();
