(() => {
  const {holdsDraft} = window.noted;
  // Reconcile the acknowledged item without touching filters or other items' drafts.
  function refreshItem(path, page, saved) {
    const main = document.querySelector('main');
    const selector = `[data-item="${CSS.escape(path.split('/').pop())}"]`;
    const article = main.querySelector(selector);
    if (!article) return;
    const fresh = page.querySelector(selector);
    if (!holdsDraft(article)) {
      if (fresh) article.replaceWith(fresh);
      else article.remove();
    } else if (fresh) {
      // Keep protected forms connected, including their selection and observed hash.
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
        if (replacement && !holdsDraft(control)) control.replaceWith(replacement);
      }
    }
  }

  window.noted.reconcile.item = refreshItem;
})();
