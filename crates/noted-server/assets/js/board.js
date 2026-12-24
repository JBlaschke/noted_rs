// Native forms remain the source of every version and of the CSRF token. The script adds gestures
// to them: the drag of a card and of a column, Undo in place, U and the arrow keys.
(() => {
  const main = document.querySelector('main');
  if (!main?.querySelector('[data-board]')) return;
  const wrap = main.querySelector('[data-move-message]');
  const box = wrap?.querySelector('[data-toast]');
  const pointer = matchMedia('(pointer: fine)');
  const wide = matchMedia('(min-width: 900px)');
  const storageKey = 'noted.board.closed';
  const receiptKeys = ['moved', 'hash', 'from', 'was'];
  let dragged, draggedColumn, pressedControl, busy = false;

  // drop-anchor:begin
  // Where a dragged column lands. `columns` are the labelled columns in board order, as
  // {label, left, right}; `x` is the pointer's position. The answer is the label of the column
  // that the dragged one goes before, '' for the end, or null when that is where it already is.
  function dropAnchor(columns, x, label) {
    const rest = columns.filter(column => column.label !== label);
    const next = rest.find(column => x < (column.left + column.right) / 2);
    const anchor = next ? next.label : '';
    const at = columns.findIndex(column => column.label === label);
    const was = at < 0 ? undefined : columns[at + 1]?.label ?? '';
    return anchor === was ? null : anchor;
  }
  // drop-anchor:end

  // refusal:begin
  // What the toast says after the answer to a post: the script's own words as a string, or
  // undefined when the toast that the page drew (if it drew one) is what to show. The first
  // argument is what came back: the status, whether it was a 200 (`ok`), whether the page carried
  // a board and the text of its toast ('' when it has none); `text` is the page's text, which a
  // 503 explains with. A post with a `conflict` is a drop, and the script words every refusal of
  // it: a 409 is "it changed elsewhere" (the page's toast tells a user without a script to
  // reload, but the board has been replaced already) and a 422 is the page's sentence, which
  // names the neighbours, after `failure`. Undo and a column move show the page's toast.
  function refusal({status, ok, board, note}, {failure, conflict}, text) {
    if (ok) return undefined;
    if (conflict !== undefined) {
      if (status === 409 && board) return `${failure} — ${conflict}`;
      if (status === 422 && note) return `${failure} — ${note}`;
    }
    if (note) return undefined;
    return status === 503 ? `${failure} — ${text}` : failure;
  }
  // refusal:end

  function findCard(id) {
    return main.querySelector(`[data-card="${CSS.escape(id)}"]`);
  }

  function columnOf(element) {
    return element.closest('[data-board] > *');
  }

  function say(text) {
    box?.replaceChildren(document.createTextNode(text));
  }

  // The server draws the toast; the script takes its children.
  function show(note) {
    box?.replaceChildren(...[...note.childNodes].map(node => document.importNode(node, true)));
  }

  function receiptInAddress() {
    return receiptKeys.some(key => new URL(location.href).searchParams.has(key));
  }

  // A reload of the receipt's address draws the toast again, checked by the server, until the
  // toast closes or times out and the four values leave the address.
  function setAddress(url) {
    const next = new URL(url, location.href);
    if (next.origin !== location.origin || next.pathname !== '/board') return;
    history.replaceState(history.state, '', next.pathname + next.search + location.hash);
  }
  function cleanAddress() {
    if (!receiptInAddress()) return;
    const url = new URL(location.href);
    for (const key of receiptKeys) url.searchParams.delete(key);
    history.replaceState(history.state, '', url.pathname + url.search + url.hash);
  }
  if (box) {
    if (!box.childNodes.length) cleanAddress();
    new MutationObserver(() => { if (!box.childNodes.length) cleanAddress(); })
      .observe(box, {childList: true});
  }

  function restore() {
    const handles = pointer.matches && wide.matches;
    for (const handle of main.querySelectorAll('[data-column-handle]')) {
      handle.hidden = !handles;
      handle.draggable = handles;
    }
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
  wide.addEventListener('change', restore);
  main.addEventListener('noted:refreshed', restore);

  // A card that was written after the move: the toast keeps its words and loses Undo.
  function reconcileReceipt() {
    const undo = box?.querySelector('form');
    if (!undo) return;
    const card = findCard(new URL(undo.action).pathname.split('/')[2]);
    if (card && card.dataset.hash !== undo.elements.hash.value) {
      const text = undo.previousElementSibling || box;
      undo.remove();
      text.append('; it has changed since');
    }
  }
  main.addEventListener('noted:refreshed', reconcileReceipt);

  // The board is its own scroller, and a live refresh replaces it with an element that starts at
  // 0 (and is no longer the `:target` of the receipt's `#card-ID`). `scroll` does not bubble, so a
  // capture on `main` remembers where the board was last seen, since the refresh reports after
  // the old element is gone.
  let scrolled;
  main.addEventListener('scroll', ({target}) => {
    if (target.matches?.('[data-board]')) scrolled = {left: target.scrollLeft, top: target.scrollTop};
  }, {capture: true, passive: true});
  // The address of a receipt ends at the card and the browser scrolls there while the page loads.
  // The first refresh after that load shows the card again, unless the user has done anything
  // before it: a later refresh never pulls them back.
  let receiptCard = box?.childNodes.length ? new URL(location.href).searchParams.get('moved') : null;
  for (const type of ['wheel', 'touchstart', 'keydown', 'pointerdown']) {
    document.addEventListener(type, () => { receiptCard = null; }, {capture: true, passive: true, once: true});
  }
  main.addEventListener('noted:refreshed', () => {
    const board = main.querySelector('[data-board]');
    if (board && scrolled) { board.scrollLeft = scrolled.left; board.scrollTop = scrolled.top; }
    const id = receiptInAddress() ? receiptCard : null;
    receiptCard = null;
    // After the refresh of core.js, which puts back the scroll of `main` when it has finished.
    if (id) queueMicrotask(() => findCard(id)?.scrollIntoView({block: 'nearest', inline: 'nearest'}));
  });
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
    const handle = event.target.closest('[data-column-handle]');
    if (handle) {
      if (busy || !handle.draggable) { event.preventDefault(); return; }
      draggedColumn = handle.dataset.columnHandle;
      event.dataTransfer.effectAllowed = 'move';
      event.dataTransfer.setData('text/plain', draggedColumn);
      event.dataTransfer.setDragImage(handle.parentElement, 16, 16);
      columnOf(handle).setAttribute('aria-grabbed', 'true');
      return;
    }
    const card = event.target.closest('[data-card]');
    if (!card) return;
    if (pressedControl || busy || !pointer.matches) { event.preventDefault(); return; }
    dragged = card;
    event.dataTransfer.effectAllowed = 'move';
    event.dataTransfer.setData('text/plain', card.dataset.card);
  });
  main.addEventListener('dragend', () => {
    dragged = null;
    draggedColumn = undefined;
    markDrop(null);
    for (const column of main.querySelectorAll('[aria-grabbed]')) column.removeAttribute('aria-grabbed');
  });

  function columnBoxes() {
    return [...main.querySelectorAll('[data-board] [data-column-handle]')].map(handle => {
      const rect = columnOf(handle).getBoundingClientRect();
      return {label: handle.dataset.columnHandle, left: rect.left, right: rect.right, element: columnOf(handle)};
    });
  }
  // The indicator sits at the edge where the column would go: before the anchor, or before the
  // dashed "Add column" at the end.
  function markDrop(target) {
    for (const marked of main.querySelectorAll('[aria-dropeffect]')) marked.removeAttribute('aria-dropeffect');
    target?.setAttribute('aria-dropeffect', 'move');
  }
  function dropTarget(event) {
    const columns = columnBoxes();
    const anchor = dropAnchor(columns, event.clientX, draggedColumn);
    if (anchor === null) return {anchor, element: null};
    return {anchor, element: anchor === '' ? main.querySelector('[data-add-column]')
      : columns.find(column => column.label === anchor)?.element};
  }

  function targetList(target) {
    const list = target.closest('[data-column]');
    if (list) return list;
    const closed = target.closest('[data-closed]');
    const section = closed?.parentElement || target.closest('details');
    return section?.querySelector(':scope > [data-column]');
  }
  main.addEventListener('dragover', event => {
    if (draggedColumn !== undefined) {
      if (!event.target.closest('[data-board]')) return;
      event.preventDefault();
      event.dataTransfer.dropEffect = 'move';
      markDrop(dropTarget(event).element);
    } else if (dragged && targetList(event.target)) {
      event.preventDefault();
      event.dataTransfer.dropEffect = 'move';
    }
  });
  main.addEventListener('drop', event => {
    if (draggedColumn !== undefined) {
      if (!event.target.closest('[data-board]')) return;
      event.preventDefault();
      const label = draggedColumn;
      const {anchor} = dropTarget(event);
      draggedColumn = undefined;
      markDrop(null);
      if (anchor !== null && !busy) void moveColumn({action: 'move', column: label, anchor});
      return;
    }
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
    void send(form.action, body, {card, failure: 'The card was not moved', conflict: 'it changed elsewhere'});
  });

  // A choice in a filter picker applies at once, as the select that it replaced did. The picker's
  // boxes are `layout::picker`'s and carry no `data-autosubmit`; without this script the Filter
  // button applies the choice.
  main.addEventListener('change', event => {
    const box = event.target;
    if (box.matches?.('[data-live="board-controls"] [data-pick] input[type=radio]')) box.form?.requestSubmit();
  });

  // The `hash` and the token of every form in a column menu are the `noted.toml` the page showed.
  function moveColumn(fields) {
    const form = main.querySelector('[data-add-column] form');
    if (!form) return;
    const body = new URLSearchParams({csrf: form.elements.csrf.value, hash: form.elements.hash.value, ...fields});
    // `form.action` would be the button named `action`.
    return send(form.getAttribute('action'), body, {failure: 'The column was not moved'});
  }

  document.addEventListener('keydown', event => {
    if (event.defaultPrevented || event.ctrlKey || event.metaKey || event.altKey) return;
    const handle = event.target.closest?.('[data-column-handle]');
    if (handle && (event.key === 'ArrowLeft' || event.key === 'ArrowRight') && !event.shiftKey) {
      event.preventDefault();
      const labels = [...main.querySelectorAll('[data-board] [data-column-handle]')].map(h => h.dataset.columnHandle);
      const at = labels.indexOf(handle.dataset.columnHandle);
      const left = event.key === 'ArrowLeft';
      if (busy || (left ? at <= 0 : at + 1 >= labels.length)) return;
      void moveColumn({action: left ? 'left' : 'right', column: labels[at]});
      return;
    }
    if (event.key !== 'u' || event.shiftKey || event.target.closest?.('input, textarea, select, [contenteditable]')) return;
    const undo = box?.querySelector('form button');
    if (undo && !busy) { event.preventDefault(); undo.click(); }
  });

  main.addEventListener('submit', event => {
    const form = event.target;
    if (!wrap?.contains(form)) return;
    event.preventDefault();
    if (busy) return;
    const id = new URL(form.action).pathname.split('/')[2];
    void send(form.action, new URLSearchParams(new FormData(form)), {card: findCard(id), failure: 'The card was not moved'});
  });

  // Puts the fresh board in place of the one that the request set out to refresh, and keeps
  // every open form of the old one, with what was typed in it.
  function swap(current, fresh) {
    if (main.querySelector('[data-board]') !== current) return;
    const active = document.activeElement;
    const hadFocus = current.contains(active);
    const handle = active?.closest?.('[data-column-handle]')?.dataset.columnHandle;
    for (const control of current.querySelectorAll('[data-protect-open][open]')) {
      const owner = control.closest('[data-card], [data-column-menu], [data-add-column]');
      let selector = '[data-add-column]';
      if (owner?.matches('[data-card]')) selector = `[data-card="${CSS.escape(owner.dataset.card)}"]`;
      else if (owner?.matches('[data-column-menu]')) selector = `[data-column-menu="${CSS.escape(owner.dataset.columnMenu)}"]`;
      if (owner) fresh.querySelector(`${selector} [data-protect-open]`)?.replaceWith(control);
    }
    scrolled = {left: current.scrollLeft, top: current.scrollTop};
    current.replaceWith(fresh);
    main.dispatchEvent(new Event('noted:refreshed'));
    if (!hadFocus) return;
    const focus = handle === undefined ? (active.isConnected ? active : null)
      : fresh.querySelector(`[data-column-handle="${CSS.escape(handle)}"]`);
    focus?.focus({preventScroll: true});
  }

  // One POST that the server answers with the board it now draws: the redirect after a move
  // (with its toast) or the page of a refusal (with its message). The script takes the toast and
  // the board from that page, so it never writes the words or the Undo form itself, except as
  // `refusal` says.
  async function send(action, body, {card, failure, conflict}) {
    const current = main.querySelector('[data-board]');
    busy = true;
    card?.setAttribute('aria-busy', 'true');
    try {
      const response = await fetch(action, {method: 'POST', body});
      const page = new DOMParser().parseFromString(await response.text(), 'text/html');
      const note = page.querySelector('[data-move-message] [data-toast]');
      const fresh = page.querySelector('[data-board]');
      const words = refusal({status: response.status, ok: response.ok, board: !!fresh, note: note?.textContent.trim() ?? ''},
        {failure, conflict}, page.body.textContent.trim());
      if (words !== undefined) say(words);
      else if (note?.childNodes.length) show(note);
      if (response.ok && response.redirected && note?.childNodes.length) setAddress(response.url);
      if (fresh) swap(current, fresh);
      else void window.noted.refresh();
    } catch {
      say(`${failure} — reload to check the board`);
    } finally {
      card?.removeAttribute('aria-busy');
      busy = false;
      reconcileReceipt();
    }
  }
})();
