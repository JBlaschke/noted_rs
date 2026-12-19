(() => {
  const {holdsDraft} = window.noted;
  // Core does not send the review POST. Consume its acknowledgement on the
  // shared GET, even if another writer has advanced the item in the meantime.
  const appliedReviews = new WeakSet();
  const changedElsewhere = 'changed elsewhere — reload to see the current version';
  // 'same' or 'differs': the version of the last reconciled item against the one the page shows.
  let compared = null;
  // Reconcile the acknowledged item without touching filters or other items' drafts.
  function refreshItem(path, page, saved) {
    const main = document.querySelector('main');
    const selector = `[data-item="${CSS.escape(path.split('/').pop())}"]`;
    const article = main.querySelector(selector);
    if (!article) return;
    const fresh = page.querySelector(selector);
    // The article keeps the hash it was built from, also when a protected form keeps it in place.
    const shown = article.dataset.hash;
    compared = fresh && shown && fresh.dataset.hash === shown ? 'same' : 'differs';
    if (appliedReviews.delete(article)) {
      saved = true;
      // A queued refresh can outlive the call that requested it. Confirm after
      // core finishes this render and sets its ordinary live-change message.
      queueMicrotask(reportReviewedSave);
    }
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

  // The notice of a live refresh is shown in the page's toast. core.js keeps its own message
  // element for the text that it and this file compare, so it is hidden, not removed.
  // core.js says "changed elsewhere" on every refresh that kept a protected panel, also when
  // the item did not change; that text is shown only when the fresh page has another version.
  const notice = document.querySelector('[data-message]');
  if (notice && document.querySelector('main > [data-item]')) {
    notice.hidden = true;
    new MutationObserver(() => {
      const text = notice.textContent;
      const verdict = compared;
      compared = null;
      if (!text) return;
      if (text === changedElsewhere && verdict === 'same') return;
      // A refresh replaces everything inside main, the toast included: look it up each time.
      const toast = document.querySelector('[data-toast]');
      if (toast) toast.textContent = text;
    }).observe(notice, {childList: true, characterData: true, subtree: true});
  }

  // One pop-over of the side column is open at a time; the others keep what was typed.
  document.querySelector('[data-side]')?.addEventListener('toggle', ({target}) => {
    if (!target.open || !target.matches('[data-pop]')) return;
    for (const other of target.closest('[data-side]').querySelectorAll('[data-pop][open]')) {
      if (other !== target) other.open = false;
    }
  }, true);

  // The first refusal is installed by core.js. Its review form owns the version
  // to retry; the item below it still owns the versions of all its open forms.
  const main = document.querySelector('main');
  const reviewForm = '[data-comparison] form[data-unsaved]';

  async function responsePage(response) {
    return new DOMParser().parseFromString(await response.text(), 'text/html');
  }

  const refreshingSavedStage = 'stage saved — refreshing…';

  function reportReviewedSave() {
    const notice = document.querySelector('[data-message]');
    if (['', refreshingSavedStage, changedElsewhere].includes(notice.textContent)) {
      notice.textContent = 'stage saved — open forms kept their original versions';
    }
  }

  async function finishReview(panel, saved) {
    const item = saved && main.querySelector(':scope > [data-item]');
    if (item) appliedReviews.add(item);
    panel.remove();
    const notice = document.querySelector('[data-message]');
    notice.textContent = saved ? refreshingSavedStage : 'open forms kept their original versions';
    await window.noted.refresh();
    if (!saved) return;
    if (notice.textContent === 'could not refresh — reload to check the current version') {
      notice.textContent = 'stage saved — could not refresh the page';
    } else if (!item?.isConnected) reportReviewedSave();
  }

  main?.addEventListener('click', event => {
    const link = event.target.closest(`${reviewForm} a[href^="#stage-"]`);
    if (!link) return;
    event.preventDefault();
    const panel = link.closest('[data-comparison]');
    if (!panel.hasAttribute('aria-busy')) {
      void finishReview(panel, false);
    }
  });

  main?.addEventListener('submit', async event => {
    const form = event.target;
    if (!form.matches(reviewForm)) return;
    event.preventDefault();
    const panel = form.closest('[data-comparison]');
    const apply = form.querySelector('button');
    if (!apply || apply.disabled || panel.hasAttribute('aria-busy')) return;
    const notice = document.querySelector('[data-message]');
    panel.setAttribute('aria-busy', 'true');
    apply.disabled = true;
    notice.textContent = 'applying reviewed change…';
    let saved = false;
    try {
      const response = await fetch(form.action, {
        method: 'POST', body: new URLSearchParams(new FormData(form)), headers: {Accept: 'application/json'}
      });
      if (!response.redirected && [409, 422].includes(response.status)) {
        const next = (await responsePage(response)).querySelector('main');
        if (next?.querySelectorAll('form').length !== 1 ||
            next.querySelector('form[data-unsaved]')?.getAttribute('action') !== form.getAttribute('action')) throw Error();
        panel.replaceChildren(...next.childNodes);
        notice.textContent = response.status === 409 ? 'stage changed — compare versions below' : 'review the invalid stage change below';
        panel.focus();
        return;
      }

      if (!response.ok) throw Error();
      const path = new URL(form.action).pathname;
      const next = form.elements.namedItem('next');
      if (next) {
        if (!response.redirected || response.url !== new URL(next.value, location.href).href) throw Error();
        saved = true;
        // Shared refresh leaves a list with a draft alone. In that case the
        // redirect already supplied the acknowledged row; keep its filter connected.
        const list = main.querySelector('[data-live="items"]');
        if (list && holdsDraft(list)) refreshItem(path.replace(/\/advance$/, ''), await responsePage(response), true);
      } else {
        if (response.redirected) throw Error();
        const answer = await response.json();
        if (!answer.hash || answer.stage !== path.split('/').pop()) throw Error();
        saved = true;
      }
      await finishReview(panel, true);
    } catch {
      // The POST may have committed. Never repeat it or offer the same Apply again.
      notice.textContent = saved ? 'stage saved — could not refresh the page' : 'could not confirm the change — check the current version';
      panel.focus();
    } finally {
      panel.removeAttribute('aria-busy');
    }
  });
})();
