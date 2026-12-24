/* The parent tree (M11, D46): a gesture on a form that works without it. Find filters the rows
   that the page drew, the "Chosen" line follows the ticked radio, the chosen row is scrolled into
   view when the panel opens, and Cancel puts back the radio, the Find text and the folds. The
   markup is found by its `data-tree*` hooks only. */
(() => {
  'use strict';

  const SEGMENT = 28;
  const PATH = 4;
  const element = node => (node && node.nodeType === 1 ? node : node?.parentElement) || null;

  const rowSelector = 'li[data-tree-item]';
  // The nearest part of the page around `node` that holds `selector`: the Find field, the count
  // and the tree of one panel are found from one another without naming a wrapper.
  function near(node, selector) {
    for (let up = node.parentElement; up; up = up.parentElement) {
      const found = up.querySelector(selector);
      if (found) return found;
    }
    return null;
  }
  const searchOf = tree => near(tree, '[data-tree-search]');
  const countOf = tree => near(tree, '[data-tree-count]');
  const treeOf = node => near(node, '[data-tree]');
  const scopeOf = tree => tree.closest('form') || tree.parentElement;
  const rowsOf = tree => [...tree.querySelectorAll(rowSelector)];
  const radioOf = row => row.querySelector('input[type=radio]');
  const parentRow = row => row.parentElement?.closest(rowSelector) || null;

  // The title of a row is the `title` attribute of its text; "Top level" has none.
  const titleOf = row => row.querySelector('[title]')?.getAttribute('title') ?? 'Top level';
  const cut = (text, at) => {
    const letters = [...text];
    return letters.length > at ? letters.slice(0, at).join('') + '…' : text;
  };

  // The path of the ticked row: each ancestor cut at 28 characters, the last segment whole, and
  // no more than the last four segments ("…" first when ancestors are left out).
  function chosenText(tree) {
    const box = tree.querySelector('input[type=radio]:checked');
    if (!box) return 'Nothing chosen';
    if (box.value === '') return 'Top level';
    const row = box.closest(rowSelector);
    if (!row) return 'Nothing chosen';
    const titles = [titleOf(row)];
    for (let up = parentRow(row); up; up = parentRow(up)) titles.unshift(cut(titleOf(up), SEGMENT));
    return (titles.length > PATH ? ['…', ...titles.slice(-PATH)] : titles).join(' › ');
  }

  function showChosen(tree) {
    const text = chosenText(tree);
    for (const line of scopeOf(tree)?.querySelectorAll('[data-tree-chosen]') || []) {
      if (line.textContent !== text) line.textContent = text;
    }
  }

  // The trees whose Find field the script runs (the wider view's is a form of its own).
  const live = new WeakSet();
  const bound = new WeakSet();
  // The folds before a search began, which an empty search puts back.
  const before = new WeakMap();
  // What the panel held when it opened, for its Cancel.
  const opened = new WeakMap();
  // The sentence of a search without a match.
  const none = new WeakMap();

  const folds = tree => new Map([...tree.querySelectorAll('details')].map(fold => [fold, fold.open]));
  const unfold = saved => { for (const [fold, open] of saved) fold.open = open; };

  function sentence(tree, text) {
    let line = none.get(tree);
    if (!text) {
      line?.remove();
      none.delete(tree);
      return;
    }
    if (!line) {
      line = document.createElement('p');
      line.setAttribute('role', 'status');
      none.set(tree, line);
      tree.after(line);
    }
    if (line.textContent !== text) line.textContent = text;
  }

  function filter(tree) {
    const search = searchOf(tree);
    if (!search || !live.has(tree)) return;
    const needle = search.value.trim().toLowerCase();
    const rows = rowsOf(tree);
    const choices = rows.filter(row => radioOf(row)?.value);
    const count = countOf(tree);
    if (!needle) {
      for (const row of rows) row.hidden = false;
      for (const heading of tree.querySelectorAll('li:not([data-tree-item])')) heading.hidden = false;
      const saved = before.get(tree);
      if (saved) unfold(saved);
      before.delete(tree);
      if (count) count.textContent = `${choices.length} of ${choices.length}`;
      sentence(tree, '');
      return;
    }
    if (!before.has(tree)) before.set(tree, folds(tree));
    const matches = new Set(choices.filter(row => titleOf(row).toLowerCase().includes(needle)));
    const holds = new Set();
    const shown = new Set();
    for (const row of [...rows].reverse()) {
      const top = radioOf(row)?.value === '';
      if (top || matches.has(row) || holds.has(row)) {
        shown.add(row);
        const up = parentRow(row);
        if (up) holds.add(up);
      }
    }
    for (const row of rows) {
      row.hidden = !shown.has(row);
      if (holds.has(row)) {
        const fold = row.querySelector('details');
        if (fold) fold.open = true;
      }
    }
    for (const heading of tree.querySelectorAll('li:not([data-tree-item])')) {
      heading.hidden = ![...heading.querySelectorAll(rowSelector)].some(row => !row.hidden);
    }
    if (count) count.textContent = `${matches.size} of ${choices.length}`;
    sentence(tree, matches.size || !choices.length ? '' : 'No item has that in its title');
  }

  // The chosen row is brought into the box of the list, and the page around it stays where it is.
  function reveal(tree) {
    const box = tree.querySelector('input[type=radio]:checked');
    const row = box?.closest('label');
    if (!row || box.value === '') return;
    const area = tree.getBoundingClientRect();
    const at = row.getBoundingClientRect();
    if (at.top >= area.top && at.bottom <= area.bottom) return;
    tree.scrollTop += at.top - area.top - Math.max(0, (area.height - at.height) / 2);
  }

  function open(pop) {
    for (const tree of pop.querySelectorAll('[data-tree]')) {
      opened.set(tree, folds(tree));
      reveal(tree);
    }
  }

  function bind() {
    for (const tree of document.querySelectorAll('[data-tree]')) {
      if (bound.has(tree)) continue;
      bound.add(tree);
      const search = searchOf(tree);
      if (search?.hidden) {
        live.add(tree);
        search.hidden = false;
        const count = countOf(tree);
        if (count) count.hidden = false;
        filter(tree);
      }
      showChosen(tree);
    }
    for (const pop of document.querySelectorAll('[data-pop][open]')) {
      const tree = pop.querySelector('[data-tree]');
      if (tree && !opened.has(tree)) open(pop);
    }
  }

  // Looking through the rows posts nothing and is no draft: core.js never hears of it.
  document.addEventListener('input', event => {
    const target = element(event.target);
    if (!target?.matches('[data-tree-search]')) return;
    event.stopPropagation();
    const tree = treeOf(target);
    if (tree) filter(tree);
  }, true);

  document.addEventListener('change', event => {
    const target = element(event.target);
    if (target?.matches('[data-tree-search]')) { event.stopPropagation(); return; }
    if (!target?.matches('input[type=radio]')) return;
    const tree = target.closest('[data-tree]');
    if (tree) showChosen(tree);
  }, true);

  // In the capture phase: ui.js closes a pop-over on Esc unless the key is already handled.
  document.addEventListener('keydown', event => {
    const target = element(event.target);
    if (!target?.matches('[data-tree-search]')) return;
    const tree = treeOf(target);
    if (!tree) return;
    if (event.key === 'Enter' && live.has(tree)) {
      event.preventDefault();
    } else if (event.key === 'Escape' && target.value) {
      event.preventDefault();
      target.value = '';
      filter(tree);
    }
  }, true);

  document.addEventListener('toggle', event => {
    const pop = element(event.target);
    if (pop?.matches('[data-pop]') && pop.open) open(pop);
    else if (pop?.matches('[data-pop]')) for (const tree of pop.querySelectorAll('[data-tree]')) opened.delete(tree);
  }, true);

  // `ui.js` has put back the radio and the Find text by now; this puts back what it does not know.
  document.addEventListener('click', event => {
    if (!event.defaultPrevented) return;
    const link = element(event.target)?.closest('a[data-cancel]');
    const pop = link?.closest('[data-pop]');
    if (!pop) return;
    for (const tree of pop.querySelectorAll('[data-tree]')) {
      const saved = opened.get(tree);
      filter(tree);
      if (saved) unfold(saved);
      showChosen(tree);
      reveal(tree);
    }
  });

  document.addEventListener('reset', event => {
    const form = element(event.target);
    setTimeout(() => {
      for (const tree of form?.querySelectorAll('[data-tree]') || []) { filter(tree); showChosen(tree); }
    }, 0);
  });

  bind();
  document.querySelector('main')?.addEventListener('noted:refreshed', bind);
})();
