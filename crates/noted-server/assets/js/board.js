// Native forms remain the source of the card version, marker version and CSRF token.
(() => {
  const main = document.querySelector('main');
  if (!main?.querySelector('[data-board]')) return;
  const message = main.querySelector('[data-move-message]');
  const pointer = matchMedia('(pointer: fine)');
  const storageKey = 'noted.board.closed';
  let dragged, pressedControl, busy = false;

  function restore() {
    for (const card of main.querySelectorAll('[data-board] [data-card]')) card.draggable = pointer.matches;
    try {
      const open = new Set(JSON.parse(sessionStorage.getItem(storageKey) || '[]'));
      for (const section of main.querySelectorAll('[data-closed]')) section.open = open.has(section.dataset.closed);
    } catch { /* Native disclosures also work without storage. */ }
  }
  restore();
  pointer.addEventListener('change', restore);
  main.addEventListener('noted:refreshed', restore);
  main.addEventListener('toggle', ({target}) => {
    if (!target.matches('[data-closed]')) return;
    try {
      const open = new Set(JSON.parse(sessionStorage.getItem(storageKey) || '[]'));
      if (target.open) open.add(target.dataset.closed); else open.delete(target.dataset.closed);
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
      if (!closed) list.insertBefore(card, below || null);
    });
  });

  main.addEventListener('submit', event => {
    const form = event.target;
    if (!message.contains(form)) return;
    event.preventDefault();
    if (busy) return;
    const id = new URL(form.action).pathname.split('/')[2];
    const card = main.querySelector(`[data-card="${CSS.escape(id)}"]`);
    void submit(form.action, new URLSearchParams(new FormData(form)), card);
  });

  async function submit(action, body, card, place) {
    busy = true;
    card?.setAttribute('aria-busy', 'true');
    const id = new URL(action).pathname.split('/')[2];
    const title = card?.querySelector(`a[href="/items/${CSS.escape(id)}"]`)?.textContent || id;
    try {
      const response = await fetch(action, {method: 'POST', body, headers: {Accept: 'application/json'}});
      if (!response.ok) {
        const page = new DOMParser().parseFromString(await response.text(), 'text/html');
        const reason = page.querySelector('[data-move-message]')?.textContent;
        message.textContent = ['The card was not moved', response.status === 409 && 'it changed elsewhere', reason].filter(Boolean).join(' — ');
        return;
      }
      const answer = await response.json();
      if (card) card.dataset.hash = answer.hash;
      place?.();
      const receipt = {moved: id, hash: answer.hash, from: answer.from || '', was: answer.was || ''};
      const url = new URL(location.href);
      for (const [name, value] of Object.entries(receipt)) url.searchParams.set(name, value);
      history.replaceState(history.state, '', url);
      message.textContent = `Moved ${title} to ${answer.column || 'Unsorted'}`;
      const undo = document.createElement('form');
      undo.method = 'post';
      undo.action = action;
      const fields = {csrf: body.get('csrf'), next: body.get('next'), config: body.get('config'),
        hash: answer.hash, column: receipt.from, rank: receipt.was, slot: 'rank'};
      for (const [name, value] of Object.entries(fields)) {
        const input = document.createElement('input');
        input.type = 'hidden'; input.name = name; input.value = value; undo.append(input);
      }
      const button = document.createElement('button');
      button.textContent = 'Undo'; undo.append(button); message.append(undo);
    } catch {
      message.textContent = 'The card was not moved — reload to check its position';
    } finally {
      await window.noted.refresh();
      card?.removeAttribute('aria-busy');
      busy = false;
    }
  }
})();
