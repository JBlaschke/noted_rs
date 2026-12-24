/* The parent tree (M11, D46): a gesture on a form that works without it. Find filters the rows
   that the page drew, the "Chosen" line follows the ticked radio, the chosen row is scrolled into
   view when the panel opens, and Cancel puts back the radio, the Find text and the folds. The
   markup is found by its `data-tree*` hooks only. The elements around a row are not its ancestors
   in the tree (the markup stops nesting at a fixed depth), so the tree is followed by the
   `data-tree-parent` of each row, never by the elements around it. */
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
  const itemOf = row => row.getAttribute('data-tree-item');
  const parentId = row => row.getAttribute('data-tree-parent');
  const upFrom = (tree, row) => {
    const id = parentId(row);
    return id ? tree.querySelector(`li[data-tree-item="${CSS.escape(id)}"]`) : null;
  };

  // The title of a row is the `title` attribute of its text; "Top level" has none.
  const titleOf = row => row.querySelector('[title]')?.getAttribute('title') ?? 'Top level';
  const cut = (text, at) => {
    const letters = [...text];
    return letters.length > at ? letters.slice(0, at).join('') + '…' : text;
  };

  // The path of a row: no more than the last four segments ("…" first when ancestors are left
  // out, or when the row above is not among the rows that were drawn), the last one whole and
  // each ancestor cut at 28 characters (`whole`: none cut, for the `title` of the line).
  function pathOf(tree, row, whole) {
    const titles = [titleOf(row)];
    let up = row;
    let left = false;
    while (titles.length < PATH && parentId(up)) {
      up = upFrom(tree, up);
      if (!up) { left = true; break; }
      titles.unshift(whole ? titleOf(up) : cut(titleOf(up), SEGMENT));
    }
    if (up && titles.length === PATH && parentId(up)) left = true;
    return (left ? ['…', ...titles] : titles).join(' › ');
  }

  // Whether the line "Chosen" was hidden when the page was drawn: then the item is under the
  // chosen parent now, and the line shows only once another row is ticked.
  const same = new WeakMap();

  function showChosen(tree) {
    const box = tree.querySelector('input[type=radio]:checked');
    const row = box && box.value !== '' ? box.closest(rowSelector) : null;
    let own = 'Nothing chosen';
    let path = own;
    let whole = own;
    if (box && box.value === '') {
      own = path = whole = 'Top level';
    } else if (row) {
      own = titleOf(row);
      path = pathOf(tree, row, false);
      whole = pathOf(tree, row, true);
    }
    for (const line of scopeOf(tree)?.querySelectorAll('[data-tree-chosen]') || []) {
      const title = line.getAttribute('data-tree-chosen') === 'title';
      const text = title ? own : path;
      if (line.textContent !== text) line.textContent = text;
      if (line.getAttribute('title') !== whole) line.setAttribute('title', whole);
      const holder = title ? null : line.closest('p');
      if (!holder) continue;
      if (!same.has(holder)) same.set(holder, holder.hidden);
      holder.hidden = same.get(holder) && !!box?.defaultChecked;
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
    const saved = before.get(tree);
    const byId = new Map(rows.map(row => [itemOf(row), row]));
    const matches = new Set(choices.filter(row => titleOf(row).toLowerCase().includes(needle)));
    const holds = new Set();
    const shown = new Set();
    for (const row of [...rows].reverse()) {
      const top = radioOf(row)?.value === '';
      if (top || matches.has(row) || holds.has(row)) {
        shown.add(row);
        const up = byId.get(parentId(row) ?? '');
        if (up) holds.add(up);
      }
    }
    // A branch is open when it holds a match now or was open before the search: the folds that
    // an earlier, wider search opened close again.
    for (const row of rows) {
      row.hidden = !shown.has(row);
      const fold = row.querySelector('details');
      if (fold) fold.open = holds.has(row) || saved.get(fold) === true;
    }
    for (const heading of tree.querySelectorAll('li:not([data-tree-item])')) {
      heading.hidden = ![...heading.querySelectorAll(rowSelector)].some(row => !row.hidden);
    }
    if (count) count.textContent = `${matches.size} of ${choices.length}`;
    sentence(tree, matches.size || !choices.length ? '' : 'No item has that in its title');
  }

  // The chosen row is brought into the box of the list, and the page around it stays where it is.
  // The list starts at a row, so that none is cut in half at its top edge.
  function reveal(tree) {
    const box = tree.querySelector('input[type=radio]:checked');
    const row = box?.closest('label');
    if (!row || box.value === '') return;
    const area = tree.getBoundingClientRect();
    const at = row.getBoundingClientRect();
    const pad = parseFloat(getComputedStyle(tree).paddingTop) || 0;
    if (at.top >= area.top + pad && at.bottom <= area.bottom) return;
    const wanted = at.top - area.top - area.height / 3;
    const starts = [...tree.querySelectorAll('input[type=radio]')]
      .map(radio => radio.closest('label'))
      .filter(label => label && label.offsetParent)
      .map(label => label.getBoundingClientRect().top - area.top);
    const first = starts.find(top => top >= wanted) ?? at.top - area.top;
    tree.scrollTop += first - pad;
  }

  // The panel opens with its buttons in view: the page (or the side column) moves by the least that
  // shows the whole panel.
  function open(pop) {
    for (const tree of pop.querySelectorAll('[data-tree]')) {
      opened.set(tree, folds(tree));
      reveal(tree);
      (tree.closest('form') || tree).scrollIntoView({block: 'nearest', inline: 'nearest'});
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
