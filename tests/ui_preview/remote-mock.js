// Stand-in for the Mac, for the phone page (web/remote): remote.js uses window.__REMOTE_API when
// it is there. ?screen= picks what the Mac is doing (see SCREENS). Used by shoot-remote.cjs.
(function () {
  const run = { id: 'c1', kind: 'run', title: 'swper wants to run this in pager:', body: 'python3 -m unittest test_pagination', warn: '', options: ['Run it', "Don't run"], free: false };
  const plan = [{ content: 'Find why page 1 skips the first items', status: 'completed' }, { content: 'Fix page_items and page_count', status: 'in_progress' }, { content: 'Run the tests', status: 'pending' }];
  const last = 'page_items started at page * per_page, so page 1 began at item 10. It should be (page - 1) * per_page. I changed that and page_count now rounds up, so 25 items make 3 pages.';
  const SCREENS = {
    working: { busy: true, status: 'Running python3 -m unittest · 42s', chat: 'Fix the pagination bug', plan, last: 'Found it: the first page starts one page too late. Fixing it now.', queued: 0, cards: [run] },
    ask: { busy: true, status: 'Thinking · 1m 4s', chat: 'Tidy up the docs', plan: [], last: '', cards: [{ id: 'c2', kind: 'ask', title: 'Which README should swper rewrite?', options: ['README.md', 'docs/README.md'], free: true }] },
    untrusted: { busy: true, status: 'Thinking · 12s', chat: 'Summarize my lease and save it', plan: [], last: '', cards: [{ id: 'c3', kind: 'change', title: 'swper wants to do this:', body: 'write lease-summary.md (2 KB)', warn: 'It read your files or mail in this chat, so it asks first.', options: ['Allow once', "Don't allow"], free: false }] },
    handoff: { busy: false, status: '', chat: 'Migrate the app to Swift 6', plan: [], last: '', cards: [{ id: 'c4', kind: 'handoff', title: 'Would you like to hand this off to BIGRIG?', text: 'It can think harder than this one. Your files stay on this computer.', options: ['Hand it off', 'Keep it here'], free: false }] },
    helper: { busy: true, helper: 'BIGRIG', status: 'Editing src/app.js · 3m 2s', chat: 'Refactor the settings screen', plan, last: 'Moving the settings into one place first.', queued: 1, cards: [] },
    night: { busy: true, night: { task: 'Add tests for the date parser and fix what fails', status: 'Checking its work · 48 steps · started 11:02 PM' }, chat: '', plan: [], last: '', cards: [] },
    idle: { busy: false, status: '', chat: 'Fix the pagination bug', plan: plan.map(x => ({ ...x, status: 'completed' })), last, cards: [] },
  };
  const q = new URLSearchParams(location.search), screen = q.get('screen') || 'working';
  const away = screen === 'away';
  window.__REMOTE_API = {
    get: since => since == null ? Promise.resolve({ version: 1, away, state: away ? null : SCREENS[screen] }) : new Promise(() => {}),
    post: body => { console.log('act', JSON.stringify(body)); return Promise.resolve({ ok: true }); },
  };
})();
