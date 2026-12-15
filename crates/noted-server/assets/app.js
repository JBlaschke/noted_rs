// The server-rendered page is the source of truth for membership, rollups and versions.
(() => {
  const main = document.querySelector('.page-content');
  const message = document.createElement('div');
  message.className = 'live-message';
  message.setAttribute('role', 'status');
  main.before(message);

  const branch = '.tree-browser details[id^="tree-"]';
  function restoreTree(root) {
    try {
      for (const node of root.querySelectorAll(branch)) {
        const saved = localStorage.getItem(node.id);
        if (saved !== null) node.open = saved === 'open';
      }
    } catch { /* Storage is optional. */ }
  }
  restoreTree(main);
  main.addEventListener('toggle', ({target}) => {
    if (target.matches(branch)) {
      try { localStorage.setItem(target.id, target.open ? 'open' : 'closed'); } catch {}
    }
  }, true);

  const drafts = new Map();
  let revision = 0;
  function edited({target}) {
    if (target.form) drafts.set(target.form, ++revision);
  }
  main.addEventListener('input', edited);
  main.addEventListener('change', edited);
  function protectedPage() {
    return drafts.size || document.activeElement?.closest('form[action$="/move"]') ||
      main.querySelector('.item-editor, form[action^="/workflows/"][method=post], details[open]:not([id^="tree-"]), [role=alert], :scope > form[action^="/items/"][method=post]');
  }

  // Restore focus by the action and control, not the position of a row in a changing list.
  function focusKey(el) {
    return JSON.stringify([el.tagName, el.id, el.getAttribute('href'), el.closest('details')?.id,
      el.form?.getAttribute('action'), el.form?.elements.namedItem('stage')?.value, el.name,
      el.matches('button') ? [el.value, el.textContent] : null]);
  }
  let writing = false;
  let reading = false;
  let pending = false;
  let leaving = false;
  let nativeStages = false;
  const changed = 'changed elsewhere — reload to see the current version';
  async function refresh() {
    pending = true;
    if (reading || writing || leaving) return;
    pending = false;
    if (protectedPage()) { message.textContent = changed; return; }
    reading = true;
    const url = location.href;
    const before = revision;
    try {
      const response = await fetch(url, {cache: 'no-store'});
      const page = new DOMParser().parseFromString(await response.text(), 'text/html');
      if (leaving || location.href !== url || writing || pending) return;
      if (protectedPage() || before !== revision) { message.textContent = changed; return; }
      if (response.redirected) { location.assign(response.url); return; }
      const next = page.querySelector('.page-content');
      if (!response.ok || !next || !page.querySelector('.tab-bar')) throw Error();
      const active = document.activeElement;
      const controls = 'a[href], summary, input, button, textarea, select';
      const key = main.contains(active) ? focusKey(active) : null;
      const top = main.scrollTop;
      restoreTree(next);
      main.replaceChildren(...next.childNodes);
      document.title = page.title;
      document.querySelector('.top-bar h1').textContent = page.querySelector('.top-bar h1').textContent;
      const csrf = page.querySelector('.top-bar [name=csrf]');
      if (csrf) document.querySelector('.top-bar [name=csrf]').value = csrf.value;
      if (key) [...main.querySelectorAll(controls)].find(el => focusKey(el) === key)?.focus({preventScroll: true});
      main.scrollTop = top;
      message.textContent = '';
    } catch {
      nativeStages = true;
      message.textContent = 'could not refresh — reload to check the current version';
    } finally {
      reading = false;
      if (pending && !writing && !leaving) void refresh();
    }
  }

  // On an ambiguous write failure leave the next explicit submission to the browser.
  main.addEventListener('submit', async event => {
    const form = event.target;
    const stage = form.getAttribute('action')?.match(/^\/items\/[^/]+\/stages\/([^/]+)$/);
    if (!stage || !form.closest('.stage-row') || nativeStages || event.defaultPrevented) return;
    event.preventDefault();
    if (writing) return;
    const draft = drafts.get(form);
    const body = new URLSearchParams(new FormData(form));
    if (event.submitter?.name) body.append(event.submitter.name, event.submitter.value);
    writing = true;
    ++revision;
    try {
      const response = await fetch(form.action, {method: 'POST', body, headers: {Accept: 'application/json'}});
      if (leaving) return;
      if (response.redirected) {
        nativeStages = true;
        if (protectedPage()) message.textContent = 'session changed — sign in again to submit';
        else location.assign(response.url);
        return;
      }
      if ([409, 422].includes(response.status)) {
        nativeStages = true;
        pending = false;
        drafts.set(form, ++revision);
        message.textContent = response.status === 409 ? changed : 'invalid stage change — review and submit again';
        return;
      }
      if (!response.ok) throw Error();
      const answer = await response.json();
      if (answer.stage !== stage[1] || !answer.hash || !answer.status || !answer.state ||
          !Number.isInteger(answer.progress?.done) || !Number.isInteger(answer.progress.total)) throw Error();
      if (drafts.get(form) === draft) drafts.delete(form);
      // One fresh GET reconciles all sibling forms, sidebar rollups and filtered lists together.
      pending = true;
    } catch {
      nativeStages = true;
      pending = false;
      message.textContent = 'could not confirm the stage change — reload to check before submitting again';
    } finally {
      writing = false;
      if (pending && !leaving) void refresh();
    }
  });

  window.navigation?.addEventListener('navigate', event => {
    if (!event.hashChange && !event.downloadRequest) {
      leaving = true;
      event.signal.addEventListener('abort', () => { leaving = false; }, {once: true});
    }
  });
  if (!window.EventSource) return;
  let seq;
  function connect() {
    const events = new EventSource('/events');
    events.addEventListener('hello', event => {
      const current = JSON.parse(event.data).seq;
      if (seq !== current && (seq !== undefined || !protectedPage())) void refresh();
      seq = current;
    });
    events.addEventListener('changed', event => {
      seq = JSON.parse(event.data).seq;
      void refresh();
    });
    return events;
  }
  let events = connect();
  window.addEventListener('pagehide', () => { leaving = true; events.close(); });
  window.addEventListener('pageshow', event => {
    leaving = false;
    if (event.persisted) events = connect();
  });
})();
