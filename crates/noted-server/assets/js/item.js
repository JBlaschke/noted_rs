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
      const tracker = article.querySelector('[data-tracker]');
      const nextTracker = fresh.querySelector('[data-tracker]');
      if (tracker && nextTracker) tracker.replaceChildren(...nextTracker.childNodes);
      for (const part of parts) {
        const old = article.querySelector(part);
        const replacement = fresh.querySelector(part);
        if (old && replacement && !holdsDraft(old)) old.replaceWith(replacement);
      }
      const rows = new Map();
      for (const row of [...article.querySelectorAll('[data-stage-row]')].reverse()) {
        // A damaged todo can have repeated ids. Consume each rendered row only once.
        const id = row.dataset.stageRow;
        if (!rows.has(id)) rows.set(id, []);
        rows.get(id).push(row);
      }
      let anchor = article.querySelector('[data-stages] > form');
      const entries = [...fresh.querySelectorAll('[data-stage-row]')].map(current =>
        [current, rows.get(current.dataset.stageRow)?.pop()]);
      for (const [current, row] of entries.reverse()) {
        if (!row) {
          anchor.before(current);
          anchor = current;
        } else {
          // Keep the entry's open state and never detach a protected form or its focus.
          const summary = row.querySelector('[data-stage-summary]');
          const controls = row.querySelector('[data-stage-controls]');
          const nextSummary = current.querySelector('[data-stage-summary]');
          const nextControls = current.querySelector('[data-stage-controls]');
          for (const child of [...row.children]) {
            if (child !== summary && child !== controls) child.remove();
          }
          for (const child of [...current.children]) {
            if (child !== nextSummary && child !== nextControls) controls.before(child);
          }
          if (!holdsDraft(summary)) summary.replaceWith(nextSummary);
          if (saved && !holdsDraft(controls)) controls.replaceWith(nextControls);
          if (!holdsDraft(row) && row.nextElementSibling !== anchor) anchor.before(row);
          anchor = row;
        }
      }
      for (const group of rows.values()) {
        for (const removed of group) if (!holdsDraft(removed)) removed.remove();
      }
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
