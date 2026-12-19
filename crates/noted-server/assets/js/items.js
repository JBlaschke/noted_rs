// The Items page: `/` focuses the search, the filter form applies itself, and at 1280 px and
// more a click on a row shows its preview. Every action stays a link or a form without this file.
(() => {
  const form = document.querySelector('[data-filter]');
  const pane = document.querySelector('[data-peek]');
  if (!form && !pane) return;

  const wide = window.matchMedia('(min-width: 1280px)');
  const KEY = 'noted-items-focus';
  let timer = 0;

  if (form) {
    const search = form.querySelector('input[type=search][name=q]');

    document.addEventListener('keydown', event => {
      if (event.key !== '/' || event.ctrlKey || event.metaKey || event.altKey || event.defaultPrevented) return;
      if (event.target.closest?.('input, textarea, select, [contenteditable]')) return;
      if (!search) return;
      event.preventDefault();
      search.focus();
      search.select();
    });

    const apply = () => {
      timer = 0;
      const active = document.activeElement;
      if (active && form.contains(active) && active.name) {
        try {
          sessionStorage.setItem(KEY, JSON.stringify({
            name: active.name,
            start: active.selectionStart ?? null,
            end: active.selectionEnd ?? null,
          }));
        } catch { /* Storage is optional. */ }
      }
      form.requestSubmit();
    };
    const later = ({target}) => {
      if (!target.name || target.matches('[data-pick-search]')) return;
      clearTimeout(timer);
      timer = setTimeout(apply, 250);
    };
    form.addEventListener('input', later);
    form.addEventListener('change', later);
    form.addEventListener('submit', () => clearTimeout(timer));

    try {
      const kept = JSON.parse(sessionStorage.getItem(KEY) || 'null');
      sessionStorage.removeItem(KEY);
      const control = kept && [...form.elements].find(el => el.name === kept.name && el.type !== 'hidden');
      if (control) {
        control.focus({preventScroll: true});
        if (kept.start !== null && control.setSelectionRange) {
          try { control.setSelectionRange(kept.start, kept.end); } catch { /* Not a text control. */ }
        }
      }
    } catch { /* Storage is optional. */ }
  }

  if (!pane) return;

  const skip = 'a[href], button, input, select, textarea, label, form, details > :not(summary), [data-pop]';
  let shown = null;
  let asked = 0;

  function mark() {
    for (const row of document.querySelectorAll('[data-items] [data-item]')) {
      if (row.dataset.item === shown) row.setAttribute('aria-current', 'true');
      else row.removeAttribute('aria-current');
    }
  }
  function remember(id) {
    const url = new URL(location.href);
    if (id) url.searchParams.set('open', id);
    else url.searchParams.delete('open');
    history.replaceState(history.state, '', url);
  }
  function close() {
    asked += 1;
    shown = null;
    pane.hidden = true;
    pane.replaceChildren();
    mark();
    remember(null);
  }
  async function open(id) {
    const mine = ++asked;
    try {
      const response = await fetch(`/items/${encodeURIComponent(id)}/peek`, {cache: 'no-store'});
      const page = new DOMParser().parseFromString(await response.text(), 'text/html');
      if (mine !== asked || !wide.matches) return;
      shown = id;
      pane.replaceChildren(...page.body.childNodes);
      pane.hidden = false;
      mark();
      remember(response.ok ? id : null);
    } catch { /* The row's own link still opens the item. */ }
  }

  document.addEventListener('click', event => {
    if (!wide.matches || event.defaultPrevented || event.button !== 0) return;
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    const row = event.target.closest?.('[data-items] [data-item]');
    if (!row || event.target.closest(skip)) return;
    const fold = row.closest('summary');
    if (fold && event.clientX - fold.getBoundingClientRect().left < 24) return;
    if (fold) event.preventDefault();
    if (shown === row.dataset.item) close();
    else void open(row.dataset.item);
  });
  document.addEventListener('keydown', event => {
    if (event.key === 'Escape' && shown && !pane.hidden && !event.defaultPrevented &&
        !event.target.closest?.('input, textarea, select')) close();
  });
  wide.addEventListener('change', () => { if (!wide.matches && shown) close(); });
  document.querySelector('main')?.addEventListener('noted:refreshed', mark);

  const wanted = new URL(location.href).searchParams.get('open');
  if (wanted && wide.matches) void open(wanted);
})();
