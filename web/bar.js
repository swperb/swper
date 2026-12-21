// The quick bar: Option+Space anywhere on the computer, one field, Return asks swper.
// It is the same page as the main window, in bar mode (the host's second window, or
// index.html?bar=1 in the UI preview), so it has the same agent, model and bridge. app.js hands
// over its helpers and starts this instead of the main window's chat.
//
// One question at a time, answered right here on this computer. The chat is kept in history (never
// over the main window's chat); "Open in swper" continues it in the main window. Esc puts the bar
// away; an answer still coming carries on, and the menu-bar item says "Thinking…".
(function (root) {
  'use strict';

  const DOING = {
    find_my_files: 'Looking through your files', read_found_file: 'Reading the file', calendar_events: 'Checking your calendar',
    search_mail: 'Looking through your mail', read_mail: 'Reading an email',
  };

  function start(h) {
    const { call, md, esc, el } = h;
    document.body.classList.add('bar-mode');
    const bar = el('div', 'qbar');
    bar.id = 'bar';
    bar.innerHTML = `
      <div class="qbar-row drag" data-tauri-drag-region>
        <span class="cursor">▍</span>
        <input id="barInput" autocomplete="off" spellcheck="false" placeholder="Ask your computer anything">
        <span id="barWork" class="qbar-work hidden"></span>
      </div>
      <div id="barOut" class="qbar-out body hidden"></div>
      <div id="barFoot" class="qbar-foot hidden"><span id="barNote" class="hint"></span><span class="grow"></span><button id="barOpen" class="btn">Open in swper</button></div>`;
    document.body.appendChild(bar);
    const $ = id => document.getElementById(id);
    const input = $('barInput'), out = $('barOut'), work = $('barWork'), foot = $('barFoot'), note = $('barNote');

    let agent = null, busy = false, fresh = true, chatId = '', text = '', openWhenDone = false, ready = null;

    // The window is as tall as what's in it: one line, or the answer too (the host clamps it).
    let sizing = 0;
    const fit = () => { cancelAnimationFrame(sizing); sizing = requestAnimationFrame(() => call('barSize', { height: Math.ceil(bar.getBoundingClientRect().height) }).catch(() => {})); };
    const working = what => { work.textContent = what || ''; work.classList.toggle('hidden', !what); };
    const setBusy = b => { busy = b; document.body.classList.toggle('bar-busy', b); call('activity', { who: 'bar', busy: b }).catch(() => {}); };

    // The model is the main window's: ready once swper is set up. Until then the field says so.
    async function connect() {
      for (;;) {
        try {
          const st = await call('status');
          if (st.phase === 'ready') break;
          if (st.phase === 'failed' || st.phase === 'unsupported') { input.placeholder = 'swper can’t answer on this computer yet. Open swper to see why.'; return null; }
        } catch (_) {}
        input.placeholder = 'swper is getting ready…';
        await new Promise(r => setTimeout(r, 2000));
      }
      const cfg = await call('config');
      h.state.cfg = cfg;   // fileCard words "Show in Finder" by it
      input.placeholder = 'Ask your computer anything';
      const personal = {
        findMyFiles: (query, type, limit) => call('findMyFiles', { query, type, limit }),
        readFoundFile: path => call('readFoundFile', { path }),
        calendar: (from, to, query) => call('calendar', { from, to, query }),
        searchMail: (query, limit, days) => call('searchMail', { query, limit, days: days || 0 }),
        readMail: id => call('readMail', { id }),
      };
      // Read-only things only: no project, nothing that edits or runs, so nothing to approve here.
      agent = new SwperAgent.Agent({ baseUrl: `http://127.0.0.1:${cfg.port}`, apiKey: cfg.key, tools: null, personal, onEvent, contextTokens: cfg.context });
      return agent;
    }

    let files = null;
    function onEvent(e) {
      switch (e.type) {
        case 'turn_start': if (!text) working('Thinking…'); break;
        case 'tool_start': working((DOING[e.name] || 'Working') + '…'); break;
        case 'token':
          working('');
          text += e.text; out.innerHTML = md(text); out.classList.remove('hidden');
          out.scrollTop = out.scrollHeight; fit(); break;
        case 'tool':
          if (e.files && e.files.length && h.fileCard) {
            if (!files) { files = el('div', 'found'); }
            for (const f of e.files.slice(0, 3 - files.children.length)) files.appendChild(h.fileCard(f));
          }
          working('Thinking…'); break;
        case 'notice': note.textContent = e.text; break;
        case 'done':
          if (!text && e.text) { text = e.text; out.innerHTML = md(text); out.classList.remove('hidden'); }
          break;
      }
    }

    async function ask(q) {
      q = q.trim();
      if (!q || busy) return;
      if (!agent && !(agent = await (ready || (ready = connect())))) return;
      if (fresh) { agent.reset('chat', ''); chatId = SwperAgent.chatId(); fresh = false; }
      bar.querySelectorAll('.found').forEach(n => n.remove());
      text = ''; files = null; out.innerHTML = ''; out.classList.add('hidden'); note.textContent = ''; foot.classList.add('hidden');
      setBusy(true); working('Thinking…'); fit();
      try { await agent.send(q); }
      catch (err) {
        const msg = /fetch|network|Failed|ECONN/i.test(String(err && err.message)) ? 'swper is still getting ready. Try again in a moment.' : 'swper couldn’t answer that just now. Try again, or open swper.';
        if (!text) { out.innerHTML = `<p>${esc(msg)}</p>`; out.classList.remove('hidden'); }
      } finally {
        setBusy(false); working('');
        if (files) out.after(files);
        foot.classList.remove('hidden'); input.select();
        await save(); fit();
        if (openWhenDone) { openWhenDone = false; openInSwper(); }
      }
    }

    // History only: the bar's chat shows in Recents, and never replaces the main window's chat.
    function save() {
      if (!agent || !chatId || !agent.messages.some(m => m.role === 'user')) return Promise.resolve();
      const now = new Date().toISOString();
      const snap = { v: 1, reason: '', savedAt: now, updatedAt: now, chatId, project: null, autoRun: false, draft: '', working: false, partial: '', queued: [],
        mode: agent.mode, messages: agent.messages, notes: agent.notes, plan: agent.plan || [], personalOn: agent.personalOn, projectsOn: agent.projectsOn, untrusted: !!agent.untrusted };
      const meta = { id: chatId, title: h.chatTitle(agent.messages), savedAt: now, project: '', path: '' };
      return call('saveChat', { data: JSON.stringify(snap), id: chatId, meta: JSON.stringify(meta), historyOnly: true }).catch(() => {});
    }
    async function openInSwper() {
      if (busy) { openWhenDone = true; note.textContent = 'Opening in swper when the answer is done…'; return; }
      await save();
      fresh = true;
      call('barOpen', { id: chatId }).catch(() => {});
    }

    input.addEventListener('keydown', e => {
      if (e.key === 'Enter' && !e.isComposing) { e.preventDefault(); if (e.metaKey || e.ctrlKey) openInSwper(); else ask(input.value); }
    });
    document.addEventListener('keydown', e => { if (e.key === 'Escape') { e.preventDefault(); call('barHide').catch(() => {}); } });
    $('barOpen').onclick = openInSwper;
    // Each time Option+Space brings it up: ready to type, and a new question starts a new chat.
    root.swperBarShown = () => { input.focus(); input.select(); if (!busy && text) fresh = true; };
    ready = connect();
    input.focus();
    fit();
  }

  root.SwperBar = { start };
})(window);
