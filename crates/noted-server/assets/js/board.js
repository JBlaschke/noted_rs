// Native forms remain the source of the card version, marker version and CSRF token.
(() => {
  const main = document.querySelector('main');
  if (!main?.querySelector('[data-board]')) return;
  const message = main.querySelector('[data-move-message]');
  const pointer = matchMedia('(pointer: fine)');
  const storageKey = 'noted.board.closed';
  let dragged, pressedControl, busy = false;

  function findCard(id) {
    return main.querySelector(`[data-card="${CSS.escape(id)}"]`);
  }

  function showReceipt(action, fields, text) {
    message.textContent = text;
    const undo = document.createElement('form');
    undo.method = 'post';
    undo.action = action;
    for (const [name, value] of Object.entries(fields)) {
      const input = document.createElement('input');
      input.type = 'hidden'; input.name = name; input.value = value; undo.append(input);
    }
    const button = document.createElement('button');
    button.textContent = 'Undo'; undo.append(button); message.append(undo);
  }

  // Keep a receipt with this history entry on reload, without triggering navigation
  // (the shared live updater stops refreshing once navigation begins).
  function remember(receipt) {
    if (window.navigation?.currentEntry) {
      navigation.updateCurrentEntry({state: {...navigation.currentEntry.getState(), boardReceipt: receipt}});
    }
  }

  const saved = window.navigation?.currentEntry?.getState()?.boardReceipt;
  if (saved) {
    const card = findCard(saved.id);
    if (card?.dataset.hash === saved.hash) {
      const form = card.querySelector('[data-card-form]');
      showReceipt(form.action, {csrf: form.elements.csrf.value, config: form.elements.config.value,
        next: form.elements.next.value, hash: saved.hash, column: saved.from, rank: saved.was, slot: 'rank'}, saved.text);
    } else if (card) {
      message.textContent = `${saved.text}; it has changed since`;
    } else {
      // A filter or a column's display limit can hide a perfectly current
      // receipt. Let the normal board GET check it against the full index.
      const url = new URL(location.href);
      for (const [name, value] of Object.entries({moved: saved.id, hash: saved.hash, from: saved.from, was: saved.was})) {
        url.searchParams.set(name, value);
      }
      if (url.pathname === '/board' && url.href !== location.href) { location.replace(url); return; }
    }
  }

  function restore() {
    if (!dragged?.isConnected) dragged = null;
    for (const card of main.querySelectorAll('[data-board] [data-card]')) card.draggable = pointer.matches;
    try {
      const open = new Set(JSON.parse(sessionStorage.getItem(storageKey) || '[]'));
      for (const section of main.querySelectorAll('[data-closed]')) {
        section.open = open.has(section.dataset.closed);
        if (section.open) section.parentElement.open = true;
      }
    } catch { /* Native disclosures also work without storage. */ }
  }
  restore();
  pointer.addEventListener('change', restore);
  main.addEventListener('noted:refreshed', restore);
  function reconcileReceipt() {
    const undo = message.querySelector('form');
    if (!undo) return;
    const card = findCard(new URL(undo.action).pathname.split('/')[2]);
    if (card && card.dataset.hash !== undo.elements.hash.value) {
      undo.remove(); message.append('; it has changed since');
    }
  }
  main.addEventListener('noted:refreshed', reconcileReceipt);
  main.addEventListener('toggle', ({target}) => {
    let section = target;
    if (!section.matches('[data-closed]')) {
      // Folding the enclosing column explicitly also dismisses its visible closed cards.
      section = target.querySelector(':scope > [data-closed]');
      if (target.open || !section?.open) return;
      section.open = false;
    }
    if (section.open) section.parentElement.open = true;
    try {
      const open = new Set(JSON.parse(sessionStorage.getItem(storageKey) || '[]'));
      if (section.open) open.add(section.dataset.closed); else open.delete(section.dataset.closed);
      sessionStorage.setItem(storageKey, JSON.stringify([...open]));
    } catch { /* Storage is optional. */ }
  }, true);

  main.addEventListener('pointerdown', ({target}) => {
    pressedControl = target.closest('a, button, summary, input, select');
  });
  main.addEventListener('dragstart', event => {
    const card = event.target.closest('[data-card]');
    if (!card) return;
    if (pressedControl || busy || !pointer.matches) { event.preventDefault(); return; }
    dragged = card;
    event.dataTransfer.effectAllowed = 'move';
    event.dataTransfer.setData('text/plain', card.dataset.card);
  });
  main.addEventListener('dragend', () => { dragged = null; });

  function targetList(target) {
    const list = target.closest('[data-column]');
    if (list) return list;
    const closed = target.closest('[data-closed]');
    const section = closed?.parentElement || target.closest('details');
    return section?.querySelector(':scope > [data-column]');
  }
  main.addEventListener('dragover', event => {
    if (dragged && targetList(event.target)) { event.preventDefault(); event.dataTransfer.dropEffect = 'move'; }
  });
  main.addEventListener('drop', event => {
    const list = targetList(event.target);
    if (!dragged || !list || busy) return;
    event.preventDefault();
    const card = dragged;
    dragged = null;
    const closed = card.closest('[data-closed]');
    const column = list.dataset.column;
    if (closed?.dataset.closed === column) return;
    const cards = [...list.querySelectorAll('[data-card]')].filter(c => c !== card);
    const below = cards.find(c => {
      const r = c.getBoundingClientRect();
      return event.clientY < r.top + r.height / 2;
    });
    const position = below ? cards.indexOf(below) : cards.length;
    const above = cards[position - 1];
    if (card.parentElement === list && card === list.querySelectorAll('[data-card]')[position]) return;
    const form = card.querySelector('[data-card-form]');
    const body = new URLSearchParams(new FormData(form));
    body.set('column', column);
    body.set('hash', card.dataset.hash);
    body.set('slot', above && !closed ? 'after' : 'top');
    if (above && !closed) body.set('anchor', above.dataset.card);
    void submit(form.action, body, card, () => {
      if (!closed && list.isConnected && card.isConnected) list.insertBefore(card, below || null);
    });
  });

  main.addEventListener('submit', event => {
    const form = event.target;
    if (!message.contains(form)) return;
    event.preventDefault();
    if (busy) return;
    const id = new URL(form.action).pathname.split('/')[2];
    const card = findCard(id);
    void submit(form.action, new URLSearchParams(new FormData(form)), card);
  });

  async function refreshBoard(next) {
    if (location.pathname === '/board') {
      if (!window.noted.holdsDraft(main) && !main.querySelector('[role=alert]')) return window.noted.refresh();

      // Supersede any live GET that started before the POST. If protection
      // declines the refresh synchronously, keep the existing status: this
      // request is for our own move, not a notification from another writer.
      const status = document.querySelector('[data-message]');
      const previous = status?.textContent;
      void window.noted.refresh();
      if (status && status.textContent !== previous) status.textContent = previous;
    }
    const url = new URL(next, location.origin);
    if (url.origin !== location.origin || url.pathname !== '/board') return;
    const current = main.querySelector('[data-board]');
    const response = await fetch(url, {cache: 'no-store'});
    if (!response.ok || response.redirected) return;
    const page = new DOMParser().parseFromString(await response.text(), 'text/html');
    const fresh = page.querySelector('[data-board]');
    // A live GET may already have installed another snapshot while this GET
    // was in flight. Only replace the board this request set out to refresh.
    if (!fresh || main.querySelector('[data-board]') !== current) return;
    const active = document.activeElement;
    const hadFocus = current.contains(active);
    for (const controls of current.querySelectorAll('[data-protect-open][open]')) {
      const card = controls.closest('[data-card]');
      const replacement = fresh.querySelector(`[data-card="${CSS.escape(card.dataset.card)}"] [data-protect-open]`);
      if (replacement) replacement.replaceWith(controls);
    }
    current.replaceWith(fresh);
    main.dispatchEvent(new Event('noted:refreshed'));
    if (hadFocus && active.isConnected) active.focus({preventScroll: true});
  }

  async function submit(action, body, card, place) {
    busy = true;
    card?.setAttribute('aria-busy', 'true');
    const id = new URL(action).pathname.split('/')[2];
    const title = card?.getAttribute('aria-label') || id;
    const originalMessage = message.querySelector('form')?.previousSibling?.textContent;
    try {
      const response = await fetch(action, {method: 'POST', body, headers: {Accept: 'application/json'}});
      if (!response.ok) {
        const page = new DOMParser().parseFromString(await response.text(), 'text/html');
        const notice = page.querySelector('[data-move-message]');
        const error = notice?.querySelector('[role=alert]');
        const reason = response.status === 409 ? 'it changed elsewhere' : error?.textContent ||
          (response.status === 503 && 'board kept changing; retry the move');
        message.textContent = ['The card was not moved', reason].filter(Boolean).join(' — ');
        if (response.status === 409 && body.get('slot') === 'rank' && notice && !notice.querySelector('form')) {
          error?.remove();
          const receipt = document.createElement('p');
          receipt.textContent = originalMessage ? `${originalMessage}; it has changed since` : notice.textContent;
          message.append(receipt);
        }
        return;
      }
      const answer = await response.json();
      if (card) card.dataset.hash = answer.hash;
      place?.();
      const text = `Moved ${title} to ${answer.column || 'Unsorted'}`;
      const from = answer.from || '', was = answer.was || '';
      showReceipt(action, {csrf: body.get('csrf'), next: body.get('next'), config: body.get('config'),
        hash: answer.hash, column: from, rank: was, slot: 'rank'}, text);
      remember({id, hash: answer.hash, from, was, text});
      const shown = findCard(id);
      if (shown && shown.dataset.hash !== body.get('hash')) reconcileReceipt();
    } catch {
      message.textContent = 'The card was not moved — reload to check its position';
    } finally {
      try { await refreshBoard(body.get('next')); }
      catch { message.append(' — reload to see the current board'); }
      finally {
        card?.removeAttribute('aria-busy');
        busy = false;
        reconcileReceipt();
      }
    }
  }
})();
