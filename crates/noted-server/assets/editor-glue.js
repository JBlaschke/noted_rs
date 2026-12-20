(() => {
  const fine = matchMedia('(pointer: fine)').matches;
  const wide = matchMedia('(min-width: 900px)');
  const drawerRange = matchMedia('(min-width: 900px) and (max-width: 1279.98px)');
  let bundle;

  function loadEditor() {
    return bundle ??= new Promise((resolve, reject) => {
      const script = document.createElement('script');
      script.src = '/static/editor.js';
      script.onload = () => resolve(window.NotedEditor);
      script.onerror = reject;
      document.head.append(script);
    });
  }

  function preference(key, fallback) {
    try {
      const value = localStorage.getItem('noted.editor.' + key);
      if (value === 'on' || value === 'off') return value === 'on';
    } catch { /* Private browsing can disable storage. */ }
    return fallback;
  }
  function remember(key, on) {
    try { localStorage.setItem('noted.editor.' + key, on ? 'on' : 'off'); } catch {}
    return on;
  }

  function changed(field) {
    if (field instanceof HTMLSelectElement) {
      const options = Array.from(field.options);
      if (field.multiple) return options.some(o => o.selected !== o.defaultSelected);
      const original = options.findLastIndex(o => o.defaultSelected);
      return field.selectedIndex !== (original >= 0 ? original : field.size > 1 ? -1 :
        options.findIndex(o => !o.matches(':disabled')));
    }
    if (field.type === 'checkbox' || field.type === 'radio') return field.checked !== field.defaultChecked;
    return (field instanceof HTMLTextAreaElement || field instanceof HTMLInputElement) &&
      field.value !== field.defaultValue;
  }
  // A control without a name posts nothing and is no draft: the picker's boxes and its search.
  function dirty(form) {
    return form.hasAttribute('data-unsaved') || Array.from(form.elements).some(el => el.name && changed(el));
  }

  function group(label) {
    const el = document.createElement('div');
    el.setAttribute('role', 'group');
    el.setAttribute('aria-label', label);
    return el;
  }
  function button(parent, label, click) {
    const el = document.createElement('button');
    el.type = 'button';
    el.textContent = label;
    el.onclick = click;
    parent.append(el);
    return el;
  }
  function pressed(button, value) { button.setAttribute('aria-pressed', String(value)); }

  // The page's own box for the switches (the editor page's bar), when it has one and it is free;
  // else the switches stand before the field. The "unsaved" mark is the slot's left neighbour.
  function settings(form, label) {
    const slot = Array.from(form.querySelectorAll('[role=group]'))
      .find(el => el.getAttribute('aria-label') === 'Editor settings' && !el.childElementCount);
    if (slot) return {controls: slot, mark: slot.previousElementSibling?.matches('[role=status]') ? slot.previousElementSibling : null, bar: slot.parentElement};
    const controls = group('Editor settings');
    label.before(controls);
    return {controls, mark: null, bar: null};
  }

  function previewField(text, label, controls, bar) {
    const field = label.parentElement;
    const region = field.querySelector('[data-editor-preview]');
    const pane = region.parentElement;
    let on = preference('preview', true);
    let reading = false;
    let writeScroller = text;
    let writeFraction = 0;
    let timer, request;
    const toggle = button(controls, 'Preview', () => {
      on = remember('preview', !on);
      reading = false;
      display();
      schedule();
    });
    const tabs = group('Editor pane');
    label.before(tabs);
    const write = button(tabs, 'Write', () => { reading = false; display(); });
    const read = button(tabs, 'Read', () => { reading = true; display(); });
    const status = document.createElement('small');
    status.setAttribute('role', 'status');
    pane.append(status);

    function display() {
      tabs.hidden = !on || wide.matches;
      if (!tabs.hidden && reading) rememberPosition(); // Before hiding Write.
      label.hidden = !tabs.hidden && reading;
      region.hidden = pane.hidden = !on || (!tabs.hidden && !reading);
      alignPreview();
      pressed(toggle, on);
      pressed(write, !reading);
      pressed(read, reading);
      bar?.dispatchEvent(new Event('editor-layout'));
    }
    function schedule() {
      clearTimeout(timer);
      request?.abort();
      if (!on) { status.textContent = ''; return; }
      timer = setTimeout(update, 250);
    }
    async function update() {
      const controller = request = new AbortController();
      const fields = text.form.elements;
      const body = new URLSearchParams({csrf: fields.namedItem('csrf').value, body: text.value});
      if (['escaped_body', 'escaped_text'].some(key => fields.namedItem(key)?.value === 'true')) {
        body.set('escaped_body', 'true');
      }
      try {
        const response = await fetch(text.dataset.preview, {method: 'POST', body, redirect: 'error', signal: controller.signal});
        if (!response.ok) throw Error();
        const html = await response.text();
        if (controller.signal.aborted) return;
        region.innerHTML = html;
        alignPreview();
        status.textContent = '';
      } catch {
        if (!controller.signal.aborted) status.textContent = 'Preview not updated';
      }
    }
    function rememberPosition() {
      if (label.hidden || !writeScroller?.clientHeight) return;
      const range = writeScroller.scrollHeight - writeScroller.clientHeight;
      writeFraction = range > 0 ? writeScroller.scrollTop / range : 0;
    }
    function alignPreview() {
      if (region.hidden) return;
      rememberPosition();
      region.scrollTop = writeFraction * (region.scrollHeight - region.clientHeight);
    }
    function follow({target}) {
      if (!target.clientHeight) return;
      writeScroller = target;
      alignPreview();
    }
    text.addEventListener('scroll', follow);
    text.addEventListener('input', schedule);
    wide.addEventListener('change', display);
    display();
    if (on) void update();
    return {
      shown: () => on,
      track(root) {
        // A new rich editor starts at the top until its scroller reports a position.
        writeScroller = root ? null : text;
        if (!label.hidden) writeFraction = 0;
        root?.addEventListener('scroll', follow, true);
      },
    };
  }

  // The details column becomes a drawer between 900 and 1279 px, while the preview takes its place.
  function drawer(form, controls, preview) {
    const column = form.querySelector('[role=group][aria-label=Details]');
    if (!column || !column.id) return;
    const open = document.createElement('button');
    open.type = 'button';
    open.textContent = 'Details';
    open.setAttribute('aria-controls', column.id);
    open.onclick = () => show(open.getAttribute('aria-expanded') !== 'true');
    controls.after(open);
    function show(on) {
      open.setAttribute('aria-expanded', String(on));
      if (!on && column.contains(document.activeElement)) open.focus();
    }
    function layout() {
      open.hidden = !(drawerRange.matches && preview.shown());
      if (open.hidden) show(false);
    }
    drawerRange.addEventListener('change', layout);
    controls.parentElement.addEventListener('editor-layout', layout);
    column.addEventListener('keydown', event => {
      if (event.key === 'Escape' && open.getAttribute('aria-expanded') === 'true' && !column.querySelector('[data-pop][open]')) {
        event.preventDefault();
        show(false);
      }
    });
    show(false);
    layout();
  }

  // The server splits the labels field at a comma or at any white space (`item_edit::tags`).
  const SEPARATORS = /[\t\n\v\f\r ,\u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+/;

  // With a script the summary of a picker's pop-over shows the value of the field that the picker
  // fills, and the field itself is not shown: the labels as the pills of the picker's rows, the
  // parent as the title of its row (without the indent, which is `aria-hidden`). The field stays
  // in the form and is still the only thing posted; the summary follows every change of it, the
  // picker's ticks and its Cancel alike.
  function summarize(pick) {
    const form = pick.closest('form');
    const summary = pick.closest('[data-pop]')?.querySelector('summary');
    const field = form && Array.from(form.elements).find(el => el.name === pick.getAttribute('data-pick') && !pick.contains(el));
    if (!summary || !field) return;
    const rows = Array.from(pick.querySelectorAll('[data-pick-list] > label'));
    const decoration = node => node instanceof Element && node.hasAttribute('aria-hidden');
    function choice(value) {
      const row = rows.find(label => label.querySelector('input')?.value === value);
      const shown = Array.from(row?.querySelector('span')?.childNodes ?? []).filter(node => !decoration(node));
      if (shown.length) return shown.map(node => node.cloneNode(true));
      const plain = document.createElement('span');
      plain.textContent = value;
      return [plain];
    }
    let drawn = [];
    function show() {
      const values = field instanceof HTMLSelectElement ? [field.value] : Array.from(new Set(field.value.split(SEPARATORS).filter(Boolean)));
      const nodes = values.flatMap((value, at) => at ? [document.createTextNode(' '), ...choice(value)] : choice(value));
      if (!nodes.length) nodes.push(document.createTextNode('None'));
      for (const node of drawn) node.remove();
      drawn = nodes;
      summary.prepend(...nodes);
    }
    field.hidden = true;
    field.addEventListener('input', show);
    field.addEventListener('change', show);
    form.addEventListener('reset', () => setTimeout(show, 0));
    show();
  }

  // Native fields of the page that only a script can serve: the picker's pencil, and the kind's
  // update button (the choice of kind submits itself).
  function reveal(form) {
    for (const pick of form.querySelectorAll('[data-pick]')) {
      const wrapper = pick.closest('[data-pop]')?.parentElement;
      if (wrapper && wrapper !== form && wrapper.hidden) {
        wrapper.hidden = false;
        summarize(pick);
      }
    }
    const kinds = Array.from(form.elements).filter(el => el.name === 'kind' && el.type === 'radio');
    const update = form.querySelector('button[name=intent][value=configure]');
    if (update && kinds.length) {
      update.hidden = true;
      for (const radio of kinds) radio.addEventListener('change', () => form.requestSubmit(update));
    }
    const preview = form.querySelector('button[name=intent][value=preview]');
    if (preview && form.querySelector('[data-editor-preview]')) preview.hidden = true;
  }

  function enhance(text) {
    const form = text.form;
    const label = text.closest('label');
    const {controls, mark, bar} = settings(form, label);
    let rich = preference('rich', fine);
    let vim = preference('vim', fine);
    let mount;
    let generation = 0;
    const editor = button(controls, 'Editor', () => {
      rich = remember('rich', !rich);
      void configure(true);
    });
    const keys = button(controls, 'Vim', () => {
      vim = remember('vim', !vim);
      mount?.setVim(vim);
      pressed(keys, vim);
    });
    const trackEditor = text.hasAttribute('data-preview') ? previewField(text, label, controls, bar) : null;
    if (bar) {
      reveal(form);
      if (trackEditor) drawer(form, controls, trackEditor);
      if (mark) {
        const refresh = () => { mark.hidden = !dirty(form); };
        form.addEventListener('input', refresh);
        form.addEventListener('change', refresh);
        form.addEventListener('reset', () => setTimeout(refresh, 0));
        refresh();
      }
    }
    function onSave() {
      // The form's primary submitter precedes its optional preview/configure actions.
      const save = Array.from(form.elements).find(el => el.type === 'submit');
      if (save && !save.matches(':disabled')) form.requestSubmit(save);
    }
    function onQuit(force) {
      if (!force && dirty(form)) return false;
      const leave = Array.from(form.querySelectorAll('[data-cancel]')).find(el => !el.closest('[data-pop]'));
      leave?.click();
    }
    text.addEventListener('keydown', event => {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 's') {
        event.preventDefault();
        onSave();
      }
    });
    // The editor's own changes reach the textarea as untrusted events; only the user's are trusted.
    // Text edited before this script could listen to the textarea is seen as its value having moved.
    let typed = document.activeElement === text && text.value !== text.defaultValue;
    text.addEventListener('input', event => { if (event.isTrusted) typed = true; });
    // On a page that has the editor frame (its bar holds the switches) the editor fills its pane
    // from 900 px: the bundle caps its box at 70vh and draws a border and a padding of its own,
    // which the pane already has. Elsewhere (the workflow form) there is no pane to fill, and the
    // bundle's own box stays: at least the textarea's rows, growing with the text up to 70vh.
    let fill = null;
    if (bar) {
      fill = new CSSStyleSheet();
      fill.replaceSync('@media (min-width: 900px) { .cm-editor { height: 100%; max-height: none; min-height: 0;' +
        ' border: 0; border-radius: 0 } .cm-editor .cm-scroller .cm-content { padding: 16px 0 }' +
        ' .cm-editor .cm-scroller .cm-line { padding: 0 16px } }');
    }
    async function configure(fromSwitch) {
      const current = ++generation;
      if (fromSwitch) typed = false;
      pressed(editor, rich);
      pressed(keys, vim);
      keys.hidden = !rich;
      if (!rich) {
        mount?.destroy();
        mount = null;
        trackEditor?.track(null);
        return;
      }
      try {
        const api = await loadEditor();
        if (current !== generation || !text.isConnected) return;
        const inText = document.activeElement === text;
        const focus = inText || (fromSwitch && document.activeElement === editor);
        // Keys typed after the mount continue the text typed before it, not Vim commands.
        mount = api.mount(text, {vim, insert: inText && typed, onSave, onQuit});
        const root = text.nextElementSibling.shadowRoot;
        if (root && fill) root.adoptedStyleSheets = [...root.adoptedStyleSheets, fill];
        trackEditor?.track(root);
        if (focus) mount.focus();
      } catch {
        if (current !== generation) return;
        editor.textContent = 'Editor not loaded';
        pressed(editor, false);
        editor.disabled = keys.hidden = true;
      }
    }
    void configure(false);
  }

  // Native history restoration may run after pageshow. Mount from its final textarea
  // value, leaving the server's version-keyed form identity in charge of restoration.
  function start() { document.querySelectorAll('textarea[data-editor]').forEach(enhance); }
  if (performance.getEntriesByType('navigation')[0]?.type === 'back_forward') {
    window.addEventListener('pageshow', () => setTimeout(start, 0), {once: true});
  } else start();
})();
