// The server-rendered page is the source of truth for membership, rollups and versions.
(() => {
  const main = document.querySelector('main');
  const message = document.createElement('div');
  message.dataset.message = '';
  message.setAttribute('role', 'status');
  main.before(message);

  const branch = '[data-tree-node]';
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
  const configure = main.querySelector('[data-kind-options]');
  if (configure) {
    configure.form.elements.kind.addEventListener('change', () => configure.form.requestSubmit(configure));
    configure.hidden = true;
  }
  main.addEventListener('change', event => {
    edited(event);
    if (event.target.matches('[data-autosubmit]')) event.target.form?.requestSubmit();
  });
  function protectedPage() {
    return drafts.size || document.activeElement?.closest('[data-protect-focus]') ||
      main.querySelector('[data-draft], [data-protect-open][open], [role=alert]');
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
  let comparisonOpen = false;
  const acknowledged = new Set();
  const changed = 'changed elsewhere — reload to see the current version';

  function holdsDraft(node) {
    return [...drafts.keys()].some(form => node.contains(form)) ||
      node.matches('[data-draft]') || node.querySelector('[data-draft], [data-protect-open][open], [data-protect-focus] :focus');
  }

  // Reconcile the acknowledged item without touching filters or other items' drafts.
  function refreshItem(path, next) {
    const selector = `[data-item="${CSS.escape(path.split('/').pop())}"]`;
    const article = main.querySelector(selector);
    if (!article) return;
    const fresh = next.querySelector(selector);
    if (!holdsDraft(article)) {
      if (fresh) article.replaceWith(fresh);
      else article.remove();
    } else if (fresh) {
      // Keep protected forms connected, including their selection and observed hash.
      const saved = acknowledged.has(path);
      const parts = ['[data-item-heading]', '[data-item-values]', '[data-activity-count]', '[data-activity-list]',
        '[data-item-body]', '[data-child-items]', '[data-linked-items]', '[data-resource-list]', '[data-state-form]', '[data-stages] > p'];
      if (saved) parts.push('[data-item-actions]');
      for (const part of parts) {
        const old = article.querySelector(part);
        const replacement = fresh.querySelector(part);
        if (old && replacement && !holdsDraft(old)) old.replaceWith(replacement);
      }
      const rows = new Map([...article.querySelectorAll('[data-stage-row]')].map(row => [row.dataset.stageRow, row]));
      let anchor = article.querySelector('[data-stages] > form');
      for (const current of [...fresh.querySelectorAll('[data-stage-row]')].reverse()) {
        const row = rows.get(current.dataset.stageRow);
        rows.delete(current.dataset.stageRow);
        if (!row || (saved && !holdsDraft(row))) {
          anchor.before(current);
          row?.remove();
          anchor = current;
        } else {
          // A kept options form must still submit its observed version. The heading
          // and quick checkbox are independent of it and follow the current stage.
          row.querySelector('h3').replaceWith(current.querySelector('h3'));
          const quick = row.querySelector(':scope > [data-stage-form]');
          if (!holdsDraft(quick)) quick.replaceWith(current.querySelector(':scope > [data-stage-form]'));
          if (!holdsDraft(row) && row.nextElementSibling !== anchor) anchor.before(row);
          anchor = row;
        }
      }
      for (const removed of rows.values()) if (!holdsDraft(removed)) removed.remove();
      if (!saved) return;
      for (const control of article.querySelectorAll('[data-stages] > form')) {
        const action = control.getAttribute('action');
        const replacement = fresh.querySelector(`[data-stages] > form[action="${CSS.escape(action)}"]`);
        if (replacement && !drafts.has(control)) control.replaceWith(replacement);
      }
    }
  }

  async function refresh() {
    if (comparisonOpen) return;
    pending = true;
    if (reading || writing || leaving) return;
    pending = false;
    const detail = main.querySelector(':scope > [data-item]');
    if (protectedPage() && !acknowledged.size && !detail) { message.textContent = changed; return; }
    reading = true;
    const url = location.href;
    const before = revision;
    try {
      const response = await fetch(url, {cache: 'no-store'});
      const {ok} = response;
      const page = new DOMParser().parseFromString(await response.text(), 'text/html');
      if (leaving || comparisonOpen || location.href !== url || writing || pending) return;
      const protect = protectedPage() || before !== revision;
      if (protect && ((!acknowledged.size && !detail) || response.redirected)) { message.textContent = changed; return; }
      if (response.redirected) { location.assign(response.url); return; }
      const next = page.querySelector('main');
      if (!ok || !next || !page.querySelector('script[src="/static/app.js"]')) throw Error();
      const active = document.activeElement;
      const controls = 'a[href], summary, input, button, textarea, select';
      const key = main.contains(active) ? focusKey(active) : null;
      const top = main.scrollTop;
      restoreTree(next);
      const regions = main.querySelectorAll('[data-live]');
      for (const [index, region] of regions.entries()) {
        if (protect && holdsDraft(region)) continue;
        const fresh = region.dataset.live
          ? next.querySelector(`[data-live="${CSS.escape(region.dataset.live)}"]`)
          : next.querySelectorAll('[data-live]')[index];
        if (fresh) region.replaceWith(fresh.cloneNode(true));
      }
      if (protect) {
        if (detail) refreshItem(location.pathname, next);
        else for (const path of acknowledged) refreshItem(path, next);
      } else {
        if (!regions.length && main.hasAttribute('data-live')) main.replaceChildren(...next.childNodes);
        document.title = page.title;
        const csrf = page.querySelector('header [name=csrf]');
        if (csrf) for (const field of document.querySelectorAll('header [name=csrf]')) field.value = csrf.value;
      }
      const saved = acknowledged.size > 0;
      acknowledged.clear();
      if (key && !active.isConnected) [...main.querySelectorAll(controls)].find(el => focusKey(el) === key)?.focus({preventScroll: true});
      main.scrollTop = top;
      message.textContent = protect ? (saved ? 'stage saved — open forms kept their original versions' : changed) : '';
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
    const stage = form.getAttribute('action')?.match(/^(\/items\/[^/]+)\/stages\/([^/]+)$/);
    const advance = form.matches('[data-advance-form]');
    if (!(advance || (stage && form.matches('[data-stage-form]'))) || nativeStages || event.defaultPrevented) return;
    event.preventDefault();
    if (writing) return;
    const draft = drafts.get(form);
    const body = new URLSearchParams(new FormData(form));
    if (event.submitter?.name) body.append(event.submitter.name, event.submitter.value);
    writing = true;
    const buttons = main.querySelectorAll(':is([data-stage-form],[data-advance-form]) button:enabled');
    const focusedButton = document.activeElement;
    for (const button of buttons) button.disabled = true;
    message.textContent = 'saving stage…';
    const submittedAt = ++revision;
    try {
      const response = await fetch(form.action, {method: 'POST', body, headers: {Accept: 'application/json'}});
      const {ok} = response;
      if (leaving) return;
      if (advance && response.redirected && ok && new URL(response.url).pathname !== '/login') {
        if (drafts.get(form) === draft) drafts.delete(form);
        acknowledged.add(new URL(form.action).pathname.replace(/\/advance$/, ''));
        pending = true;
        return;
      }
      if (response.redirected) {
        nativeStages = true;
        if (protectedPage()) message.textContent = 'session changed — sign in again to submit';
        else location.assign(response.url);
        return;
      }
      if ([409, 422].includes(response.status)) {
        const page = new DOMParser().parseFromString(await response.text(), 'text/html');
        const content = page.querySelector('main');
        if (leaving) return;
        if (!content?.querySelector('form')) throw Error();
        const comparison = document.createElement('section');
        comparison.dataset.comparison = '';
        comparison.tabIndex = -1;
        comparison.setAttribute('aria-label', 'Review stage change');
        comparison.append(...content.childNodes);
        main.prepend(comparison);
        comparison.focus();
        comparisonOpen = true;
        nativeStages = true;
        pending = false;
        message.textContent = response.status === 409 ? 'stage changed — compare versions below' : 'review the invalid stage change below';
        return;
      }
      if (!ok) throw Error();
      const {stage: saved, hash, status, state, progress} = await response.json();
      if (saved !== stage[2] || !hash || !status || !state ||
          !Number.isInteger(progress?.done) || !Number.isInteger(progress.total)) throw Error();
      if (drafts.get(form) === draft) drafts.delete(form);
      if (leaving) return;
      const options = form.closest('[data-protect-open]');
      if (options && revision === submittedAt && !holdsDraft(options) &&
          (!options.contains(document.activeElement) || form.contains(document.activeElement))) {
        options.open = false;
      }
      acknowledged.add(stage[1]);
      // One fresh GET reconciles all sibling forms, subtree rollups and filtered lists together.
      pending = true;
    } catch {
      nativeStages = true;
      pending = false;
      message.textContent = 'could not confirm the stage change — reload to check before submitting again';
    } finally {
      writing = false;
      for (const button of buttons) button.disabled = false;
      if (!leaving && document.activeElement === document.body && focusedButton?.matches(':is([data-stage-form],[data-advance-form]) button')) {
        focusedButton.focus({preventScroll: true});
      }
      if (message.textContent === 'saving stage…') message.textContent = 'stage saved';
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
  let events;
  function connect(resuming) {
    if (document.hidden || leaving || events) return;
    events = new EventSource('/events');
    events.addEventListener('hello', event => {
      const current = JSON.parse(event.data).seq;
      if (resuming || (seq !== current && (seq !== undefined || !protectedPage()))) void refresh();
      resuming = false;
      seq = current;
    });
    events.addEventListener('changed', event => {
      seq = JSON.parse(event.data).seq;
      void refresh();
    });
  }
  function disconnect() {
    events?.close();
    events = null;
  }
  connect(false);
  document.addEventListener('visibilitychange', () => {
    if (document.hidden) disconnect();
    else connect(true);
  });
  window.addEventListener('pagehide', () => { leaving = true; disconnect(); });
  window.addEventListener('pageshow', event => {
    leaving = false;
    if (event.persisted) connect(true);
  });
})();
