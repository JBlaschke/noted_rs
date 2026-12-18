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

  document.addEventListener('toggle', event => {
    const pop = event.target;
    if (!(pop instanceof HTMLElement) || !pop.matches('[data-pop]') || !pop.open) return;
    for (const other of openPops()) {
      if (other !== pop && !other.contains(pop) && !pop.contains(other)) closePop(other, false);
    }
  }, true);

  document.addEventListener('pointerdown', event => {
    for (const pop of openPops()) if (!pop.contains(event.target)) closePop(pop, false);
  });

  document.addEventListener('click', event => {
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    const link = elementOf(event.target)?.closest('a[data-cancel]');
    const pop = link?.closest('[data-pop]');
    if (!pop) return;
    event.preventDefault();
    link.closest('form')?.reset();
    for (const pick of pop.querySelectorAll('[data-pick]')) refreshPick(pick);
    closePop(pop, true);
  });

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

  function commitPick(pick) {
    const name = pick.getAttribute('data-pick');
    const form = pick.closest('form');
    const field = form && [...form.elements].find(el => el.name === name && !pick.contains(el));
    if (!field) return;
    const boxes = [...pick.querySelectorAll('[data-pick-list] input')];
    const ticked = boxes.filter(box => box.checked).map(box => box.value);
    if (field.tagName === 'SELECT') {
      field.value = ticked.length ? ticked[0] : '';
      field.dispatchEvent(new Event('change', {bubbles: true}));
      return;
    }
    const offered = new Set(boxes.map(box => box.value));
    const kept = field.value.split(',').map(word => word.trim())
      .filter(word => word && (!offered.has(word) || ticked.includes(word)));
    for (const value of ticked) if (!kept.includes(value)) kept.push(value);
    field.value = kept.join(', ');
    field.dispatchEvent(new Event('input', {bubbles: true}));
  }

  document.addEventListener('input', event => {
    const target = elementOf(event.target);
    if (!target || !target.matches('[data-pick-search]')) return;
    const pick = target.closest('[data-pick]');
    if (pick) refreshPick(pick);
  });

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
    commitPick(pick);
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

  function enhance() {
    for (const pick of document.querySelectorAll('[data-pick]')) {
      const search = pick.querySelector('[data-pick-search]');
      if (search) search.hidden = false;
      if (!pick.querySelector('[data-pick-list] input[name]')) pick.hidden = false;
      refreshPick(pick);
    }
    for (const toast of document.querySelectorAll('[data-toast]')) {
      watcher.observe(toast, {childList: true, subtree: true, characterData: true});
      if (toast.childNodes.length && !toasts.has(toast)) syncToast(toast);
    }
  }

  enhance();
  document.querySelector('main')?.addEventListener('noted:refreshed', enhance);
})();
