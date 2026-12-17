(() => {
  const fine = matchMedia('(pointer: fine)').matches;
  const wide = matchMedia('(min-width: 900px)');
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

  function previewField(text, label, controls) {
    const region = label.parentElement.querySelector('[data-editor-preview]');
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
    controls.after(tabs);
    const write = button(tabs, 'Write', () => { reading = false; display(); });
    const read = button(tabs, 'Preview', () => { reading = true; display(); });
    const status = document.createElement('small');
    status.setAttribute('role', 'status');
    region.after(status);

    function display() {
      tabs.hidden = !on || wide.matches;
      if (!tabs.hidden && reading) rememberPosition(); // Before hiding Write.
      label.hidden = !tabs.hidden && reading;
      region.hidden = !on || (!tabs.hidden && !reading);
      alignPreview();
      pressed(toggle, on);
      pressed(write, !reading);
      pressed(read, reading);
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
    return root => {
      // A new rich editor starts at the top until its scroller reports a position.
      writeScroller = root ? null : text;
      if (!label.hidden) writeFraction = 0;
      root?.addEventListener('scroll', follow, true);
    };
  }

  function enhance(text) {
    const form = text.form;
    const label = text.closest('label');
    const controls = group('Editor settings');
    label.before(controls);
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
    const trackEditor = text.hasAttribute('data-preview') ? previewField(text, label, controls) : null;
    function onSave() {
      // The form's primary submitter precedes its optional preview/configure actions.
      const save = Array.from(form.elements).find(el => el.type === 'submit');
      if (save && !save.matches(':disabled')) form.requestSubmit(save);
    }
    function onQuit(force) {
      if (!force && (form.hasAttribute('data-unsaved') || Array.from(form.elements).some(changed))) return false;
      form.querySelector('[data-cancel]')?.click();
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
    async function configure(fromSwitch) {
      const current = ++generation;
      if (fromSwitch) typed = false;
      pressed(editor, rich);
      pressed(keys, vim);
      keys.hidden = !rich;
      if (!rich) {
        mount?.destroy();
        mount = null;
        trackEditor?.(null);
        return;
      }
      try {
        const api = await loadEditor();
        if (current !== generation || !text.isConnected) return;
        const inText = document.activeElement === text;
        const focus = inText || (fromSwitch && document.activeElement === editor);
        // Keys typed after the mount continue the text typed before it, not Vim commands.
        mount = api.mount(text, {vim, insert: inText && typed, onSave, onQuit});
        trackEditor?.(text.nextElementSibling.shadowRoot);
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
