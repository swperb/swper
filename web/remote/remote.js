// swper on your phone (desktop/src/remote.rs serves this page over the owner's Tailscale).
// It shows what swper on the Mac is doing, the cards waiting for an answer, and the last reply,
// and it can send a message, answer a card or stop. The Mac's page stays the source of truth: the
// phone only asks, and the Mac does it exactly as if the person had clicked there.
(function () {
  'use strict';
  const $ = id => document.getElementById(id);
  const esc = s => String(s == null ? '' : s).replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  const el = (tag, cls, html) => { const e = document.createElement(tag); if (cls) e.className = cls; if (html != null) e.innerHTML = html; return e; };
  const mac = (location.hostname.split('.')[0] || 'your Mac');
  $('mac').textContent = /^\d/.test(mac) ? 'your Mac' : mac;

  // The two doors. The custom header is what lets the Mac tell this page from another website.
  const api = window.__REMOTE_API || {
    get: since => fetch('/remote/api/state' + (since == null ? '' : '?since=' + since), { headers: { 'X-Swper': '1' }, cache: 'no-store' })
      .then(r => { if (!r.ok) throw new Error(r.status); return r.json(); }),
    post: body => fetch('/remote/api/act', { method: 'POST', headers: { 'X-Swper': '1', 'Content-Type': 'application/json' }, body: JSON.stringify(body) })
      .then(async r => { const j = await r.json().catch(() => ({})); if (!r.ok) throw new Error(j.error || 'The Mac said no.'); return j; }),
  };

  let version = null, last = null, sending = false;

  function toast(text, bad) {
    const t = $('toast'); t.textContent = text; t.classList.toggle('bad', !!bad); t.classList.remove('hidden');
    clearTimeout(toast.t); toast.t = setTimeout(() => t.classList.add('hidden'), 4000);
  }

  async function act(body, okText) {
    try { await api.post(body); if (okText) toast(okText); return true; }
    catch (e) { toast(e.message || 'That didn’t reach the Mac.', true); return false; }
  }

  // ---------- drawing ----------
  function render(r) {
    const away = !r || r.away, s = (r && r.state) || {};
    last = s;
    $('dot').className = 'dot ' + (away ? 'off' : s.busy || s.night ? 'busy' : 'on');
    if (away) {
      $('nowLine').textContent = 'swper isn’t open on this Mac';
      $('nowSub').textContent = 'Open swper there and this page wakes up.';
    } else if (s.night) {
      $('nowLine').textContent = 'Overnight job running';
      $('nowSub').textContent = s.helper ? `${s.helper} is doing the thinking` : '';
    } else if (s.busy) {
      $('nowLine').textContent = s.helper ? `${s.helper} is helping` : (s.status || 'Working');
      $('nowSub').textContent = [s.helper ? s.status : '', s.chat, s.queued ? `${s.queued} message${s.queued === 1 ? '' : 's'} waiting` : ''].filter(Boolean).join(' · ');
    } else {
      $('nowLine').textContent = (s.cards || []).length ? 'swper needs you' : 'Ready';
      $('nowSub').textContent = s.chat || '';
    }
    if (!away && s.cards && s.cards.length && !s.busy) $('nowLine').textContent = 'swper needs you';

    const night = $('night');
    night.classList.toggle('hidden', away || !s.night);
    if (s.night && !away) night.innerHTML = `<h3>Do it overnight</h3><p>${esc(s.night.task || '')}</p><div class="bar">${esc(s.night.status || 'Working')}</div>`;

    drawCards(away ? [] : s.cards || []);

    const plan = $('plan'), items = away ? [] : s.plan || [];
    plan.classList.toggle('hidden', !items.length);
    if (items.length) {
      const done = items.filter(x => x.status === 'completed').length;
      plan.innerHTML = `<div class="head">Task list <span>${done} of ${items.length}</span></div><ol>` +
        items.map(x => `<li class="${esc(x.status)}">${esc(x.content)}</li>`).join('') + '</ol>';
    }

    $('last').classList.toggle('hidden', away || !s.last);
    if (s.last) $('lastText').textContent = s.last;

    const stop = $('stop');
    stop.classList.toggle('hidden', away || !(s.busy || s.night));
    stop.textContent = s.night ? 'Stop the overnight job' : 'Stop';
    $('send').disabled = away;
    $('input').placeholder = away ? 'swper isn’t open on the Mac' : s.night ? 'Saved on the Mac for after the job' : s.busy ? 'Add a message for swper' : `Message swper on ${$('mac').textContent}`;
  }

  // A card is drawn once and kept while it waits, so a half-typed answer isn't lost on a redraw.
  function drawCards(cards) {
    const box = $('cards'), want = new Set(cards.map(c => c.id));
    for (const n of [...box.children]) if (!want.has(n.dataset.id)) n.remove();
    for (const c of cards) {
      if ([...box.children].some(n => n.dataset.id === c.id)) continue;
      const card = el('div', 'card waiting');
      card.dataset.id = c.id;
      card.innerHTML = `<h3>${esc(c.title)}</h3>` + (c.text ? `<p>${esc(c.text)}</p>` : '') + (c.body ? `<pre>${esc(c.body)}</pre>` : '') +
        (c.warn ? `<p class="warn">${esc(c.warn)}</p>` : '');
      const row = el('div', 'actions');
      const answered = () => card.querySelectorAll('button,textarea').forEach(b => b.disabled = true);
      (c.options || []).forEach((o, i) => {
        const b = el('button', i ? 'btn' : 'btn primary', esc(o));
        b.onclick = async () => { answered(); if (!await act({ kind: 'answer', card: c.id, choice: i }, `Answered: ${o}`)) card.querySelectorAll('button,textarea').forEach(x => x.disabled = false); };
        row.appendChild(b);
      });
      card.appendChild(row);
      if (c.free) {
        const other = el('div', 'other'), ta = el('textarea'), go = el('button', 'btn', 'Send');
        ta.rows = 1; ta.placeholder = (c.options || []).length ? 'Or type another answer' : 'Type your answer';
        go.onclick = async () => { const t = ta.value.trim(); if (!t) return ta.focus(); answered(); if (!await act({ kind: 'answer', card: c.id, text: t }, 'Answer sent')) card.querySelectorAll('button,textarea').forEach(x => x.disabled = false); };
        other.append(ta, go); card.appendChild(other);
      }
      box.appendChild(card);
    }
  }

  // ---------- sending ----------
  async function send() {
    const t = $('input').value.trim();
    if (!t || sending) return;
    sending = true; $('send').disabled = true;
    const busy = last && last.busy;
    if (await act({ kind: 'send', text: t }, busy ? 'Sent. swper reads it at its next step.' : 'Sent.')) { $('input').value = ''; grow(); }
    sending = false; $('send').disabled = !!(last && last.away);
  }
  function grow() { const t = $('input'); t.style.height = 'auto'; t.style.height = Math.min(140, t.scrollHeight) + 'px'; }
  $('send').onclick = send;
  $('input').oninput = grow;
  $('input').onkeydown = e => { if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); send(); } };
  $('stop').onclick = () => act({ kind: 'stop' }, 'Stopping…');
  $('last').onclick = () => $('last').classList.toggle('open');

  // ---------- listening ----------
  // Long polls: the Mac answers as soon as something changes, or after 20 s.
  async function listen() {
    for (;;) {
      try {
        const r = await api.get(version);
        version = r.version; render(r);
      } catch (_) {
        $('dot').className = 'dot off';
        $('nowLine').textContent = `Can’t reach ${$('mac').textContent}`;
        $('nowSub').textContent = 'Is it awake, with Tailscale on? This page tries again by itself.';
        version = null;
        await new Promise(r => setTimeout(r, 3000));
      }
      if (window.__REMOTE_API && window.__REMOTE_API.once) return;
    }
  }
  // Back from the background (iOS pauses the page): look at once.
  document.addEventListener('visibilitychange', () => { if (!document.hidden && window.__REMOTE_API == null) api.get(null).then(r => { version = r.version; render(r); }).catch(() => {}); });
  listen();
})();
