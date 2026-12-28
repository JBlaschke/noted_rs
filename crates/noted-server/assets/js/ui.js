(() => {
  'use strict';
  const TOAST_MS = 10000;
  const toasts = new WeakMap();

  const openPops = () => [...document.querySelectorAll('[data-pop][open]')];
  const elementOf = node => (node && node.nodeType === 1 ? node : node?.parentElement) || null;

  function closePop(pop, restoreFocus) {
    pop.open = false;
    if (restoreFocus) pop.querySelector(':scope > summary')?.focus();
  }

  // The server splits a labels field at a comma or any white space (`item_edit::tags`), as here.
  const SEPARATORS = /[\t\n\v\f\r ,\u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+/;
  const words = text => text.split(SEPARATORS).filter(Boolean);
  const sameWords = (a, b) => a.length === b.length && a.every((word, at) => word === b[at]);
  // The one routine of a tick (on) and an untick (off), also used to undo them.
  const setWord = (list, value, on) =>
    on ? (list.includes(value) ? list : [...list, value]) : list.filter(word => word !== value);

  // Per `Into` field since its pop-over opened: the last value the picker wrote into it, and
  // whether nothing else has changed the field in between.
  const wrote = new WeakMap();

  // What a pop-over held when it opened, for its Cancel.
  const opened = new WeakMap();

  function fieldOf(pick) {
    const name = pick.getAttribute('data-pick');
    const form = pick.closest('form');
    return (form && [...form.elements].find(el => el.name === name && !pick.contains(el))) || null;
  }

  // An `Into` picker has no name on its boxes: the field it fills is the truth, so the boxes
  // are set from the field's words each time the pop-over opens.
  function syncPick(pick) {
    const field = fieldOf(pick);
    if (field && field.tagName !== 'SELECT') {
      const list = words(field.value);
      const boxes = [...pick.querySelectorAll('[data-pick-list] input:not([name])')];
      const first = list.find(word => boxes.some(box => box.value === word));
      for (const box of boxes) box.checked = box.type === 'radio' ? box.value === first : list.includes(box.value);
    }
    refreshPick(pick);
  }

  function remember(pop) {
    const controls = [...pop.querySelectorAll('input, select, textarea')]
      .filter(el => el.type !== 'hidden' && el.type !== 'file')
      .map(el => [el, el.type === 'checkbox' || el.type === 'radio' ? el.checked
        : el.tagName === 'SELECT' ? [...el.options].map(option => option.selected) : el.value]);
    const fields = [...pop.querySelectorAll('[data-pick]')].map(fieldOf)
      .filter(field => field && !pop.contains(field)).map(field => [field, field.value]);
    opened.set(pop, {controls, fields});
    for (const [field, value] of fields) wrote.set(field, {last: value, clean: true});
  }

  function openPop(pop) {
    for (const pick of pop.querySelectorAll('[data-pick]')) syncPick(pick);
    remember(pop);
  }

  // A field that was edited after the picker wrote it keeps what was typed: only the words of the
  // boxes that differ from their state at open are undone, the others stay as they are.
  function undoWords(pop, field, was) {
    const before = words(field.value);
    const boxes = [...pop.querySelectorAll('[data-pick]')].filter(pick => fieldOf(pick) === field)
      .flatMap(pick => [...pick.querySelectorAll('[data-pick-list] input:not([name])')])
      .filter(box => was.has(box) && box.checked !== was.get(box));
    let list = before;
    for (const box of boxes) if (box.checked) list = setWord(list, box.value, false);
    for (const box of boxes) if (!box.checked) list = setWord(list, box.value, true);
    if (sameWords(list, before)) return;
    field.value = list.join(', ');
    field.dispatchEvent(new Event('input', {bubbles: true}));
  }

  // Puts back what the pop-over changed, and nothing else in the form around it.
  function restore(pop) {
    const saved = opened.get(pop);
    if (!saved) return;
    const was = new Map(saved.controls);
    for (const [field, value] of saved.fields) {
      if (field.value === value) continue;
      const mark = wrote.get(field);
      if (field.tagName !== 'SELECT' && !(mark && mark.clean && field.value === mark.last)) {
        undoWords(pop, field, was);
        continue;
      }
      field.value = value;
      field.dispatchEvent(new Event(field.tagName === 'SELECT' ? 'change' : 'input', {bubbles: true}));
    }
    for (const [el, state] of saved.controls) {
      if (typeof state === 'boolean') el.checked = state;
      else if (Array.isArray(state)) state.forEach((selected, at) => { el.options[at].selected = selected; });
      else el.value = state;
    }
    for (const pick of pop.querySelectorAll('[data-pick]')) refreshPick(pick);
  }

  document.addEventListener('toggle', event => {
    const pop = event.target;
    if (!(pop instanceof HTMLElement) || !pop.matches('[data-pop]')) return;
    if (!pop.open) { opened.delete(pop); return; }
    for (const other of openPops()) {
      if (other !== pop && !other.contains(pop) && !pop.contains(other)) closePop(other, false);
    }
    openPop(pop);
  }, true);

  document.addEventListener('pointerdown', event => {
    for (const pop of openPops()) if (!pop.contains(event.target)) closePop(pop, false);
  });

  document.addEventListener('click', event => {
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    const link = elementOf(event.target)?.closest('a[data-cancel]');
    const pop = link?.closest('[data-pop]');
    if (!pop) return;
    const form = link.closest('form');
    const own = !!form && pop.contains(form);
    // A pop-over inside a larger form is not the form's Cancel. When a script clicks the first
    // `[data-cancel]` of the form (the editor's `:q`), the click goes on to the form's own.
    if (!event.isTrusted && form && !own) {
      const leave = [...form.querySelectorAll('a[data-cancel]')].find(other => !other.closest('[data-pop]'));
      if (leave) { event.preventDefault(); leave.click(); return; }
    }
    // The link of a pop-over with its own form reloads the page, which is the whole undo
    // unless another form of the page holds typed text that a reload would lose.
    if (own && !draftElsewhere(pop)) return;
    event.preventDefault();
    if (own) form.reset();
    else restore(pop);
    for (const pick of pop.querySelectorAll('[data-pick]')) refreshPick(pick);
    closePop(pop, true);
  });

  function draftElsewhere(pop) {
    const holds = window.noted?.holdsDraft;
    const main = document.querySelector('main');
    if (!holds || !main) return false;
    return [...main.querySelectorAll('form, [data-draft]')].some(node => !pop.contains(node) && holds(node));
  }

  function refreshPick(pick) {
    const search = pick.querySelector('[data-pick-search]');
    const needle = (search ? search.value : '').trim().toLocaleLowerCase();
    const labels = [...pick.querySelectorAll('[data-pick-list] > label')];
    let shown = 0;
    for (const label of labels) {
      const box = label.querySelector('input');
      const match = !needle || label.textContent.toLocaleLowerCase().includes(needle);
      label.hidden = !(match || (box && box.checked));
      if (!label.hidden) shown += 1;
    }
    const count = pick.querySelector('[data-pick-count]');
    if (count) count.textContent = `${shown} of ${labels.length}`;
  }

  // Adds or removes the value of the box that changed; every other word stays as it was typed.
  function commitPick(pick, changed) {
    const field = fieldOf(pick);
    if (!field) return;
    const boxes = [...pick.querySelectorAll('[data-pick-list] input')];
    if (field.tagName === 'SELECT') {
      const ticked = boxes.filter(box => box.checked).map(box => box.value);
      field.value = ticked.length ? ticked[0] : '';
      field.dispatchEvent(new Event('change', {bubbles: true}));
      return;
    }
    const mark = wrote.get(field);
    if (mark && field.value !== mark.last) mark.clean = false;
    const before = words(field.value);
    let list = before;
    if (changed.type === 'radio') {
      const offered = new Set(boxes.map(box => box.value));
      list = list.filter(word => !offered.has(word));
    }
    list = setWord(list, changed.value, changed.checked);
    if (sameWords(list, before)) return;
    field.value = list.join(', ');
    if (mark) mark.last = field.value;
    field.dispatchEvent(new Event('input', {bubbles: true}));
  }

  // Looking through a list posts nothing and is not a draft: core.js never hears of it.
  document.addEventListener('input', event => {
    const target = elementOf(event.target);
    if (!target || !target.matches('[data-pick-search]')) return;
    event.stopPropagation();
    const pick = target.closest('[data-pick]');
    if (pick) refreshPick(pick);
  }, true);

  document.addEventListener('change', event => {
    if (elementOf(event.target)?.matches('[data-pick-search]')) event.stopPropagation();
  }, true);

  document.addEventListener('change', event => {
    const box = elementOf(event.target);
    const pick = box?.closest('[data-pick]');
    if (!pick || !box.matches('input[type=checkbox], input[type=radio]')) return;
    if (box.hasAttribute('name')) return;
    if (box.type === 'radio') {
      for (const other of pick.querySelectorAll('[data-pick-list] input[type=radio]')) {
        if (other !== box) other.checked = false;
      }
    }
    commitPick(pick, box);
  });

  document.addEventListener('keydown', event => {
    const target = elementOf(event.target);
    const pick = target?.closest('[data-pick]');
    if (!pick) return;
    if (event.key === 'Enter' && target.matches('[data-pick-search]')) { event.preventDefault(); return; }
    if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return;
    const stops = [
      pick.querySelector('[data-pick-search]'),
      ...[...pick.querySelectorAll('[data-pick-list] > label')].filter(label => !label.hidden)
        .map(label => label.querySelector('input')),
    ].filter(stop => stop && !stop.hidden);
    const at = stops.indexOf(target);
    if (at < 0) return;
    event.preventDefault();
    const next = Math.min(stops.length - 1, Math.max(0, at + (event.key === 'ArrowDown' ? 1 : -1)));
    stops[next].focus();
  });

  function arm(toast, state, ms) {
    clearTimeout(state.timer);
    state.left = ms;
    state.since = Date.now();
    state.timer = setTimeout(() => closeToast(toast, false), ms);
  }

  function closeToast(toast, restoreFocus) {
    const state = toasts.get(toast);
    if (state) {
      clearTimeout(state.timer);
      toasts.delete(toast);
    }
    const hadFocus = toast.contains(document.activeElement);
    toast.replaceChildren();
    watcher.takeRecords();
    if (restoreFocus && hadFocus && state?.before?.isConnected) state.before.focus();
  }

  function holdToast(toast, held) {
    const state = toasts.get(toast);
    if (!state) return;
    const was = state.hover || state.focus;
    Object.assign(state, held);
    const now = state.hover || state.focus;
    if (now && !was) {
      clearTimeout(state.timer);
      state.left = Math.max(0, state.left - (Date.now() - state.since));
    } else if (!now && was) {
      arm(toast, state, state.left);
    }
  }

  function syncToast(toast) {
    let state = toasts.get(toast);
    const text = [...toast.childNodes].filter(node => !state || node !== state.close);
    if (!text.length) {
      if (state) {
        clearTimeout(state.timer);
        toasts.delete(toast);
        state.close.remove();
        watcher.takeRecords();
      }
      return;
    }
    if (!state) {
      const close = document.createElement('button');
      close.type = 'button';
      close.setAttribute('aria-label', 'Dismiss');
      close.textContent = '\u2715';
      state = {timer: 0, left: TOAST_MS, since: 0, hover: false, focus: false, close, before: null};
      toasts.set(toast, state);
      toast.setAttribute('data-toast', 'timed');
      toast.append(close);
      watcher.takeRecords();
    } else if (!toast.contains(state.close)) {
      toast.append(state.close);
      watcher.takeRecords();
    }
    state.hover = toast.matches(':hover');
    state.focus = toast.matches(':focus-within');
    if (state.hover || state.focus) {
      clearTimeout(state.timer);
      state.left = TOAST_MS;
      state.since = Date.now();
    } else {
      arm(toast, state, TOAST_MS);
    }
  }

  const watcher = new MutationObserver(records => {
    const changed = new Set();
    for (const record of records) {
      const toast = elementOf(record.target)?.closest('[data-toast]');
      if (toast) changed.add(toast);
    }
    for (const toast of changed) syncToast(toast);
  });

  document.addEventListener('pointerover', event => {
    const toast = elementOf(event.target)?.closest('[data-toast]');
    if (toast && !toast.contains(event.relatedTarget)) holdToast(toast, {hover: true});
  });
  document.addEventListener('pointerout', event => {
    const toast = elementOf(event.target)?.closest('[data-toast]');
    if (toast && !toast.contains(event.relatedTarget)) holdToast(toast, {hover: false});
  });
  document.addEventListener('focusin', event => {
    const toast = elementOf(event.target)?.closest('[data-toast]');
    if (!toast) return;
    const state = toasts.get(toast);
    if (state && !toast.contains(event.relatedTarget)) state.before = event.relatedTarget;
    holdToast(toast, {focus: true});
  });
  document.addEventListener('focusout', event => {
    const toast = elementOf(event.target)?.closest('[data-toast]');
    if (toast && !toast.contains(event.relatedTarget)) holdToast(toast, {focus: false});
  });
  document.addEventListener('click', event => {
    const button = elementOf(event.target)?.closest('[data-toast] button');
    const toast = button?.closest('[data-toast]');
    if (toast && toasts.get(toast)?.close === button) closeToast(toast, true);
  });

  document.addEventListener('keydown', event => {
    if (event.key !== 'Escape' || event.defaultPrevented) return;
    const toast = elementOf(document.activeElement)?.closest('[data-toast]');
    if (toast && toast.childNodes.length) {
      event.preventDefault();
      closeToast(toast, true);
      return;
    }
    const open = openPops();
    if (!open.length) return;
    event.preventDefault();
    closePop(open.find(pop => pop.contains(document.activeElement)) || open[open.length - 1], true);
  });

  // The Copy button of a repository card (`data-copy`, value `noted` or `git`) is only a gesture
  // over text that the card already shows: the command is the `[data-clone]` of the same value
  // inside the card (`[data-repo]`), and without this script it is selectable text and the button
  // is not drawn. `navigator.clipboard.writeText` is used where the page may use it (https or
  // localhost). Where it is missing or refused (plain http on a LAN is not a secure context), the
  // command is selected and the browser's own copy command is tried on that selection; when that
  // is refused as well, the command stays selected and the toast says so.
  function say(text) {
    const toast = document.querySelector('[data-toast]');
    if (toast) toast.textContent = text;
  }

  function selectedCopy(code) {
    const selection = window.getSelection();
    if (!selection) return false;
    selection.selectAllChildren(code);
    try { return document.execCommand('copy'); } catch (_) { return false; }
  }

  document.addEventListener('click', event => {
    if (event.button !== 0) return;
    const button = elementOf(event.target)?.closest('button[data-copy]');
    const card = button?.closest('[data-repo]');
    if (!button || !card) return;
    const which = button.getAttribute('data-copy');
    const code = [...card.querySelectorAll('[data-clone]')]
      .find(found => found.getAttribute('data-clone') === which);
    if (!code) return;
    const text = code.textContent;
    const fallback = () => {
      say(selectedCopy(code)
        ? 'Copied the command'
        : 'Copy was refused; the command is selected, press Ctrl+C or Cmd+C');
    };
    if (!navigator.clipboard || !navigator.clipboard.writeText) { fallback(); return; }
    navigator.clipboard.writeText(text).then(() => say('Copied the command'), fallback);
  });

  function enhance() {
    for (const copy of document.querySelectorAll('button[data-copy]')) copy.hidden = false;
    for (const pick of document.querySelectorAll('[data-pick]')) {
      const search = pick.querySelector('[data-pick-search]');
      if (search) search.hidden = false;
      if (!pick.querySelector('[data-pick-list] input[name]')) pick.hidden = false;
      refreshPick(pick);
    }
    for (const pop of openPops()) if (!opened.has(pop)) openPop(pop);
    for (const toast of document.querySelectorAll('[data-toast]')) {
      watcher.observe(toast, {childList: true, subtree: true, characterData: true});
      if (toast.childNodes.length && !toasts.has(toast)) syncToast(toast);
    }
  }

  enhance();
  document.querySelector('main')?.addEventListener('noted:refreshed', enhance);
})();
