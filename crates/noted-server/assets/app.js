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
  let comparisonOpen = false;
  const acknowledged = new Set();
  const changed = 'changed elsewhere — reload to see the current version';

  // Only the stage forms and this todo's own meter are described by StageAnswer.
  function showStage(form, answer, observed) {
    const stages = form.closest('.todo-stages');
    const summary = stages.querySelector(':scope > p');
    const meter = summary.querySelector('progress');
    summary.firstChild.textContent = `${answer.state} `;
    meter.max = answer.progress.total;
    meter.value = answer.progress.done;
    meter.nextSibling.textContent = ` ${meter.value}/${meter.max}`;
    const row = form.closest('.stage-row');
    const statusText = row.querySelector('.stage-status-text');
    if (statusText) statusText.textContent = answer.status;
    for (const control of row.querySelectorAll('form.stage-status')) {
      if (drafts.has(control) || control.elements.hash.value !== observed) continue;
      const select = control.querySelector('select');
      if (select) select.value = answer.status;
      const checkbox = control.querySelector('button[role=checkbox]');
      if (checkbox) {
        const checked = answer.status === 'done';
        checkbox.setAttribute('aria-checked', String(checked));
        checkbox.value = checked ? 'not_started' : 'done';
      }
      control.elements.hash.value = answer.hash;
    }
  }

  function holdsDraft(node) {
    return [...drafts.keys()].some(form => node.contains(form)) ||
      node.querySelector('details[open], form[action$="/move"] :focus');
  }

  // Reconcile the acknowledged item without touching filters or other items' drafts.
  function refreshItem(path, next) {
    const selector = `form[action="${CSS.escape(path + '/state')}"]`;
    const article = main.querySelector(selector)?.closest('article');
    if (!article) return;
    const fresh = next.querySelector(selector)?.closest('article');
    if (!holdsDraft(article)) {
      if (fresh) article.replaceWith(fresh);
      else article.remove();
    } else if (fresh) {
      // Keep protected forms connected, including their selection and observed hash.
      for (const part of ['.item-actions', ':scope > .subtree-progress', '.todo-stages > p']) {
        const old = article.querySelector(part);
        const replacement = fresh.querySelector(part);
        if (old && replacement && !holdsDraft(old)) old.replaceWith(replacement);
      }
      for (const row of article.querySelectorAll('.stage-row')) {
        const action = row.querySelector('form').getAttribute('action');
        const current = fresh.querySelector(`form[action="${CSS.escape(action)}"]`)?.closest('.stage-row');
        if (!current) continue;
        if (!holdsDraft(row)) row.replaceWith(current);
        else {
          for (const control of row.querySelectorAll(':scope > form')) {
            const counterpart = current.querySelector(control.querySelector('select') ? 'select' : 'button[name=status]');
            if (!drafts.has(control) && counterpart) control.replaceWith(counterpart.form);
          }
        }
      }
      for (const control of article.querySelectorAll('.todo-stages > form')) {
        const action = control.getAttribute('action');
        const replacement = fresh.querySelector(`.todo-stages > form[action="${CSS.escape(action)}"]`);
        if (replacement && !drafts.has(control)) control.replaceWith(replacement);
      }
    }
    const sidebar = next.querySelector('.tree-sidebar');
    if (sidebar) {
      restoreTree(sidebar);
      main.querySelector('.tree-sidebar').replaceWith(sidebar);
    }
  }

  async function refresh() {
    if (comparisonOpen) return;
    pending = true;
    if (reading || writing || leaving) return;
    pending = false;
    if (protectedPage() && !acknowledged.size) { message.textContent = changed; return; }
    reading = true;
    const url = location.href;
    const before = revision;
    try {
      const response = await fetch(url, {cache: 'no-store'});
      const page = new DOMParser().parseFromString(await response.text(), 'text/html');
      if (leaving || comparisonOpen || location.href !== url || writing || pending) return;
      const protect = protectedPage() || before !== revision;
      if (protect && (!acknowledged.size || response.redirected)) { message.textContent = changed; return; }
      if (response.redirected) { location.assign(response.url); return; }
      const next = page.querySelector('.page-content');
      if (!response.ok || !next || !page.querySelector('.tab-bar')) throw Error();
      const active = document.activeElement;
      const controls = 'a[href], summary, input, button, textarea, select';
      const key = main.contains(active) ? focusKey(active) : null;
      const top = main.scrollTop;
      if (protect) {
        for (const path of acknowledged) refreshItem(path, next);
      } else {
        restoreTree(next);
        main.replaceChildren(...next.childNodes);
        document.title = page.title;
        document.querySelector('.top-bar h1').textContent = page.querySelector('.top-bar h1').textContent;
        const csrf = page.querySelector('.top-bar [name=csrf]');
        if (csrf) document.querySelector('.top-bar [name=csrf]').value = csrf.value;
      }
      acknowledged.clear();
      if (key && !active.isConnected) [...main.querySelectorAll(controls)].find(el => focusKey(el) === key)?.focus({preventScroll: true});
      main.scrollTop = top;
      message.textContent = protect ? 'stage saved — open forms kept their original versions' : '';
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
    if (!stage || !form.closest('.stage-row') || nativeStages || event.defaultPrevented) return;
    event.preventDefault();
    if (writing) return;
    const draft = drafts.get(form);
    const body = new URLSearchParams(new FormData(form));
    if (event.submitter?.name) body.append(event.submitter.name, event.submitter.value);
    writing = true;
    const buttons = main.querySelectorAll('.stage-status button:enabled');
    const focusedButton = document.activeElement;
    for (const button of buttons) button.disabled = true;
    message.textContent = 'saving stage…';
    const submittedAt = ++revision;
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
        const page = new DOMParser().parseFromString(await response.text(), 'text/html');
        const content = page.querySelector('.page-content');
        if (leaving) return;
        if (!content?.querySelector('form')) throw Error();
        const comparison = document.createElement('section');
        comparison.className = 'stage-comparison';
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
      if (!response.ok) throw Error();
      const answer = await response.json();
      if (answer.stage !== stage[2] || !answer.hash || !answer.status || !answer.state ||
          !Number.isInteger(answer.progress?.done) || !Number.isInteger(answer.progress.total)) throw Error();
      if (drafts.get(form) === draft) drafts.delete(form);
      if (leaving) return;
      showStage(form, answer, body.get('hash'));
      const options = form.closest('details');
      if (options && revision === submittedAt && !holdsDraft(options) &&
          (!options.contains(document.activeElement) || form.contains(document.activeElement))) {
        options.open = false;
      }
      acknowledged.add(stage[1]);
      // One fresh GET reconciles all sibling forms, sidebar rollups and filtered lists together.
      pending = true;
    } catch {
      nativeStages = true;
      pending = false;
      message.textContent = 'could not confirm the stage change — reload to check before submitting again';
    } finally {
      writing = false;
      for (const button of buttons) button.disabled = false;
      if (!leaving && document.activeElement === document.body && focusedButton?.matches('.stage-status button')) {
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
